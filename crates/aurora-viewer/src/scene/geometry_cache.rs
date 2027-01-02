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
use aurora_render::arena::MeshSpace;
#[cfg(test)]
use aurora_render::{SkinVertex, Vertex};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

fn arena_space(g: &GpuGeom) -> MeshSpace {
    MeshSpace::from_faces(g.faces.iter().flatten().map(|f| (f.vertex_count, f.index_count)))
}

#[derive(Default)]
struct Charge {
    space: MeshSpace,
    repeated: bool,
    protected: bool,
}

/// Why one or more levels can be tried before the usual delay.
#[derive(Clone, Copy)]
pub(super) enum Retry {
    /// The exact block that missed one streamed upload's deadline.
    Late(Instant),
    /// Targets gave way to an upload: tickets from the refusal until
    /// the first retry, excluding the retry itself.
    Returned(Instant, Instant),
}

struct RefusedLevel {
    key: GeomKey,
    stamp: u32,
    at: Instant,
    space: MeshSpace,
    /// Timeout of the failed face, not a refusal or another face's wait.
    wait: Option<Instant>,
}

const UPLOAD_CHECKS: usize = super::GEOM_FREED_PER_FRAME / 8;

#[derive(Default)]
pub(super) struct IdleGeometry {
    /// What objects want, including pending levels and their substitutes.
    /// Separate from GeomEntry::refs, which counts bindings and pins.
    wanted: FastMap<GeomKey, usize>,
    superseded: VecDeque<GeomKey>,
    refused: VecDeque<RefusedLevel>,
    refusals: u64,
    /// Pace retries together. Hundreds of meshes can all have failed in
    /// the same frame and a retry builds the faces again on the CPU.
    retry_window: Option<Instant>,
    /// Last time a delayed grant actually advanced a retry.
    late_retry: Option<Instant>,
    late_retries: u64,
    after_release: u64,
    retry_slots: usize,
    retry_cursor: usize,
    retry_checks: usize,
    retry_deferred: u64,
    retry_released: u64,
    // A rebind cancels its charge at once. Its old queue entry is cheap
    // to skip later using GeomEntry::zero_since, as in the ordinary queue.
    queue: VecDeque<(GeomKey, u32)>,
    compact: VecDeque<(GeomKey, u32)>,
    repeated: VecDeque<(GeomKey, u32)>,
    charges: FastMap<GeomKey, Charge>,
    upload_checks: usize,
    released_for_upload: u64,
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

