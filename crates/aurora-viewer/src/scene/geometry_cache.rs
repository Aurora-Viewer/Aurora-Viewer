// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] llmath/llvolumemgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llmath/llvolumemgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llmath/llvolumemgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! GPU ranges released by the last user of a geometry level.
//!
//! The Second Life viewer, Firestorm and Alchemy release the volume group
//! on its last reference (LLVolumeMgr::unrefVolume in llmath/llvolumemgr.cpp). Aurora keeps the
//! ranges briefly so a camera at a detail boundary can use them again.
//! Only a previously bound level goes through this short cache. A new
//! request with zero references may still be downloading, building or
//! waiting its turn to bind in the scene's sync backlog.

use super::{FastMap, GEOM_KEEP_FRAMES, GeomKey, GpuGeom};
use aurora_render::{SkinVertex, Vertex};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Both vertex streams share offsets even for an unskinned mesh. The
/// 16-bit indices are allocated in pairs (GeometryArena::reserve).
fn arena_bytes(g: &GpuGeom) -> u64 {
    g.faces
        .iter()
        .flatten()
        .map(|f| {
            u64::from(f.vertex_count) * (size_of::<Vertex>() + size_of::<SkinVertex>()) as u64
                + u64::from(f.index_count).next_multiple_of(2) * 2
        })
        .sum()
}

#[derive(Default)]
struct Charge {
    bytes: u64,
    repeated: bool,
    protected: bool,
}

#[derive(Default)]
pub(super) struct IdleGeometry {
    /// What objects want, including pending levels and their substitutes.
    /// Separate from GeomEntry::refs, which counts bindings and pins.
    wanted: FastMap<GeomKey, usize>,
    superseded: VecDeque<GeomKey>,
    refused: VecDeque<(GeomKey, u32, Instant)>,
    refusals: u64,
    /// Pace retries together. Hundreds of meshes can all have failed in
    /// the same frame and a retry builds the faces again on the CPU.
    retry_window: Option<Instant>,
    retry_slots: usize,
    retry_released: u64,
    // A rebind cancels its charge at once. Its old queue entry is cheap
    // to skip later using GeomEntry::zero_since, as in the ordinary queue.
    queue: VecDeque<(GeomKey, u32)>,
    compact: VecDeque<(GeomKey, u32)>,
    repeated: VecDeque<(GeomKey, u32)>,
    charges: FastMap<GeomKey, Charge>,
    adaptive_reuse: bool,
    idle: u64,
    reused: u64,
    mesh_hits: u64,
    protected_hits: u64,
    protected: u64,
    repeated_hits: u64,
    released: u64,
    changed: bool,
    logged: Option<Instant>,
}

impl IdleGeometry {
    pub(super) fn new() -> Self {
        Self {
            adaptive_reuse: std::env::var("AURORA_MESH_REUSE").as_deref() != Ok("0"),
            ..Self::default()
        }
    }

    pub(super) fn wanted(&self, key: &GeomKey) -> bool {
        self.wanted.contains_key(key)
    }

    pub(super) fn check_unwanted(&mut self, key: GeomKey) {
        if !self.wanted(&key) {
            self.superseded.push_back(key);
        }
    }

    pub(super) fn keep(&mut self, key: GeomKey, frame: u32, geom: &GpuGeom, (rebuilt, preferred): (bool, bool)) {
        let bytes = arena_bytes(geom);
        let small = bytes <= 512 << 10;
        let repeated = rebuilt && small;
        let protected = self.adaptive_reuse && small && (rebuilt || preferred);
        let old = self
            .charges
            .insert(
                key,
                Charge {
                    bytes,
                    repeated,
                    protected,
                },
            )
            .unwrap_or_default();
        self.idle = self.idle - old.bytes + bytes;
        if old.protected {
            self.protected -= old.bytes;
        }
        if protected {
            self.protected += bytes;
        }
        // Even a first visit can be followed by a quick zoom back. Give
        // the smallest levels a chance, behind proven hits and variants
        // that may run the simplifier again. No additional GPU allocation.
        let queue = if protected || repeated {
            &mut self.repeated
        } else if self.adaptive_reuse && bytes <= 32 << 10 && matches!(key, GeomKey::Mesh { .. }) {
            &mut self.compact
        } else {
            &mut self.queue
        };
        queue.push_back((key, frame));
        self.changed = true;
    }