    /// Count requests that can already draw the original. On a cache
    /// hit an object may have only a distant version to draw on zoom.
    pub(super) fn resident_demand(&self, key: GeomKey, geoms: &FastMap<GeomKey, super::GeomEntry>) -> usize {
        let GeomKey::Mesh { id, lod, .. } = key else { return 0 };
        let state = |lod, alt| geoms.get(&GeomKey::Mesh { id, lod, alt }).map(|g| &g.state);
        if !matches!(state(lod, 0), Some(super::GeomState::Ready(_))) {
            return 0;
        }
        if lod < 3
            && (!matches!(state(lod, 1), Some(super::GeomState::Pending))
                || !matches!(state(3, 0), Some(super::GeomState::Ready(_)))
                || (1..=3).any(|a| matches!(state(3, a), Some(super::GeomState::Pending))))
        {
            return 0;
        }
        self.wanted.get(&key).copied().unwrap_or(0)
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
        let space = arena_space(geom);
        let bytes = space.bytes();
        let small = bytes <= 512 << 10;
        let repeated = rebuilt && small;
        let protected = self.adaptive_reuse && small && (rebuilt || preferred);
        let old = self
            .charges
            .insert(
                key,
                Charge {
                    space,
                    repeated,
                    protected,
                },
            )
            .unwrap_or_default();
        self.idle = self.idle - old.space.bytes() + bytes;
        if old.protected {
            self.protected -= old.space.bytes();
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
        self.idle -= charge.space.bytes();
        if charge.protected {
            self.protected -= charge.space.bytes();
        }
        self.changed = true;
        Some(charge)
    }

    pub(super) fn reuse(&mut self, key: &GeomKey) -> bool {
        let Some(charge) = self.take(key) else { return false };
        self.reused += charge.space.bytes();
        self.repeated_hits += u64::from(charge.repeated);
        self.protected_hits += u64::from(charge.protected);
        let mesh = matches!(key, GeomKey::Mesh { .. });
        self.mesh_hits += u64::from(mesh);
        mesh && self.adaptive_reuse
    }

    pub(super) fn retire(&mut self, key: &GeomKey) {
        if let Some(charge) = self.take(key) {
            self.released += charge.space.bytes();
        }
    }

    /// Return cold ranges before compact and proven levels, in the same
    /// 8 or 32 MiB. A burst can only evict a protected level early if the
    /// protected levels alone exceed the budget or an upload needs room.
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

    /// An upload about to grow the buffers may use a few of the
    /// ordinary eviction checks early. Spend at most an eighth of
    /// this frame's budget here, including discarded stale tickets.
    pub(super) fn can_reclaim(&self) -> bool {
        self.adaptive_reuse && self.idle > 0 && self.upload_checks < UPLOAD_CHECKS
    }

    pub(super) fn remaining_checks(&mut self) -> usize {
        super::GEOM_FREED_PER_FRAME - std::mem::take(&mut self.upload_checks)
    }

    /// Only evict a level that by itself can satisfy the face. Keep
    /// small and previously reused levels for last. A stale ticket or
    /// pending demand at the front must not block later candidates.
    fn reclaimable(&mut self, frame: u32, need: MeshSpace, geoms: &FastMap<GeomKey, super::GeomEntry>) -> Option<GeomKey> {
        for queue in [&mut self.queue, &mut self.compact, &mut self.repeated] {
            let mut index = 0;
            while let Some(&(key, since)) = queue.get(index) {
                if self.upload_checks >= UPLOAD_CHECKS {
                    return None;
                }
                // Never reuse a range touched in this frame's copy journal.
                if since == frame {
                    break;
                }
                self.upload_checks += 1;
                let charge = self.charges.get(&key).filter(|_| {
                    geoms
                        .get(&key)
                        .is_some_and(|e| e.refs == 0 && e.zero_since == since && matches!(e.state, super::GeomState::Ready(_)))
                });
                let Some(charge) = charge else {
                    queue.remove(index);
                    continue;
                };
                let mut space = charge.space;
                if !self.wanted.contains_key(&key) && space.admit(need) {
                    queue.remove(index);
                    return Some(key);
                }
                index += 1;
            }
        }
        None
    }

    #[cfg(test)]
    fn retry(&mut self, now: Instant) -> Option<(GeomKey, u32)> {
        self.retry_in_room(now, &mut None, 2, &FastMap::default(), None)
    }

    pub(super) fn waiting_for_block(&self) -> bool {
        self.refused.len() == 1 && self.refused[0].wait.is_some()
    }

    pub(super) fn retry_in_room(
        &mut self,
        now: Instant,
        room: &mut Option<MeshSpace>,
        pressure: u8,
        geoms: &FastMap<GeomKey, super::GeomEntry>,
        grant: Option<Retry>,
    ) -> Option<(GeomKey, u32)> {
        const RETRY: Duration = Duration::from_secs(8);
        let first = self.refused.front()?;
        let due = |level: &RefusedLevel| now.saturating_duration_since(level.at) >= RETRY;
        let early = !due(first);
        // A second refusal can move the lower bound past the front.
        // Leave older tickets in order, at their original deadlines.
        let after_return = match grant {
            Some(Retry::Returned(from, until)) if early && room.is_none() => {
                // Skip older refusals in one search. A face waiting on its own
                // block cannot use the return, but its neighbours still can.
                let start = self.refused.partition_point(|level| level.at < from);
                self.refused
                    .range(start..)
                    .take(32)
                    .take_while(|level| level.at < until)
                    .position(|level| level.wait.is_none() && matches!(level.key, GeomKey::Mesh { .. }))
                    .map(|offset| start + offset)
            }
            _ => None,
        };
        let late = matches!(grant, Some(Retry::Late(wait)) if first.wait == Some(wait))
            && self.waiting_for_block()
            && now.saturating_duration_since(first.at) >= Duration::from_millis(250)
            && self.late_retry.is_none_or(|at| now.saturating_duration_since(at) >= RETRY);
        if early && (room.is_some() || (after_return.is_none() && !late)) {
            return None;
        }
        // Keep probing a full arena, but leave the workers to first
        // appearances and textures. Open up after space is returned.
        if self
            .retry_window
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(250))
        {
            let freed = self.released.saturating_sub(self.retry_released);
            // (with memory again, and none short, they all come back)
            let open = pressure == 0 && room.is_none();
            self.retry_slots = 2 + if open { 30 } else { (freed / (128 << 10)).min(30) as usize };
            self.retry_released = self.released;
            self.retry_window = Some(now);
            // Tickets are appended in time order. Do not visit the
            // same old failure 32 times while newer ones are too young.
            self.retry_checks = self.refused.partition_point(due).min(32);
        }
        // The driver can still be returning the memory. Never spend the
        // extra slots from freed geometry on an accelerated retry.
        if early {
            self.retry_slots = self.retry_slots.min(2);
        }
        if self.retry_slots == 0 {
            return None;
        }

        // A stale generation or an unwanted level needs no vertices.
        // Retiring it costs neither room nor the next late grant.
        let rebuild = |level: &RefusedLevel, idle: &Self| {
            geoms.get(&level.key).is_some_and(|entry| {
                entry.zero_since == level.stamp
                    && matches!(entry.state, super::GeomState::Refused)
                    && (entry.refs != 0 || idle.wanted(&level.key))
            })
        };
        // Fast path: growth is possible again. Resume in original order.
        if let Some(room) = room {
            // Bound the search even when every waiting level is too big.
            // Keep each deadline: a smaller level may already fit and the
            // oldest must not wait eight more seconds for the next opening.
            loop {
                self.retry_checks = self.retry_checks.checked_sub(1)?;
                if !self.refused.get(self.retry_cursor).is_some_and(due) {
                    self.retry_cursor = 0;
                }
                let level = &self.refused[self.retry_cursor];
                if !rebuild(level, self) || room.admit(level.space) {
                    break;
                }
                self.retry_cursor += 1;
                self.retry_deferred += 1;
                self.changed = true;
            }
        } else {
            self.retry_cursor = 0;
        }
        let level = self.refused.remove(after_return.unwrap_or(self.retry_cursor))?;
        if early && rebuild(&level, self) {
            if late {
                self.late_retry = Some(now);
                self.late_retries += 1;
            } else {
                self.after_release += 1;
            }
        }
        self.retry_slots -= 1;
        self.changed = true;
        Some((level.key, level.stamp))
    }