    fn take(&mut self, key: &GeomKey) -> Option<Charge> {
        let charge = self.charges.remove(key)?;
        self.idle -= charge.bytes;
        if charge.protected {
            self.protected -= charge.bytes;
        }
        self.changed = true;
        Some(charge)
    }

    pub(super) fn reuse(&mut self, key: &GeomKey) -> bool {
        let Some(charge) = self.take(key) else { return false };
        self.reused += charge.bytes;
        self.repeated_hits += u64::from(charge.repeated);
        self.protected_hits += u64::from(charge.protected);
        let mesh = matches!(key, GeomKey::Mesh { .. });
        self.mesh_hits += u64::from(mesh);
        mesh && self.adaptive_reuse
    }

    pub(super) fn retire(&mut self, key: &GeomKey) {
        if let Some(charge) = self.take(key) {
            self.released += charge.bytes;
        }
    }

    /// Return cold ranges before compact and proven levels, in the same
    /// 8 or 32 MiB. A burst can only evict a protected level early if the
    /// protected levels alone exceed the budget or an upload was refused.
    /// Leave this frame's uploads alone until the journal is submitted.
    pub(super) fn pop_due(&mut self, frame: u32, pressure: u8) -> Option<(GeomKey, u32)> {
        let (budget, normal, long, grace) = match pressure {
            0 => (u64::MAX, GEOM_KEEP_FRAMES, GEOM_KEEP_FRAMES, GEOM_KEEP_FRAMES),
            1 => (32 << 20, 120, 240, 12),
            _ => (8 << 20, 30, 120, 4),
        };
        let full = !self.refused.is_empty();
        let (keep, compact, repeated) = if self.adaptive_reuse && pressure > 0 {
            if full {
                (0, 0, 0)
            } else {
                let over = self.idle > budget;
                (
                    if over { 0 } else { normal },
                    if over { 0 } else { (normal + long) / 2 },
                    if self.protected > budget { 0 } else { long },
                )
            }
        } else {
            let keep = if self.idle > budget { grace } else { normal };
            (keep, keep, if full || self.idle > budget { keep } else { long })
        };
        self.queue
            .pop_front_if(|(_, since)| frame.wrapping_sub(*since) > keep)
            .or_else(|| self.compact.pop_front_if(|(_, since)| frame.wrapping_sub(*since) > compact))
            .or_else(|| self.repeated.pop_front_if(|(_, since)| frame.wrapping_sub(*since) > repeated))
    }

    pub(super) fn retry(&mut self, now: Instant) -> Option<(GeomKey, u32)> {
        let &(_, _, at) = self.refused.front()?;
        if now.saturating_duration_since(at) < Duration::from_secs(8) {
            return None;
        }
        // Keep probing a full arena, but leave the workers to first
        // appearances and textures. Open up after space is returned.
        if self
            .retry_window
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(250))
        {
            let freed = self.released.saturating_sub(self.retry_released);
            self.retry_slots = 2 + (freed / (128 << 10)).min(30) as usize;
            self.retry_released = self.released;
            self.retry_window = Some(now);
        }
        self.retry_slots = self.retry_slots.checked_sub(1)?;
        self.changed = true;
        self.refused.pop_front().map(|(key, stamp, _)| (key, stamp))
    }

    /// Totals since the renderer started, so a busy teleport needs at
    /// most one line per ten seconds.
    pub(super) fn report(&mut self, pressure: u8) {
        if self.changed && self.logged.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            self.changed = false;
            self.logged = Some(Instant::now());
            log::info!(
                "mesh cache: pressure={pressure} idle_kb={} reused_kb={} released_kb={} refused={} retry_queue={} repeated_hits={} \
                 adaptive_reuse={} mesh_hits={} protected_hits={} protected_kb={}",
                self.idle >> 10,
                self.reused >> 10,
                self.released >> 10,
                self.refusals,
                self.refused.len(),
                self.repeated_hits,
                self.adaptive_reuse,
                self.mesh_hits,
                self.protected_hits,
                self.protected >> 10
            );
        }
    }
}

impl super::Scene {
    /// Track both requested levels and stand-ins even with the adaptive
    /// policy off. It can change while the objects remain in the scene.
    pub(super) fn mesh_demand_changed(&mut self, old: Option<GeomKey>, new: Option<GeomKey>) {
        if old == new {
            return;
        }
        let idle = &mut self.idle_geometry;
        if let Some(key @ GeomKey::Mesh { .. }) = old
            && let Some(users) = idle.wanted.get_mut(&key)
        {
            *users -= 1;
            if *users == 0 {
                idle.wanted.remove(&key);
                if self.geoms.get(&key).is_some_and(|e| matches!(e.state, super::GeomState::Pending)) {
                    idle.check_unwanted(key);
                }
            }
        }
        if let Some(key @ GeomKey::Mesh { .. }) = new {
            *idle.wanted.entry(key).or_default() += 1;
        }
    }

    /// Wait until all objects have synced. A mesh may change hands, or its
    /// requested level become the substitute for another one in this frame.
    /// A teleport can drop a whole region at once. Bound the work per
    /// frame and recheck demand even for entries queued in earlier frames.
    pub(super) fn cancel_superseded_meshes(&mut self) {
        for _ in 0..super::GEOM_FREED_PER_FRAME {
            let Some(key) = self.idle_geometry.superseded.pop_front() else {
                break;
            };
            if self.idle_geometry.wanted(&key)
                || !self
                    .geoms
                    .get(&key)
                    .is_some_and(|e| e.refs == 0 && matches!(e.state, super::GeomState::Pending))
                || !self.meshes.cancel_queued_level(key)
            {
                continue;
            }
            self.geoms.remove(&key);
            self.geom_pending = self.geom_pending.saturating_sub(1);
            self.sets.geometry_changed(super::sync_plan::wait_token(&key));
            self.release_mesh_if_unused(key);
        }
    }