    /// Totals since the renderer started, so a busy teleport needs at
    /// most one line per ten seconds.
    pub(super) fn report(&mut self, pressure: u8) {
        if self.changed && self.logged.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            self.changed = false;
            self.logged = Some(Instant::now());
            log::info!(
                "mesh cache: pressure={pressure} idle_kb={} reused_kb={} released_kb={} refused={} retry_queue={} repeated_hits={} \
                 adaptive_reuse={} mesh_hits={} protected_hits={} protected_kb={} retry_deferred={} released_for_upload={} \
                 retries_after_release={} retries_after_late_block={}",
                self.idle >> 10,
                self.reused >> 10,
                self.released >> 10,
                self.refusals,
                self.refused.len(),
                self.repeated_hits,
                self.adaptive_reuse,
                self.mesh_hits,
                self.protected_hits,
                self.protected >> 10,
                self.retry_deferred,
                self.released_for_upload,
                self.after_release,
                self.late_retries
            );
        }
    }
}

impl super::Scene {
    /// The allocator can reuse these exact ranges at once.
    pub(super) fn reclaim_geometry(&mut self, need: MeshSpace, free: impl FnMut(aurora_render::MeshAlloc)) -> bool {
        if self.idle_geometry.can_reclaim()
            && let Some(key) = self.idle_geometry.reclaimable(self.frame, need, &self.geoms)
        {
            self.idle_geometry.released_for_upload += 1;
            self.remove_unused_geometry(key, free);
            return true;
        }
        false
    }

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
    /// geometry. Retain its identity, generation and space requirement.
    pub(super) fn refuse_mesh(
        &mut self,
        key: GeomKey,
        faces: Vec<Option<aurora_render::MeshAlloc>>,
        space: MeshSpace,
        wait: Option<Instant>,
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
            self.idle_geometry.refused.push_back(RefusedLevel {
                key,
                stamp: e.zero_since,
                at: Instant::now(),
                space,
                wait,
            });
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

    fn ticket(key: GeomKey, stamp: u32, at: Instant) -> RefusedLevel {
        RefusedLevel {
            key,
            stamp,
            at,
            wait: None,
            space: MeshSpace::default(),
        }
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
        idle.refused.push_back(ticket(key(6), 40, Instant::now()));
        assert_eq!(idle.pop_due(71, 2), Some((key(5), 40)));
    }

    #[test]
    fn reclaim_only_unreferenced_older_geometry_before_an_upload() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.idle_geometry.adaptive_reuse = true;
        scene.geometry_pressure = 2;
        scene.frame = 2;
        let mesh = |n| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(n),
            lod: 3,
            alt: 0,
        };
        let [again, cold, requested, tiny, current] = [1, 2, 3, 4, 5].map(mesh);
        for (key, vertices) in [(again, 1100), (cold, 4300), (requested, 1500), (tiny, 40)] {
            scene.geom_insert(key, ready(vertices));
            scene.geom_ref(key);
            scene.geom_unref(key);
        }
        // A stale ticket in front. A stand-in waiting for a user's sync
        // is live too even if the reference count is still zero.
        scene.geom_ref(again);
        scene.mesh_demand_changed(None, Some(requested));
        assert!(
            !scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |_| unreachable!()),
            "active journal"
        );
        scene.frame += 1;
        scene.geom_insert(current, ready(4500));
        scene.geom_ref(current);
        scene.geom_unref(current);
        let mut released = Vec::new();
        assert!(scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |f| released.push(f.vertex_count)));
        assert_eq!(released, [4300]);
        assert!(!scene.geoms.contains_key(&cold));
        assert!(scene.geoms.contains_key(&tiny));
        assert!(scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |f| released.push(f.vertex_count)));
        assert_eq!(released, [4300, 40]);
        assert!(!scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |_| unreachable!()));
        assert_eq!(scene.idle_geometry.released_for_upload, 2);
        for key in [again, requested, current] {
            assert!(scene.geoms.contains_key(&key));
        }
        scene.mesh_demand_changed(Some(requested), None);
        assert!(scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |f| assert_eq!(f.vertex_count, 1500)));
        assert!(!scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |_| unreachable!()));
        assert_eq!(scene.idle_geometry.remaining_checks(), super::super::GEOM_FREED_PER_FRAME - 6);
        assert_eq!(scene.idle_geometry.remaining_checks(), super::super::GEOM_FREED_PER_FRAME);
    }

    #[test]
    fn another_grid_s_shapes_go_and_the_viewer_s_own_stay() {
        let dir = std::env::temp_dir().join(format!("aurora-scene-grid-{}", uuid::Uuid::new_v4()));
        let mut scene = Scene::new(dir.clone(), Arc::new(AvatarLibrary::load()));
        let (mesh, sculpt, prim) = (
            GeomKey::Mesh {
                id: uuid::Uuid::from_u128(1),
                lod: 3,
                alt: 0,
            },
            GeomKey::Sculpt { hash: 2, lod: 3 },
            key(3),
        );
        for k in [mesh, sculpt, prim] {
            scene.geom_insert(k, ready(64));
        }
        let material = uuid::Uuid::from_u128(5);
        scene.legacy_mats.insert(material, Default::default());
        let chest = (uuid::Uuid::from_u128(6), 2, true);
        scene.chest_decode_cache.pending.insert(chest);
        let reply = scene.chest_decode_cache.tx.clone();
        let downloaded = uuid::Uuid::from_u128(4);
        scene.anims.get(&downloaded);
        let built_in = scene.anims.local_ids();
        assert!(!built_in.is_empty());

        assert!(!scene.change_store(&dir));
        assert!(scene.chest_decode_cache.pending.contains(&chest));
        assert!(scene.geoms.contains_key(&mesh), "the same grid: a relog keeps everything");

        // still held by the Build window's mesh details at the logout
        scene.geom_ref(mesh);
        scene.inspected_mesh = Some(uuid::Uuid::from_u128(1));
        let next = dir.join("next");
        assert!(scene.change_store(&next));
        assert!(scene.chest_decode_cache.pending.is_empty());
        assert!(reply.send((chest, None)).is_err(), "a previous grid's reply has no receiver");
        assert!(scene.inspected_mesh.is_none());
        assert_eq!(scene.textures.cache_dir(), next);
        assert!(!scene.geoms.contains_key(&mesh) && !scene.geoms.contains_key(&sculpt));
        assert!(scene.geoms.contains_key(&prim), "a prim is the same everywhere");
        assert_eq!(scene.left_faces.len(), 2, "their room goes back to the renderer");
        assert!(scene.legacy_mats.peek(&material).is_none());
        assert_eq!(scene.anims.local_ids(), built_in);
        for folder in ["tex", "mesh", "mat", "anim", "settings"] {
            assert!(next.join(folder).is_dir(), "{folder}");
        }
        for store in [&dir, &next] {
            assert!(crate::cache::sound_store(store).join("sound").is_dir(), "never the root's own");
        }
        assert!(!next.join("sound").exists());

        // a sculpt still being shaped from a map of the grid left
        assert!(scene.sculpt_of_grid_left(&sculpt, 0));
        assert!(!scene.sculpt_of_grid_left(&sculpt, scene.store_changes));
        assert!(!scene.sculpt_of_grid_left(&prim, 0) && !scene.sculpt_of_grid_left(&mesh, 0));
        scene.geom_insert(sculpt, GeomState::Pending);
        scene.geometry_failed(sculpt, 0);
        assert!(!scene.geom_failed(&sculpt), "the shape asked for here is still coming");
        scene.geometry_failed(sculpt, scene.store_changes);
        assert!(scene.geom_failed(&sculpt));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_single_sufficient_range_can_go_before_the_usual_eviction() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.idle_geometry.adaptive_reuse = true;
        scene.geometry_pressure = 2;
        for (i, vertices) in [1200, 1300, 2400].into_iter().enumerate() {
            let k = key(i as u64);
            scene.geom_insert(k, ready(vertices));
            scene.geom_ref(k);
            scene.geom_unref(k);
        }
        scene.frame += 1;
        let need = |v, i| MeshSpace::from_faces([(v, i)]);
        let before = scene.idle_geometry.idle;
        assert!(!scene.reclaim_geometry(need(3000, 3), |_| unreachable!()));
        assert!(!scene.reclaim_geometry(need(10, 5), |_| unreachable!()));
        assert_eq!(scene.idle_geometry.idle, before);
        assert!(scene.reclaim_geometry(need(1900, 4), |a| assert_eq!(a.vertex_count, 2400)));
        assert_eq!(scene.idle_geometry.released_for_upload, 1);
        assert!(scene.geoms.contains_key(&key(0)));
        assert!(scene.geoms.contains_key(&key(1)));
        assert!(!scene.geoms.contains_key(&key(2)));
        scene.frame += 121;
        let mut released = Vec::new();
        scene.collect_unused_geometry(|a| released.push(a.vertex_count));
        assert_eq!(released, [1200, 1300]);
    }

    #[test]
    fn reclaimed_ranges_share_the_frame_budget_and_respect_opt_out() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = 1;
        let limit = UPLOAD_CHECKS;
        for i in 0..=limit {
            let k = key(i as u64);
            scene.geom_insert(k, ready(4200));
            scene.geom_ref(k);
            scene.geom_unref(k);
        }
        scene.frame += 1;
        scene.idle_geometry.adaptive_reuse = false;
        assert!(!scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |_| unreachable!()));
        scene.idle_geometry.adaptive_reuse = true;
        let mut freed = 0;
        while scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |_| freed += 1) {}
        assert_eq!(freed, limit);
        scene.collect_unused_geometry(|_| unreachable!());
        scene.frame += 1;
        assert!(scene.reclaim_geometry(MeshSpace::from_faces([(32, 4)]), |_| freed += 1));
        assert_eq!(freed, limit + 1);
        assert_eq!(scene.idle_geometry.idle, 0);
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
        let count = (8 << 20) / arena_space(&level).bytes() + 1;
        for n in 1..=count {
            idle.keep(key(n), 0, &level, (false, true));
        }
        assert_eq!(idle.pop_due(0, 2), None, "current journal");
        assert_eq!(idle.pop_due(1, 1), None, "still fits at moderate pressure");
        assert_eq!(idle.pop_due(1, 2), Some((key(1), 0)));
        idle.retire(&key(1));
        assert_eq!(idle.pop_due(1, 2), None);
        idle.refused.push_back(ticket(key(100), 0, Instant::now()));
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
    fn only_a_grant_covering_the_lone_mesh_can_bring_its_retry_forward_once() {
        let start = Instant::now();
        let refused = start + Duration::from_millis(50);
        let one = GeomKey::Mesh {
            id: uuid::Uuid::from_u128(1),
            lod: 3,
            alt: 0,
        };
        let mut idle = IdleGeometry::default();
        let delayed = |stamp, at| RefusedLevel {
            wait: Some(at),
            ..ticket(one, stamp, at)
        };
        let mut geoms = FastMap::default();
        geoms.insert(
            one,
            super::super::GeomEntry {
                state: GeomState::Refused,
                refs: 1,
                zero_since: 1,
            },
        );
        let try_at =
            |idle: &mut IdleGeometry, at, grant: Option<Instant>| idle.retry_in_room(at, &mut None, 2, &geoms, grant.map(Retry::Late));
        idle.refused.push_back(delayed(1, refused));
        let soon = refused + Duration::from_millis(249);
        assert!(try_at(&mut idle, soon, Some(refused)).is_none());
        let next = refused + Duration::from_millis(7700);
        for grant in [None, Some(start), Some(soon)] {
            assert!(try_at(&mut idle, next, grant).is_none());
        }
        let mut full = Some(MeshSpace::default());
        assert!(
            idle.retry_in_room(next, &mut full, 2, &FastMap::default(), Some(Retry::Late(refused)))
                .is_none()
        );
        idle.retry_window = Some(next);
        idle.retry_slots = 0;
        assert!(try_at(&mut idle, next, Some(refused)).is_none(), "no slot");
        assert!(idle.late_retry.is_none());
        let ready = next + Duration::from_millis(250);
        assert!(try_at(&mut idle, ready, None).is_none(), "the grant must still be valid");
        idle.refused.push_back(ticket(key(2), 3, ready));
        assert!(try_at(&mut idle, ready, Some(refused)).is_none(), "a queue keeps its pace");
        idle.refused.pop_back();
        // A superseded ticket consumes a check, not the next eight
        // seconds of late grants. Only the current generation needs work.
        idle.refused[0].stamp = 0;
        assert_eq!(try_at(&mut idle, ready, Some(refused)), Some((one, 0)));
        assert!(idle.late_retry.is_none());
        idle.refused.push_back(delayed(1, refused));
        assert_eq!(try_at(&mut idle, ready, Some(refused)), Some((one, 1)));
        assert_eq!(idle.late_retry, Some(ready));
        idle.refused.push_back(delayed(2, ready));
        let later = ready + Duration::from_secs(1);
        assert!(try_at(&mut idle, later, Some(ready)).is_none(), "a failed retry keeps its delay");
        assert_eq!(idle.retry(ready + Duration::from_secs(8)), Some((one, 2)));
    }

    #[test]
    fn a_returned_pair_only_advances_the_first_wave_and_two_retries_at_a_time() {
        let start = Instant::now();
        let now = start + Duration::from_secs(2);
        let mesh = |n: u32| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(u128::from(n)),
            lod: 3,
            alt: 0,
        };
        let mut idle = IdleGeometry::default();
        for n in 1..=5 {
            idle.refused.push_back(ticket(mesh(n), n, start + Duration::from_millis(70)));
        }
        idle.refused.push_back(ticket(mesh(6), 6, now));
        let retry = |idle: &mut IdleGeometry, at, mut room| {
            idle.retry_in_room(at, &mut room, 0, &FastMap::default(), Some(Retry::Returned(start, now)))
        };
        assert_eq!(retry(&mut idle, now, Some(MeshSpace::default())), None);
        let turn = Duration::from_millis(250);
        for n in 0..=2 {
            let at = now + turn * n;
            let available = (0..4)
                .filter_map(|_| retry(&mut idle, at, None))
                .map(|(_, stamp)| stamp)
                .collect::<Vec<_>>();
            assert_eq!(
                available,
                match n {
                    0 => vec![1, 2],
                    1 => vec![3, 4],
                    _ => vec![5],
                }
            );
        }
        assert!(idle.late_retry.is_none());
        assert_eq!(retry(&mut idle, now + turn * 3, None), None, "a failed retry keeps its delay");
        let later = now + Duration::from_secs(8);
        assert_eq!(idle.retry(later), Some((mesh(6), 6)));
        idle.refused.push_back(ticket(mesh(7), 7, later));
        assert!(
            idle.retry_in_room(
                later,
                &mut None,
                2,
                &FastMap::default(),
                Some(Retry::Returned(later + turn, later + turn * 2))
            )
            .is_none()
        );
    }

    #[test]
    fn a_second_refusal_does_not_hide_the_levels_that_can_try_again() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mesh = |n: u32| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(u128::from(n)),
            lod: 3,
            alt: 0,
        };
        let mut idle = IdleGeometry::default();
        for (n, ms) in [(1, 10), (2, 30), (3, 40), (4, 50), (5, 100)] {
            idle.refused.push_back(ticket(mesh(n), n, at(ms)));
        }
        let retry = |idle: &mut IdleGeometry, ms, mut room| {
            idle.retry_in_room(at(ms), &mut room, 2, &FastMap::default(), Some(Retry::Returned(at(20), at(100))))
        };
        assert_eq!(retry(&mut idle, 100, Some(MeshSpace::default())), None);
        // Keep the earlier refusal. Only the next three tickets are in the interval.
        assert_eq!(retry(&mut idle, 100, None), Some((mesh(2), 2)));
        assert_eq!(retry(&mut idle, 100, None), Some((mesh(3), 3)));
        assert_eq!(retry(&mut idle, 100, None), None);
        assert_eq!(retry(&mut idle, 350, None), Some((mesh(4), 4)));
        assert_eq!(retry(&mut idle, 350, None), None);
        assert_eq!(idle.refused.len(), 2);
        assert!(idle.late_retry.is_none());
        assert_eq!(idle.retry(at(8009)), None);
        assert_eq!(idle.retry(at(8010)), Some((mesh(1), 1)));
        assert_eq!(idle.retry(at(8099)), None);
        assert_eq!(idle.retry(at(8100)), Some((mesh(5), 5)));
    }

    #[test]
    fn a_return_skips_unrelated_requests_and_an_older_batch() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mesh = |n: u32| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(u128::from(n)),
            lod: 3,
            alt: 0,
        };
        let mut idle = IdleGeometry::default();
        for n in 0..40 {
            idle.refused.push_back(ticket(mesh(n), n, at(10)));
        }
        let mut waiting = ticket(mesh(40), 40, at(20));
        waiting.wait = Some(at(19));
        idle.refused.push_back(waiting);
        idle.refused.push_back(ticket(key(41), 41, at(30)));
        for (n, ms) in [(42, 40), (43, 45), (44, 50)] {
            idle.refused.push_back(ticket(mesh(n), n, at(ms)));
        }
        let retry = |idle: &mut IdleGeometry, ms| {
            idle.retry_in_room(at(ms), &mut None, 2, &FastMap::default(), Some(Retry::Returned(at(20), at(50))))
        };
        assert_eq!(retry(&mut idle, 100), Some((mesh(42), 42)));
        assert_eq!(retry(&mut idle, 100), Some((mesh(43), 43)));
        assert_eq!(retry(&mut idle, 350), None);
        assert!(idle.refused.iter().map(|t| t.stamp).eq((0..42).chain([44])));
        assert_eq!(idle.refused[40].wait, Some(at(19)));
    }

    #[test]
    fn a_full_arena_does_not_restart_the_whole_mesh_queue_at_once() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        for i in 0..100 {
            idle.refused.push_back(ticket(key(i), 0, start));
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
    fn blocked_levels_keep_their_deadlines_while_a_smaller_mesh_can_retry() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let start = Instant::now();
        let levels = [1u128, 2, 3, 4].map(|n| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(n),
            lod: 3,
            alt: 0,
        });
        for (i, &key) in levels.iter().enumerate() {
            scene.geom_insert(key, GeomState::Pending);
            if i == 0 {
                scene.mesh_demand_changed(None, Some(key));
            } else {
                scene.geom_ref(key);
            }
            let need = MeshSpace::from_faces([(if i == 0 { 900 } else { 6 }, 9)]);
            scene.refuse_mesh(key, Vec::new(), need, None, |_| unreachable!());
            scene.idle_geometry.refused[i].at = start;
        }
        let due = start + Duration::from_secs(8);
        let small = MeshSpace::from_faces([(9, 12)]);
        scene.collect_geometry(due, Some(small), None, |_| unreachable!());
        assert_eq!(scene.idle_geometry.refused.len(), 3);
        assert_eq!(scene.geom_pending, 1);
        assert!(matches!(scene.geoms[&levels[1]].state, GeomState::Pending));
        assert!(matches!(scene.geoms[&levels[0]].state, GeomState::Refused));
        assert_eq!(scene.idle_geometry.retry_deferred, 3);
        assert_eq!(scene.idle_geometry.refused[0].at, start);
        // The large unpinned level must wake its waiters once growth
        // is possible. Its existing deadline has already elapsed.
        scene.collect_geometry(due + Duration::from_millis(1), None, None, |_| unreachable!());
        assert!(!scene.geoms.contains_key(&levels[0]));
        assert_eq!(scene.idle_geometry.refused.len(), 2);
        // A newly freed range makes one more level viable during cooldown.
        scene.collect_geometry(due + Duration::from_millis(250), Some(small), None, |_| unreachable!());
        assert_eq!(scene.geom_pending, 2);
        assert!(matches!(scene.geoms[&levels[2]].state, GeomState::Pending));
        assert_eq!(scene.idle_geometry.refused.len(), 1);
    }

    #[test]
    fn only_a_single_check_when_the_rest_of_the_queue_is_still_young() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        let mut geoms = FastMap::default();
        let due = start + Duration::from_secs(8);
        let mut first = ticket(key(1), 0, start);
        first.space = MeshSpace::from_faces([(23, 3)]);
        idle.refused.push_back(first);
        geoms.insert(
            key(1),
            super::super::GeomEntry {
                state: GeomState::Refused,
                refs: 1,
                zero_since: 0,
            },
        );
        idle.refused.extend((2..40).map(|i| ticket(key(i), 0, due)));
        let mut full = Some(MeshSpace::default());
        for _ in 0..5 {
            assert_eq!(idle.retry_in_room(due, &mut full, 2, &geoms, None), None);
        }
        assert_eq!(idle.retry_deferred, 1);
        assert_eq!(
            idle.retry_in_room(due + Duration::from_millis(250), &mut full, 2, &geoms, None),
            None
        );
        assert_eq!(idle.retry_deferred, 2);
        let mut free = Some(MeshSpace::from_faces([(23, 4)]));
        assert_eq!(
            idle.retry_in_room(due + Duration::from_millis(500), &mut free, 2, &geoms, None),
            Some((key(1), 0))
        );
    }

    #[test]
    fn retry_work_is_bounded_and_stale_entries_need_no_free_range() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        let mut geoms = FastMap::default();
        for n in 0..70 {
            let key = key(n);
            idle.refused.push_back(RefusedLevel {
                key,
                stamp: 5,
                at: start,
                wait: None,
                space: MeshSpace::from_faces([(900, 3)]),
            });
            geoms.insert(
                key,
                super::super::GeomEntry {
                    state: GeomState::Refused,
                    refs: u32::from(n != 50),
                    zero_since: if n == 49 { 6 } else { 5 },
                },
            );
        }
        let mut full = Some(MeshSpace::default());
        let due = start + Duration::from_secs(8);
        for _ in 0..100 {
            assert!(idle.retry_in_room(due, &mut full, 2, &geoms, None).is_none());
        }
        assert_eq!(idle.retry_deferred, 32);
        let later = due + Duration::from_millis(250);
        // An outdated ticket, followed by a level with no more users.
        for n in [49, 50] {
            assert_eq!(idle.retry_in_room(later, &mut full, 2, &geoms, None), Some((key(n), 5)));
        }
        assert_eq!(idle.refused.len(), 68);
        assert_eq!(idle.retry(later + Duration::from_millis(250)), Some((key(0), 5)));
    }

    #[test]
    fn what_was_refused_while_nothing_is_short_soon_comes_back() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        idle.refused.extend((0..70).map(|n| ticket(key(n), 0, start)));
        let mut full = Some(MeshSpace::default());
        for (window, room, pressure, back) in [
            (0, &mut full, 0, 2),
            (1, &mut None, 2, 2),
            (2, &mut None, 0, 32),
            (3, &mut None, 0, 32),
        ] {
            let now = start + Duration::from_secs(8) + Duration::from_millis(250) * window;
            let come = (0..100).filter(|_| idle.retry_in_room(now, room, pressure, &FastMap::default(), None).is_some());
            assert_eq!(come.count(), back, "in window {window}");
        }
        assert_eq!(idle.refused.len(), 2);
        // a prim as well: dropped, so that what waits for it asks again
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geom_insert(key(9), GeomState::Pending);
        scene.refuse_mesh(key(9), vec![], MeshSpace::default(), None, |_| unreachable!());
        scene.idle_geometry.refused[0].at -= Duration::from_secs(9);
        scene.collect_unused_geometry(|_| unreachable!());
        assert!(!scene.geoms.contains_key(&key(9)) && scene.geom_pending == 0);
    }

    /// An avatar that wears its body keeps the part it waits for: the one that
    /// had no room is asked for again all the same.
    #[test]
    fn a_body_refused_while_it_is_worn_comes_back() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let shape = std::collections::HashMap::from([(scene.avatar_lib.parts[1].morphs[0].param, 0.5)]);
        let refused = scene.avatar_morph(1, &shape).unwrap();
        let part = |part, weights| GeomKey::AvatarMorph { part, weights };
        let (there, other) = (part(2, 72), part(1, 9));
        for key in [there, other] {
            scene.geom_insert(key, GeomState::Pending);
        }
        // two avatars of the same shape wait for it, a third for another
        let worn = [vec![refused, there], vec![refused], vec![other]];
        scene.gpu.resize_with(3, Default::default);
        for (idx, keys) in worn.into_iter().enumerate() {
            for &key in &keys {
                scene.geom_ref(key);
            }
            let g = &mut scene.gpu[idx];
            (g.is_avatar, g.morph_pending, g.morph_geoms) = (true, true, keys);
            scene.list_index.set(idx, g);
        }
        let GeomState::Ready(uploaded) = ready(6) else { unreachable!() };
        scene.install_uploaded_geometry(there, uploaded);
        scene.refuse_mesh(refused, vec![], MeshSpace::default(), None, |_| unreachable!());
        scene.collect_unused_geometry(|_| unreachable!());
        assert!(scene.geoms.contains_key(&refused), "not at once");
        scene.idle_geometry.refused[0].at -= Duration::from_secs(9);
        scene.collect_unused_geometry(|_| unreachable!());
        // gone, and nobody holds it: the next sync of both starts its job again,
        // as nothing else that they hold is on its way
        assert!(!scene.geoms.contains_key(&refused));
        let held = |idx: usize| (scene.gpu[idx].morph_pending, scene.gpu[idx].morph_geoms.clone());
        assert_eq!(
            [held(0), held(1), held(2)],
            [(true, vec![there]), (true, vec![]), (true, vec![other])]
        );
        assert_eq!((scene.geoms[&there].refs, scene.geoms[&other].refs, scene.geom_pending), (1, 1, 1));
        // asked for as a shape never seen, and there once it has room
        assert_eq!(scene.avatar_morph(1, &shape), Some(refused));
        assert!(matches!(scene.geoms[&refused].state, GeomState::Pending) && scene.geom_pending == 2);
        let GeomState::Ready(uploaded) = ready(6) else { unreachable!() };
        scene.install_uploaded_geometry(refused, uploaded);
        assert!(scene.geom_drawn(&refused) && scene.geom_pending == 1);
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
        scene.refuse_mesh(key, first.faces.clone(), MeshSpace::default(), None, |f| released += f.vertex_count);
        assert_eq!(released, 9);
        assert!(!scene.geom_failed(&key));
        assert_eq!(scene.stand_in(key, None), Some(lesser));
        scene.frame += GEOM_KEEP_FRAMES + 1;
        scene.collect_unused_geometry(|_| panic!("retry too early"));
        assert!(matches!(scene.geoms[&key].state, GeomState::Refused));
        scene.idle_geometry.refused[0].at -= Duration::from_secs(9);
        scene.collect_unused_geometry(|_| panic!("released twice"));
        assert!(!scene.geoms.contains_key(&key));
        scene.geom_insert(key, GeomState::Pending);
        scene.refuse_mesh(key, Vec::new(), MeshSpace::default(), None, |_| unreachable!());
        scene.geom_insert(key, ready(12));
        scene.idle_geometry.refused[0].at -= Duration::from_secs(9);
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
            scene.refuse_mesh(key, vec![], MeshSpace::default(), None, |_| unreachable!());
            scene.frame += 1;
            if !pinned {
                scene.geom_unref(key);
            }
            scene.idle_geometry.refused[0].at -= Duration::from_secs(9);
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