    /// A failed streamed level is retried like an ordinary expired
    /// geometry. Only keep its key and the cache entry's generation.
    pub(super) fn refuse_mesh(
        &mut self,
        key: GeomKey,
        faces: Vec<Option<aurora_render::MeshAlloc>>,
        mut free: impl FnMut(aurora_render::MeshAlloc),
    ) {
        for face in faces.into_iter().flatten() {
            free(face);
        }
        if let Some(e) = self.geoms.get_mut(&key)
            && matches!(e.state, super::GeomState::Pending)
        {
            e.state = super::GeomState::Refused;
            e.zero_since = self.frame;
            self.geom_pending = self.geom_pending.saturating_sub(1);
            self.sets.geometry_changed(super::sync_plan::wait_token(&key));
            if self.idle_geometry.refused.is_empty() {
                self.idle_geometry.retry_released = self.idle_geometry.released;
            }
            self.idle_geometry.refused.push_back((key, e.zero_since, Instant::now()));
            self.meshes.level_refused(key);
            self.idle_geometry.refusals += 1;
            self.idle_geometry.changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{AvatarLibrary, GeomState, Scene};
    use aurora_render::MeshAlloc;
    use glam::Vec3;
    use std::sync::Arc;

    fn key(hash: u64) -> GeomKey {
        GeomKey::Prim { hash, lod: 2 }
    }

    fn ready(vertices: u32) -> GeomState {
        GeomState::Ready(Arc::new(GpuGeom {
            faces: vec![
                None,
                Some(MeshAlloc {
                    vertex_offset: 0,
                    vertex_count: vertices,
                    index_offset: 0,
                    index_count: 3,
                }),
            ],
            min: Vec3::ZERO,
            max: Vec3::ONE,
            joint_bounds: vec![],
            pick_faces: vec![],
        }))
    }

    #[test]
    fn a_lod_change_only_withdraws_the_last_users_unstarted_job() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let id = uuid::Uuid::from_u128(17);
        let low = GeomKey::Mesh { id, lod: 1, alt: 0 };
        let high = GeomKey::Mesh { id, lod: 3, alt: 0 };
        for lod in [1, 3] {
            scene.meshes.want_variant(id, lod, 0);
            scene.geom_insert(GeomKey::Mesh { id, lod, alt: 0 }, GeomState::Pending);
        }
        scene.mesh_demand_changed(None, Some(low));
        scene.mesh_demand_changed(None, Some(low));
        scene.geometry_pressure = 2;
        scene.mesh_demand_changed(Some(low), Some(high));
        scene.cancel_superseded_meshes();
        assert!(scene.meshes.level_pending(&low), "another object wants this level");
        scene.mesh_demand_changed(Some(low), None);
        scene.mesh_demand_changed(None, Some(low));
        scene.cancel_superseded_meshes();
        assert!(scene.meshes.level_pending(&low), "a new stand-in uses the same level");
        scene.mesh_demand_changed(Some(low), None);
        scene.cancel_superseded_meshes();
        assert!(!scene.meshes.level_pending(&low));
        assert!(!scene.geoms.contains_key(&low));
        assert_eq!(scene.geom_pending, 1);
        assert!(scene.meshes.level_pending(&high));
        // A later zoom can ask for exactly the same key.
        scene.mesh_demand_changed(None, Some(low));
        scene.meshes.want_variant(id, 1, 0);
        scene.geom_insert(low, GeomState::Pending);
        assert!(scene.meshes.level_pending(&low));
        scene.geom_ref(low);
        scene.mesh_demand_changed(Some(low), None);
        scene.cancel_superseded_meshes();
        assert!(scene.meshes.level_pending(&low), "pinned independently of the object");
        assert_eq!(scene.geom_pending, 2);
    }

    /// A level built for an export, or for a request collected meanwhile,
    /// can reach the scene without the scene asking for it: it uses the mesh
    /// as long as it is there.
    #[test]
    fn a_geometry_placed_without_a_request_uses_its_mesh() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let id = uuid::Uuid::from_u128(72);
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        scene.meshes.want(id, 3);
        assert!(!scene.meshes.test_in_scene(&id));
        let GeomState::Ready(g) = ready(30) else { unreachable!() };
        scene.install_uploaded_geometry(key, g);
        assert!(scene.meshes.test_in_scene(&id));
        scene.frame += GEOM_KEEP_FRAMES + 1;
        scene.collect_unused_geometry(|_| {});
        assert!(!scene.geoms.contains_key(&key) && !scene.meshes.test_in_scene(&id));
    }

    #[test]
    fn a_late_delivery_has_time_to_bind_but_can_still_expire() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let id = uuid::Uuid::from_u128(71);
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        scene.geom_insert(key, GeomState::Pending);
        scene.mesh_demand_changed(None, Some(key));
        scene.frame += GEOM_KEEP_FRAMES;
        let GeomState::Ready(g) = ready(30) else { unreachable!() };
        scene.install_uploaded_geometry(key, g);
        scene.frame += 1;
        scene.collect_unused_geometry(|_| panic!("still waiting for the first bind"));
        assert!(scene.geoms.contains_key(&key));
        scene.frame += GEOM_KEEP_FRAMES;
        scene.collect_unused_geometry(|_| {});
        assert!(!scene.geoms.contains_key(&key));
    }

    #[test]
    fn a_teleport_spreads_cancellations_and_a_later_request_wins() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let batch = crate::scene::GEOM_FREED_PER_FRAME;
        let key = |n: usize| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(n as u128 + 1),
            lod: 1,
            alt: 0,
        };
        for n in 0..batch + 2 {
            scene.meshes.want_variant(uuid::Uuid::from_u128(n as u128 + 1), 1, 0);
            scene.geom_insert(key(n), GeomState::Pending);
            scene.mesh_demand_changed(None, Some(key(n)));
            scene.mesh_demand_changed(Some(key(n)), None);
        }
        scene.cancel_superseded_meshes();
        assert_eq!(scene.geom_pending, 2);
        scene.mesh_demand_changed(None, Some(key(batch)));
        scene.cancel_superseded_meshes();
        assert_eq!(scene.geom_pending, 1);
        assert!(scene.meshes.level_pending(&key(batch)));
    }

    #[test]
    fn a_small_rebuilt_level_can_reuse_spare_room_but_never_raises_the_budget() {
        let mut idle = IdleGeometry::default();
        let GeomState::Ready(small) = ready(30) else { unreachable!() };
        let GeomState::Ready(large) = ready(300_000) else { unreachable!() };
        idle.keep(key(1), 0, &small, (true, false));
        idle.keep(key(2), 0, &small, (false, false));
        assert_eq!(idle.pop_due(31, 2), Some((key(2), 0)));
        idle.retire(&key(2));
        assert_eq!(idle.pop_due(31, 2), None);
        idle.reuse(&key(1));
        assert_eq!(idle.repeated_hits, 1);
        assert_eq!(idle.idle, 0);
        idle.keep(key(3), 31, &small, (true, false));
        idle.keep(key(4), 35, &large, (true, false));
        // A rebind clears the charge immediately. Collection later skips
        // its old queue entry by checking the live references and stamp.
        assert_eq!(idle.pop_due(36, 2), Some((key(1), 0)));
        assert!(!idle.charges.contains_key(&key(1)));
        assert_eq!(idle.pop_due(36, 2), Some((key(3), 31)));
        idle.retire(&key(3));
        assert_eq!(idle.pop_due(40, 2), Some((key(4), 35)));
        idle.retire(&key(4));
        idle.keep(key(5), 40, &small, (true, false));
        idle.refused.push_back((key(6), 40, Instant::now()));
        assert_eq!(idle.pop_due(71, 2), Some((key(5), 40)));
    }

    #[test]
    fn a_zoom_burst_makes_room_for_small_rebuilt_levels_inside_the_existing_budget() {
        let GeomState::Ready(small) = ready(30) else { unreachable!() };
        let GeomState::Ready(large) = ready(300_000) else { unreachable!() };
        let mesh = |n| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(n),
            lod: 1,
            alt: 0,
        };
        for adaptive_reuse in [false, true] {
            let mut idle = IdleGeometry {
                adaptive_reuse,
                ..Default::default()
            };
            for n in 1..=64 {
                idle.keep(mesh(n), 0, &small, (true, false));
            }
            idle.keep(mesh(65), 10, &large, (true, false));
            // Turning back just as a large level has been freed. The old
            // grace period of the large level expired after the small ones.
            for frame in 11..=15 {
                while let Some((key, _)) = idle.pop_due(frame, 2) {
                    idle.retire(&key);
                }
            }
            assert!(idle.idle <= 8 << 20);
            assert_eq!(idle.protected, idle.idle);
            for n in 1..=64 {
                idle.reuse(&mesh(n));
            }
            let hits = if adaptive_reuse { 64 } else { 0 };
            assert_eq!((idle.mesh_hits, idle.protected_hits, idle.repeated_hits), (hits, hits, hits));
            assert_eq!((idle.idle, idle.protected), (0, 0));
        }
    }

    #[test]
    fn protected_meshes_give_way_at_the_limit_or_on_a_refusal() {
        let mut idle = IdleGeometry {
            adaptive_reuse: true,
            ..Default::default()
        };
        let GeomState::Ready(level) = ready(10_000) else { unreachable!() };
        let count = (8 << 20) / arena_bytes(&level) + 1;
        for n in 1..=count {
            idle.keep(key(n), 0, &level, (false, true));
        }
        assert_eq!(idle.pop_due(0, 2), None, "current journal");
        assert_eq!(idle.pop_due(1, 1), None, "still fits at moderate pressure");
        assert_eq!(idle.pop_due(1, 2), Some((key(1), 0)));
        idle.retire(&key(1));
        assert_eq!(idle.pop_due(1, 2), None);
        idle.refused.push_back((key(100), 0, Instant::now()));
        for n in 2..=count {
            assert_eq!(idle.pop_due(1, 2), Some((key(n), 0)));
            idle.retire(&key(n));
        }
        assert_eq!((idle.idle, idle.protected), (0, 0));
    }

    #[test]
    fn compact_level_rebound_before_expiry_supersedes_its_old_deadline() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = 2;
        scene.idle_geometry.adaptive_reuse = true;
        let id = uuid::Uuid::from_u128(123);
        let level = GeomKey::Mesh { id, lod: 1, alt: 0 };
        scene.meshes.want_variant(id, 1, 0);
        scene.geom_insert(level, ready(30));
        scene.geom_ref(level);
        scene.geom_unref(level);
        scene.frame += 35;
        scene.collect_unused_geometry(|_| panic!("compact level still available"));
        scene.geom_ref(level);
        scene.geom_unref(level);
        assert_eq!(scene.meshes.level_history(&level), (false, true));
        assert_eq!(scene.idle_geometry.mesh_hits, 1);
        assert!(scene.idle_geometry.protected > 0);
        scene.frame += 80;
        scene.collect_unused_geometry(|_| panic!("old queue entry cannot release the promoted level"));
        scene.geom_ref(level);
        assert_eq!(scene.idle_geometry.protected_hits, 1);
        assert_eq!(scene.idle_geometry.protected, 0);
        scene.frame += 100;
        scene.collect_unused_geometry(|_| panic!("in use"));
    }

    #[test]
    fn a_full_arena_does_not_restart_the_whole_mesh_queue_at_once() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        for i in 0..100 {
            idle.refused.push_back((key(i), 0, start));
        }
        let due = start + Duration::from_secs(8);
        assert!(idle.retry(due - Duration::from_millis(1)).is_none());
        assert_eq!(idle.retry(due), Some((key(0), 0)));
        assert_eq!(idle.retry(due), Some((key(1), 0)));
        assert!(idle.retry(due + Duration::from_millis(249)).is_none());
        idle.released = 512 << 10;
        let later = due + Duration::from_millis(250);
        for i in 2..8 {
            assert_eq!(idle.retry(later), Some((key(i), 0)));
        }
        assert!(idle.retry(later).is_none());
        let next = later + Duration::from_millis(250);
        assert_eq!(std::iter::from_fn(|| idle.retry(next)).count(), 2);
    }

    #[test]
    fn a_partial_level_releases_its_faces_and_an_old_retry_cannot_drop_a_replacement() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = 2;
        let key = GeomKey::Mesh {
            id: uuid::Uuid::from_u128(17),
            lod: 3,
            alt: 0,
        };
        let lesser = GeomKey::Mesh {
            id: uuid::Uuid::from_u128(17),
            lod: 2,
            alt: 0,
        };
        scene.geom_insert(lesser, ready(6));
        scene.geom_ref(lesser);
        scene.geom_insert(key, GeomState::Pending);
        let GeomState::Ready(first) = ready(9) else { unreachable!() };
        let mut released = 0;
        scene.refuse_mesh(key, first.faces.clone(), |f| released += f.vertex_count);
        assert_eq!(released, 9);
        assert!(!scene.geom_failed(&key));
        assert_eq!(scene.stand_in(key, None), Some(lesser));
        scene.frame += GEOM_KEEP_FRAMES + 1;
        scene.collect_unused_geometry(|_| panic!("retry too early"));
        assert!(matches!(scene.geoms[&key].state, GeomState::Refused));
        scene.idle_geometry.refused[0].2 -= Duration::from_secs(9);
        scene.collect_unused_geometry(|_| panic!("released twice"));
        assert!(!scene.geoms.contains_key(&key));
        scene.geom_insert(key, GeomState::Pending);
        scene.refuse_mesh(key, Vec::new(), |_| unreachable!());
        scene.geom_insert(key, ready(12));
        scene.idle_geometry.refused[0].2 -= Duration::from_secs(9);
        scene.collect_unused_geometry(|_| panic!("dropped a replacement"));
        assert!(scene.geom_drawn(&key));
    }

    #[test]
    fn a_refused_level_retries_with_or_without_a_remaining_pin() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        for pinned in [false, true] {
            let key = GeomKey::Mesh {
                id: uuid::Uuid::from_u128(31),
                lod: 2,
                alt: 0,
            };
            scene.geom_insert(key, GeomState::Pending);
            scene.geom_ref(key);
            scene.refuse_mesh(key, vec![], |_| unreachable!());
            scene.frame += 1;
            if !pinned {
                scene.geom_unref(key);
            }
            scene.idle_geometry.refused[0].2 -= Duration::from_secs(9);
            scene.collect_unused_geometry(|_| unreachable!());
            if pinned {
                assert!(matches!(scene.geoms[&key].state, GeomState::Pending));
                assert_eq!(scene.geoms[&key].refs, 1);
                assert_eq!(scene.geom_pending, 1);
            } else {
                assert!(!scene.geoms.contains_key(&key));
            }
        }
    }

    #[test]
    fn only_a_previously_bound_level_can_leave_early() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = 2;
        scene.geom_insert(key(1), GeomState::Pending);
        scene.geom_insert(key(2), ready(3));
        scene.geom_insert(key(3), ready(6));
        scene.geom_ref(key(3));
        scene.geom_ref(key(3));
        scene.geom_unref(key(3));
        scene.frame += 35;
        scene.collect_unused_geometry(|_| panic!("a second object still draws it"));
        assert_eq!(scene.idle_geometry.idle, 0);
        scene.geom_unref(key(3));
        let size = 6 * (size_of::<Vertex>() + size_of::<SkinVertex>()) as u64 + 8;
        assert_eq!(scene.idle_geometry.idle, size);
        scene.frame += 25;
        scene.geom_ref(key(3));
        assert_eq!(scene.idle_geometry.reused, size);
        assert_eq!(scene.idle_geometry.idle, 0);
        scene.geom_unref(key(3));
        scene.frame += 10;
        scene.collect_unused_geometry(|_| panic!("released again, the old deadline is stale"));
        scene.frame += 21;
        let mut freed = vec![];
        scene.collect_unused_geometry(|f| freed.push(f.vertex_count));
        assert_eq!(freed, [6]);
        assert_eq!(scene.idle_geometry.idle, 0);
        assert_eq!(scene.idle_geometry.released, size);
        assert_eq!(scene.geom_pending, 1);
        assert!(scene.geom_drawn(&key(2)));
        assert!(!scene.geoms.contains_key(&key(3)));
    }

    #[test]
    fn a_full_cache_returns_only_the_oldest_ranges_until_it_fits() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = 1;
        // Two levels of about 5 MiB. Together they fit on a small card
        // until pressure rises, then only one needs to go.
        for i in [1, 2] {
            scene.geom_insert(key(i), ready(150_000));
            scene.geom_ref(key(i));
            scene.geom_unref(key(i));
        }
        scene.frame += 5;
        scene.collect_unused_geometry(|_| panic!("still below 32 MiB"));
        scene.geometry_pressure = 2;
        let mut count = 0;
        scene.collect_unused_geometry(|_| count += 1);
        assert_eq!(count, 1);
        assert!(!scene.geom_drawn(&key(1)));
        assert!(scene.geom_drawn(&key(2)));
        // Turning the mode off restores the ordinary retention period
        // even for levels already in the short queue.
        scene.geometry_pressure = 0;
        scene.frame += 200;
        scene.collect_unused_geometry(|_| panic!("ordinary retention restored"));
        scene.frame += GEOM_KEEP_FRAMES;
        scene.collect_unused_geometry(|_| count += 1);
        assert_eq!(count, 2);
        assert_eq!(scene.idle_geometry.idle, 0);
    }
}
