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

struct RefusedLevel {
    key: GeomKey,
    stamp: u32,
    at: Instant,
    space: MeshSpace,
    /// As it was when last looked at (`RANKED`).
    turn: Turn,
}

/// A refused level is asked for again after this long...
const RETRY_AFTER: Duration = Duration::from_secs(8);
/// ... and sooner when it is urgent (`Turn`).
const URGENT_AFTER: Duration = Duration::from_secs(2);
/// Urgent levels that may be tried in one window.
const URGENT_SLOTS: usize = 8;
/// Levels that the room left can hold, tried in one window: they are not
/// refused again, and hundreds of them came back at eight a second.
const FITTING_SLOTS: usize = 16;
/// Levels whose turn is told again in one window, besides the first ones:
/// it takes a dozen lookups or so for each, and thousands can wait. It is told
/// when the card refuses a level, and seldom changes afterwards.
const RANKED: usize = 512;

/// Who has the room of a full card first, the last one here before the
/// others. In the order of the refusals, a crowd left behind by the camera
/// kept its heavy levels, since the light ones it asked for waited with the
/// rest, and our clothes waited behind all of them for the room it held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    Others,
    /// Our avatar wears it: in front of the camera most of the time.
    Ours,
    /// It lets a heavier level of the same mesh go, that nothing asks for.
    MakesRoom,
    /// Our avatar wears it, and there is room for it now.
    OursFits,
}

impl Turn {
    fn urgent(self) -> bool {
        self > Turn::Others
    }
}

const UPLOAD_CHECKS: usize = super::GEOM_FREED_PER_FRAME / 8;

#[derive(Default)]
pub(super) struct IdleGeometry {
    /// What objects want, including pending levels and their substitutes.
    /// Separate from GeomEntry::refs, which counts bindings and pins.
    wanted: FastMap<GeomKey, usize>,
    /// Of these, the substitutes: drawn until what is asked for comes.
    standing: FastMap<GeomKey, usize>,
    superseded: VecDeque<GeomKey>,
    refused: VecDeque<RefusedLevel>,
    refusals: u64,
    /// Pace retries together. Hundreds of meshes can all have failed in
    /// the same frame and a retry builds the faces again on the CPU.
    retry_window: Option<Instant>,
    retry_slots: usize,
    retry_cursor: usize,
    /// One window in two goes by `Turn`, when something is urgent. The others
    /// go on in the order of the refusals, from where the last of them stopped.
    retry_turn: bool,
    retry_next: Option<usize>,
    /// Where the next levels whose turn is told again start.
    retry_ranked: usize,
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

    pub(super) fn wanted(&self, key: &GeomKey) -> bool {
        self.wanted.contains_key(key)
    }

    /// Something asks for this level itself, not only until another comes.
    fn asked(&self, key: &GeomKey) -> bool {
        self.wanted.get(key) > self.standing.get(key)
    }

    /// The card refused a level since the renderer started: it can be full
    /// whatever its readings say, and what nothing uses any more may have to
    /// leave sooner than usual.
    pub(super) fn refused_before(&self) -> bool {
        self.refusals > 0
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
        let full = !self.refused.is_empty();
        let (budget, normal, long, grace) = match pressure {
            // (a card that refuses is short of memory, whatever its readings
            // say; not at once: a camera that turns back finds them)
            0 if full && self.adaptive_reuse => (u64::MAX, 30, 120, 4),
            0 => (u64::MAX, GEOM_KEEP_FRAMES, GEOM_KEEP_FRAMES, GEOM_KEEP_FRAMES),
            1 => (32 << 20, 120, 240, 12),
            _ => (8 << 20, 30, 120, 4),
        };
        let (keep, compact, repeated) = if self.adaptive_reuse && (pressure > 0 || full) {
            if full && pressure > 0 {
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

    /// `ours`: whether our avatar wears the mesh of a level.
    fn turn(&self, key: &GeomKey, geoms: &FastMap<GeomKey, super::GeomEntry>, ours: impl Fn(&GeomKey) -> bool) -> Turn {
        // (the heavier level of ours is held: `Scene::keep_worn_level`)
        if ours(key) {
            return Turn::Ours;
        }
        let GeomKey::Mesh { id, lod, alt } = *key else {
            return Turn::Others;
        };
        let above = (lod + 1..4).flat_map(|lod| (0..=super::HIGH_BANDS).map(move |alt| (lod, alt)));
        let finer = (0..alt).filter(|_| lod == 3).map(|alt| (3, alt));
        let leaves = |(lod, alt)| {
            let key = GeomKey::Mesh { id, lod, alt };
            let held = |e: &super::GeomEntry| e.refs > 0 && matches!(e.state, super::GeomState::Ready(_));
            geoms.get(&key).is_some_and(held) && !self.asked(&key)
        };
        if above.chain(finer).any(leaves) {
            Turn::MakesRoom
        } else {
            Turn::Others
        }
    }

    #[cfg(test)]
    fn retry(&mut self, now: Instant) -> Option<(GeomKey, u32)> {
        self.retry_in_room(now, &mut None, 2, &FastMap::default(), |_| false)
    }

    pub(super) fn retry_in_room(
        &mut self,
        now: Instant,
        room: &mut Option<MeshSpace>,
        pressure: u8,
        geoms: &FastMap<GeomKey, super::GeomEntry>,
        ours: impl Fn(&GeomKey) -> bool,
    ) -> Option<(GeomKey, u32)> {
        let due = |level: &RefusedLevel| now.saturating_duration_since(level.at) >= RETRY_AFTER;
        if !due(self.refused.front()?) {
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
            // What is due comes first. Do not visit the same old failure 32
            // times while newer ones are too young.
            let waited = self.refused.partition_point(due);
            let mut refused = std::mem::take(&mut self.refused);
            let ready = &mut refused.make_contiguous()[..waited];
            self.retry_turn = !self.retry_turn;
            let mut urgent = 0;
            if self.retry_turn {
                let from = if self.retry_ranked < waited { self.retry_ranked } else { 0 };
                self.retry_ranked = from + RANKED;
                for level in ready.iter_mut().skip(from).take(RANKED) {
                    level.turn = self.turn(&level.key, geoms, &ours);
                }
                ready.sort_by_cached_key(|level| {
                    std::cmp::Reverse(match level.turn {
                        Turn::Ours if room.is_none_or(|mut room| room.admit(level.space)) => Turn::OursFits,
                        turn => turn,
                    })
                });
                // (the first ones may have been told long ago)
                for level in ready.iter_mut().take(URGENT_SLOTS) {
                    level.turn = self.turn(&level.key, geoms, &ours);
                }
                urgent = ready.iter().take(URGENT_SLOTS).take_while(|level| level.turn.urgent()).count();
            }
            let next = self.retry_next.take().unwrap_or(self.retry_cursor);
            if urgent > 0 {
                self.retry_next = Some(next);
                self.retry_cursor = 0;
            } else {
                // (so that nothing waits for ever behind those)
                ready.sort_by_key(|level| level.at);
                self.retry_cursor = next;
            }
            let fits = room.map_or(0, |mut room| {
                let fitting = refused.range(..waited).filter(|level| room.admit(level.space));
                fitting.take(FITTING_SLOTS).count()
            });
            let more = if open { 30 } else { (freed / (128 << 10)).min(30) as usize };
            self.retry_slots = (2 + more.max(urgent)).max(fits);
            self.refused = refused;
            self.retry_released = self.released;
            self.retry_window = Some(now);
            self.retry_checks = waited.min(32);
        }
        if self.retry_slots == 0 {
            return None;
        }

        if let Some(room) = room {
            // Bound the search even when every waiting level is too big.
            // Keep each deadline: a smaller level may already fit and the
            // oldest must not wait eight more seconds for the next opening.
            // (Without one, growth is possible again: all of them may try.)
            loop {
                self.retry_checks = self.retry_checks.checked_sub(1)?;
                if !self.refused.get(self.retry_cursor).is_some_and(due) {
                    self.retry_cursor = 0;
                }
                let level = &self.refused[self.retry_cursor];
                let key = &level.key;
                // Stale generations and unwanted entries can be retired
                // without preparing any vertices, even with no free room.
                let rebuild = geoms.get(key).is_some_and(|entry| {
                    entry.zero_since == level.stamp
                        && matches!(entry.state, super::GeomState::Refused)
                        && (entry.refs != 0 || self.wanted(key))
                });
                if !rebuild || room.admit(level.space) {
                    break;
                }
                self.retry_cursor += 1;
                self.retry_deferred += 1;
                self.changed = true;
            }
        } else {
            self.retry_cursor = 0;
        }
        let level = self.refused.remove(self.retry_cursor)?;
        // (the next ones move up: none is passed over, a few are told twice)
        self.retry_ranked = self.retry_ranked.saturating_sub(1);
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
                 adaptive_reuse={} mesh_hits={} protected_hits={} protected_kb={} retry_deferred={} released_for_upload={}",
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
                self.released_for_upload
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

    /// The same for the level an object draws until the one it asks for comes.
    pub(super) fn stand_in_changed(&mut self, old: Option<GeomKey>, new: Option<GeomKey>) {
        self.mesh_demand_changed(old, new);
        if old == new {
            return;
        }
        let standing = &mut self.idle_geometry.standing;
        if let Some(key) = old
            && let Some(users) = standing.get_mut(&key)
        {
            *users -= 1;
            if *users == 0 {
                standing.remove(&key);
            }
        }
        if let Some(key @ GeomKey::Mesh { .. }) = new {
            *standing.entry(key).or_default() += 1;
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
            let now = Instant::now();
            let turn = self.idle_geometry.turn(&key, &self.geoms, |key| self.meshes.ours(key));
            let at = if turn.urgent() {
                now.checked_sub(RETRY_AFTER - URGENT_AFTER).unwrap_or(now)
            } else {
                now
            };
            let refused = &mut self.idle_geometry.refused;
            let place = refused.partition_point(|level| level.at <= at);
            refused.insert(
                place,
                RefusedLevel {
                    key,
                    stamp: self.frame,
                    at,
                    space,
                    turn,
                },
            );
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
            space: MeshSpace::default(),
            turn: Turn::Others,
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
        let downloaded = uuid::Uuid::from_u128(4);
        scene.anims.get(&downloaded);
        let built_in = scene.anims.local_ids();
        assert!(!built_in.is_empty());

        assert!(!scene.change_store(&dir));
        assert!(scene.geoms.contains_key(&mesh), "the same grid: a relog keeps everything");

        // still held by the Build window's mesh details at the logout
        scene.geom_ref(mesh);
        scene.inspected_mesh = Some(uuid::Uuid::from_u128(1));
        let next = dir.join("next");
        assert!(scene.change_store(&next));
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

    /// In a crowd on a full card hundreds of levels wait: our clothes do not
    /// wait behind those of everybody else, who keep their turn.
    #[test]
    fn our_clothes_do_not_wait_behind_a_crowd() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        idle.refused.extend((0..400).map(|n| ticket(key(n), 0, start)));
        let ours = |k: &GeomKey| [key(170), key(390)].contains(k);
        let geoms = FastMap::default();
        let mut back = |window: u32| {
            let now = start + RETRY_AFTER + Duration::from_millis(250) * window;
            std::iter::from_fn(|| idle.retry_in_room(now, &mut None, 2, &geoms, ours).map(|(k, _)| k)).collect::<Vec<_>>()
        };
        assert_eq!(back(0), [170, 390, 0, 1].map(key));
        assert_eq!([1, 2, 3].map(&mut back), [[2, 3], [4, 5], [6, 7]].map(|w| w.map(key).to_vec()));
    }

    /// Nor does anything wait for ever: a small level is reached behind
    /// hundreds that are too large for what is left, half of them ours.
    #[test]
    fn a_small_level_is_reached_behind_a_long_queue() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let start = Instant::now();
        for n in 0..300 {
            scene.geom_insert(key(n), GeomState::Refused);
            scene.geom_ref(key(n));
            let space = MeshSpace::from_faces([(if n == 299 { 10 } else { 5000 }, 3)]);
            let mut level = ticket(key(n), scene.geoms[&key(n)].zero_since, start);
            level.space = space;
            scene.idle_geometry.refused.push_back(level);
        }
        let ours = |k: &GeomKey| (0..150).any(|n| *k == key(n));
        let room = MeshSpace::from_faces([(100, 100)]);
        let mut windows = 0..20;
        let found = windows.find_map(|window| {
            let now = start + RETRY_AFTER + Duration::from_millis(250) * window;
            scene.idle_geometry.retry_in_room(now, &mut Some(room), 2, &scene.geoms, ours)
        });
        assert_eq!(found.map(|(k, _)| k), Some(key(299)));
    }

    /// The camera has left a crowd and the room that it held is there: the
    /// hundreds of levels refused meanwhile are back in seconds, and no more
    /// than what fits is tried.
    #[test]
    fn what_fits_in_the_room_left_comes_back_fast() {
        for (fit, seconds) in [(400, 7), (25, 1)] {
            let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
            let start = Instant::now();
            for n in 0..400 {
                scene.geom_insert(key(n), GeomState::Refused);
                scene.geom_ref(key(n));
                let mut level = ticket(key(n), scene.geoms[&key(n)].zero_since, start);
                level.space = MeshSpace::from_faces([(10, 3)]);
                scene.idle_geometry.refused.push_back(level);
            }
            let (mut left, mut back) = (fit, 0);
            for window in 0..seconds * 4 {
                let now = start + RETRY_AFTER + Duration::from_millis(250) * window;
                let mut room = Some(MeshSpace::from_faces([(left * 10, 1 << 20)]));
                let tried =
                    std::iter::from_fn(|| scene.idle_geometry.retry_in_room(now, &mut room, 2, &scene.geoms, |_| false)).count() as u32;
                (left, back) = (left - tried, back + tried);
            }
            assert_eq!(back, fit);
        }
    }

    /// The camera comes back to our avatar on a full card: its clothes had no
    /// room, and are asked for again before those of the others.
    #[test]
    fn what_our_avatar_wears_does_not_wait_with_the_others() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let (data, _) = crate::demo::lod_repair::asset(true).unwrap();
        let header = aurora_assets::parse_mesh_header(&data).unwrap();
        let data = Arc::new(data);
        let level = |n: u128| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(n),
            lod: 3,
            alt: 0,
        };
        for (n, own) in [(1, false), (2, true), (3, false)] {
            let id = uuid::Uuid::from_u128(n);
            scene.meshes.insert_local(id, data.clone(), header.clone(), None);
            scene.meshes.need(id, 900.0, own);
            scene.geom_insert(level(n), GeomState::Pending);
            scene.geom_ref(level(n));
            scene.refuse_mesh(level(n), Vec::new(), MeshSpace::default(), |_| unreachable!());
        }
        let now = Instant::now();
        let waiting = |scene: &Scene| [1, 2, 3].map(|n| matches!(scene.geoms[&level(n)].state, GeomState::Refused));
        scene.collect_geometry(now + Duration::from_millis(1500), None, |_| unreachable!());
        assert_eq!(waiting(&scene), [true; 3]);
        scene.collect_geometry(now + Duration::from_millis(2100), None, |_| unreachable!());
        assert_eq!(waiting(&scene), [true, false, true]);
        scene.collect_geometry(now + Duration::from_millis(7500), None, |_| unreachable!());
        assert_eq!(waiting(&scene), [true, false, true]);
        scene.collect_geometry(now + Duration::from_millis(8100), None, |_| unreachable!());
        assert_eq!(waiting(&scene), [false; 3]);
    }

    /// Our jacket seen by a camera that goes away and comes back: `leave`
    /// and `back` bind the level it draws, as a sync does.
    struct Jacket {
        scene: Scene,
        idx: usize,
    }

    impl Jacket {
        const CLOSE: GeomKey = Self::level(3, 1);
        const LIGHT: GeomKey = Self::level(3, 3);
        const FAR: GeomKey = Self::level(2, 0);

        const fn level(lod: u8, alt: u8) -> GeomKey {
            GeomKey::Mesh {
                id: uuid::Uuid::from_u128(77),
                lod,
                alt,
            }
        }

        fn new() -> Self {
            let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
            scene.geom_insert(Self::CLOSE, ready(12));
            scene.geom_insert(Self::LIGHT, ready(6));
            scene.geom_insert(Self::FAR, ready(3));
            let idx = scene.gpu.len();
            scene.gpu.push(Default::default());
            let mut jacket = Self { scene, idx };
            jacket.draw(true, Self::CLOSE);
            jacket
        }

        fn draw(&mut self, own: bool, key: GeomKey) {
            let old = self.scene.gpu[self.idx].geom.replace(key);
            self.scene.geom_ref(key);
            self.scene.keep_worn_level(self.idx, own, old);
            if let Some(old) = old {
                self.scene.geom_unref(old);
            }
        }

        fn wait(&mut self, frames: u32) {
            for _ in 0..frames {
                self.scene.frame += 1;
                self.scene.collect_geometry(Instant::now(), None, |_| {});
            }
        }

        fn still_there(&self) -> bool {
            self.scene.geom_drawn(&Self::CLOSE)
        }
    }

    /// The camera visits other avatars for a minute, on a card with room or
    /// not: what we wear is still there at its return, whichever version of
    /// its high level is asked for then. That of the others left.
    #[test]
    fn our_outfit_is_still_there_when_the_camera_comes_back() {
        for (own, pressure) in [(true, 0), (true, 2), (false, 0), (false, 2)] {
            let mut jacket = Jacket::new();
            jacket.scene.geometry_pressure = pressure;
            // (through a lighter version of the same level first)
            for key in [Jacket::LIGHT, Jacket::FAR, Jacket::FAR] {
                jacket.draw(own, key);
            }
            jacket.wait(3600);
            assert_eq!(jacket.still_there(), own, "ours: {own}, pressure {pressure}");
            for wanted in [Jacket::level(3, 0), Jacket::level(3, 2)] {
                for state in [GeomState::Pending, GeomState::Refused] {
                    jacket.scene.geom_insert(wanted, state);
                    let shown = jacket.scene.stand_in(wanted, Some(Jacket::FAR));
                    assert_eq!(shown.filter(|k| *k == Jacket::CLOSE).is_some(), own);
                }
            }
        }
    }

    /// Back by degrees, it takes the version it had rather than wait for the
    /// one in between, and never one coarser than what it draws.
    #[test]
    fn the_version_kept_shows_as_soon_as_the_camera_is_nearer() {
        let mut jacket = Jacket::new();
        let wanted = Jacket::level(3, 2);
        jacket.scene.geom_insert(wanted, GeomState::Refused);
        let shown = |drawn| jacket.scene.stand_in(wanted, Some(drawn));
        assert_eq!(shown(Jacket::FAR), Some(Jacket::CLOSE));
        assert_eq!(shown(Jacket::LIGHT), Some(Jacket::CLOSE));
        assert_eq!(shown(Jacket::CLOSE), Some(Jacket::CLOSE));
        jacket.scene.geoms.remove(&Jacket::CLOSE);
        let shown = |drawn| jacket.scene.stand_in(wanted, Some(drawn));
        assert_eq!([Jacket::FAR, Jacket::LIGHT].map(shown), [Some(Jacket::LIGHT); 2]);
    }

    /// Kept while it is worn, and only while a coarser level is drawn.
    #[test]
    fn what_we_take_off_leaves_the_card() {
        let mut jacket = Jacket::new();
        jacket.draw(true, Jacket::FAR);
        assert_eq!(jacket.scene.gpu[jacket.idx].kept_geom, Some(Jacket::CLOSE));
        jacket.draw(true, Jacket::CLOSE);
        assert_eq!(jacket.scene.gpu[jacket.idx].kept_geom, None);
        assert_eq!(jacket.scene.geoms[&Jacket::CLOSE].refs, 1);
        jacket.draw(true, Jacket::FAR);
        jacket.scene.keep_worn_level(jacket.idx, false, None);
        assert_eq!(jacket.scene.gpu[jacket.idx].kept_geom, None);
        jacket.wait(GEOM_KEEP_FRAMES + 2);
        assert!(!jacket.still_there());
    }

    /// Whatever the readings of the card say, a refusal means that it is
    /// full: as long as a level waits for room, what nothing draws any more
    /// leaves within a second or two, not ten.
    #[test]
    fn a_card_that_refuses_gets_the_unused_levels_back_soon() {
        let hair = GeomKey::Mesh {
            id: uuid::Uuid::from_u128(78),
            lod: 3,
            alt: 0,
        };
        for (refused, waits, frames) in [(false, false, GEOM_KEEP_FRAMES), (true, false, GEOM_KEEP_FRAMES), (true, true, 75)] {
            let mut jacket = Jacket::new();
            jacket.scene.idle_geometry.adaptive_reuse = true;
            if refused {
                jacket.scene.geom_insert(hair, GeomState::Pending);
                jacket.scene.geom_ref(hair);
                jacket.scene.refuse_mesh(hair, Vec::new(), MeshSpace::default(), |_| unreachable!());
            }
            if !waits {
                jacket.scene.idle_geometry.refused.clear();
            }
            jacket.draw(false, Jacket::FAR);
            jacket.wait(frames);
            assert!(jacket.still_there(), "refused: {refused}, waits: {waits}");
            jacket.wait(1);
            assert!(!jacket.still_there(), "refused: {refused}, waits: {waits}");
        }
    }

    /// A camera back from a crowd, on a full card: the heavy jackets of the
    /// crowd hold the room that ours needs. The light ones it asks for now
    /// come first, for the heavy ones to go.
    #[test]
    fn what_lets_a_heavier_level_go_comes_first() {
        let mut jacket = Jacket::new();
        jacket.scene.geoms.get_mut(&Jacket::FAR).unwrap().state = GeomState::Refused;
        let turn = |scene: &Scene, key, ours: bool| scene.idle_geometry.turn(&key, &scene.geoms, |_| ours);
        assert!(Turn::OursFits > Turn::MakesRoom && Turn::MakesRoom > Turn::Ours && Turn::Ours > Turn::Others);
        for wanted in [Jacket::FAR, Jacket::LIGHT] {
            // before the heavy one is told to stand in for it, and after
            for shown in [None, Some(Jacket::CLOSE)] {
                jacket.scene.update_mesh_demand(jacket.idx, Some(wanted), shown);
                assert_eq!(turn(&jacket.scene, wanted, false), Turn::MakesRoom);
                assert_eq!(turn(&jacket.scene, wanted, true), Turn::Ours);
            }
        }
        // somebody else still wants the heavy one: it stays
        jacket.scene.gpu.push(Default::default());
        jacket.scene.update_mesh_demand(jacket.idx + 1, Some(Jacket::CLOSE), None);
        assert_eq!(turn(&jacket.scene, Jacket::FAR, false), Turn::Others);
        // nor does the light one of a mesh that shows nothing yet
        jacket.scene.update_mesh_demand(jacket.idx + 1, None, None);
        assert_eq!(turn(&jacket.scene, Jacket::FAR, false), Turn::MakesRoom);
        jacket.scene.geom_unref(Jacket::CLOSE);
        assert_eq!(turn(&jacket.scene, Jacket::FAR, false), Turn::Others);
    }

    /// The camera is back from a crowd, on a card that has room for four more
    /// heavy levels: 300 of them, that nobody asks for any more, hold it
    /// until the light ones that replace them come, and 40 pieces of our
    /// outfit wait. Tells how many still do after `seconds`.
    fn ours_waiting_after(seconds: u32) -> usize {
        const HEAVY: u32 = 3_000;
        const LIGHT: u32 = 700;
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geometry_pressure = 2;
        scene.idle_geometry.adaptive_reuse = true;
        let (data, _) = crate::demo::lod_repair::asset(true).unwrap();
        let header = aurora_assets::parse_mesh_header(&data).unwrap();
        let data = Arc::new(data);
        let level = |n: usize, heavy: bool| GeomKey::Mesh {
            id: uuid::Uuid::from_u128(n as u128),
            lod: if heavy { 3 } else { 2 },
            alt: 0,
        };
        let ours = |n: usize| n % 8 == 7 && n < 320;
        let first = scene.gpu.len();
        for n in 0..340 {
            let id = uuid::Uuid::from_u128(n as u128);
            scene.meshes.insert_local(id, data.clone(), header.clone(), None);
            scene.meshes.need(id, 40.0, ours(n));
            let drawn = level(n, !ours(n));
            scene.geom_insert(drawn, ready(if ours(n) { LIGHT } else { HEAVY }));
            scene.geom_ref(drawn);
            scene.gpu.push(super::super::ObjGpu {
                geom: Some(drawn),
                ..Default::default()
            });
            scene.update_mesh_demand(first + n, Some(level(n, ours(n))), None);
        }
        let (start, mut room) = (Instant::now(), 4 * HEAVY);
        for frame in 0..seconds * 60 {
            let now = start + Duration::from_millis(1000) * frame / 60;
            scene.frame += 1;
            for n in 0..340 {
                let (wanted, drawn) = (level(n, ours(n)), scene.gpu[first + n].geom.unwrap());
                if drawn == wanted || scene.geoms.contains_key(&wanted) {
                    continue;
                }
                let need = if ours(n) { HEAVY } else { LIGHT };
                scene.geom_insert(wanted, GeomState::Pending);
                scene.update_mesh_demand(first + n, Some(wanted), None);
                if need <= room {
                    room -= need;
                    scene.geom_pending -= 1;
                    scene.geoms.get_mut(&wanted).unwrap().state = ready(need);
                    scene.gpu[first + n].geom = Some(wanted);
                    scene.geom_ref(wanted);
                    scene.geom_unref(drawn);
                    scene.update_mesh_demand(first + n, Some(wanted), None);
                    continue;
                }
                let real = Instant::now();
                scene.refuse_mesh(wanted, Vec::new(), MeshSpace::from_faces([(need, 3)]), |_| unreachable!());
                scene.update_mesh_demand(first + n, Some(wanted), Some(drawn));
                // (refused at the time of this test's clock)
                let refused = &mut scene.idle_geometry.refused;
                let place = refused.iter().position(|l| l.key == wanted).unwrap();
                let mut level = refused.remove(place).unwrap();
                level.at = now - real.saturating_duration_since(level.at);
                let place = refused.partition_point(|l| l.at <= level.at);
                refused.insert(place, level);
            }
            let free = MeshSpace::from_faces([(room, 1 << 20)]);
            scene.collect_geometry(now, Some(free), |face| room += face.vertex_count);
        }
        (0..340)
            .filter(|&n| ours(n) && scene.gpu[first + n].geom != Some(level(n, true)))
            .count()
    }

    #[test]
    fn a_crowd_left_behind_gives_its_room_to_our_outfit() {
        assert_eq!(ours_waiting_after(6), 0);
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
            scene.refuse_mesh(key, Vec::new(), need, |_| unreachable!());
            scene.idle_geometry.refused[i].at = start;
        }
        let due = start + Duration::from_secs(8);
        let small = MeshSpace::from_faces([(9, 12)]);
        scene.collect_geometry(due, Some(small), |_| unreachable!());
        assert_eq!(scene.idle_geometry.refused.len(), 3);
        assert_eq!(scene.geom_pending, 1);
        assert!(matches!(scene.geoms[&levels[1]].state, GeomState::Pending));
        assert!(matches!(scene.geoms[&levels[0]].state, GeomState::Refused));
        assert_eq!(scene.idle_geometry.retry_deferred, 3);
        assert_eq!(scene.idle_geometry.refused[0].at, start);
        // The large unpinned level must wake its waiters once growth
        // is possible. Its existing deadline has already elapsed.
        scene.collect_geometry(due + Duration::from_millis(1), None, |_| unreachable!());
        assert!(!scene.geoms.contains_key(&levels[0]));
        assert_eq!(scene.idle_geometry.refused.len(), 2);
        // A newly freed range makes one more level viable during cooldown.
        scene.collect_geometry(due + Duration::from_millis(250), Some(small), |_| unreachable!());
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
            assert_eq!(idle.retry_in_room(due, &mut full, 2, &geoms, |_| false), None);
        }
        assert_eq!(idle.retry_deferred, 1);
        assert_eq!(
            idle.retry_in_room(due + Duration::from_millis(250), &mut full, 2, &geoms, |_| false),
            None
        );
        assert_eq!(idle.retry_deferred, 2);
        let mut free = Some(MeshSpace::from_faces([(23, 4)]));
        assert_eq!(
            idle.retry_in_room(due + Duration::from_millis(500), &mut free, 2, &geoms, |_| false),
            Some((key(1), 0))
        );
    }

    /// `count` levels too big for the room left, in the order of their keys.
    /// Nothing asks for the first `stale` ones any more: they leave the queue.
    fn long_queue(count: usize, stale: u64, start: Instant) -> (IdleGeometry, FastMap<GeomKey, super::super::GeomEntry>) {
        let mut idle = IdleGeometry::default();
        let mut geoms = FastMap::default();
        for n in 0..count as u64 {
            idle.refused.push_back(RefusedLevel {
                space: MeshSpace::from_faces([(900, 3)]),
                ..ticket(key(n), 5, start + Duration::from_micros(n))
            });
            geoms.insert(
                key(n),
                super::super::GeomEntry {
                    state: GeomState::Refused,
                    refs: u32::from(n >= stale),
                    zero_since: 5,
                },
            );
        }
        (idle, geoms)
    }

    /// Thousands of levels wait in a crowd: a window tells the turn of some of
    /// them only, and comes to all of them in the next ones.
    #[test]
    fn a_long_queue_is_ranked_a_part_at_a_time() {
        let start = Instant::now();
        let count = 4 * RANKED;
        let (mut idle, geoms) = long_queue(count, 0, start);
        // (put on once refused, so that its turn is not known: the last one)
        let ours = key(count as u64 - 1);
        let mut found = None;
        for window in 0..8u32 {
            let looked = std::cell::Cell::new(0);
            let is_ours = |key: &GeomKey| {
                looked.set(looked.get() + 1);
                *key == ours
            };
            let now = start + Duration::from_secs(9) + Duration::from_millis(250) * window;
            idle.retry_in_room(now, &mut Some(MeshSpace::default()), 2, &geoms, is_ours);
            assert!(looked.get() <= RANKED + URGENT_SLOTS, "window {window}: {}", looked.get());
            if idle.refused[0].key == ours {
                found = found.or(Some(window));
            }
        }
        assert_eq!(found, Some(6), "the fourth window that ranks");
        // taken off since: it does not hold its place
        for window in 8..16u32 {
            let now = start + Duration::from_secs(9) + Duration::from_millis(250) * window;
            idle.retry_in_room(now, &mut Some(MeshSpace::default()), 2, &geoms, |_| false);
        }
        assert_eq!(idle.refused[0].key, key(0));
        assert!(idle.refused.iter().all(|level| level.turn == Turn::Others));
    }

    /// The levels that leave the queue move the next ones up: the ranking
    /// goes on from where it stopped, and passes none of them over.
    #[test]
    fn what_leaves_a_long_queue_hides_no_level_from_the_ranking() {
        let start = Instant::now();
        let (mut idle, geoms) = long_queue(3 * RANKED, 2, start);
        // the first one that the first window does not come to
        let ours = key(RANKED as u64);
        let mut left = 0;
        for window in 0..3u32 {
            let now = start + Duration::from_secs(9) + Duration::from_millis(250) * window;
            let mut full = Some(MeshSpace::default());
            while idle.retry_in_room(now, &mut full, 2, &geoms, |key| *key == ours).is_some() {
                left += 1;
            }
        }
        assert_eq!(left, 2);
        assert_eq!(idle.refused[0].key, ours, "found by the second window that ranks");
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
                space: MeshSpace::from_faces([(900, 3)]),
                turn: Turn::Others,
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
            assert!(idle.retry_in_room(due, &mut full, 2, &geoms, |_| false).is_none());
        }
        assert_eq!(idle.retry_deferred, 32);
        let later = due + Duration::from_millis(250);
        // An outdated ticket, followed by a level with no more users.
        for n in [49, 50] {
            assert_eq!(idle.retry_in_room(later, &mut full, 2, &geoms, |_| false), Some((key(n), 5)));
        }
        assert_eq!(idle.refused.len(), 68);
        assert_eq!(idle.retry(later + Duration::from_millis(250)), Some((key(0), 5)));
    }

    #[test]
    fn what_was_refused_while_nothing_is_short_soon_comes_back() {
        let mut idle = IdleGeometry::default();
        let start = Instant::now();
        idle.refused.extend((0..70).map(|n| RefusedLevel {
            space: MeshSpace::from_faces([(3, 3)]),
            ..ticket(key(n), 0, start)
        }));
        let mut full = Some(MeshSpace::default());
        for (window, room, pressure, back) in [
            (0, &mut full, 0, 2),
            (1, &mut None, 2, 2),
            (2, &mut None, 0, 32),
            (3, &mut None, 0, 32),
        ] {
            let now = start + Duration::from_secs(8) + Duration::from_millis(250) * window;
            let come = (0..100).filter(|_| idle.retry_in_room(now, room, pressure, &FastMap::default(), |_| false).is_some());
            assert_eq!(come.count(), back, "in window {window}");
        }
        assert_eq!(idle.refused.len(), 2);
        // a prim as well: dropped, so that what waits for it asks again
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.geom_insert(key(9), GeomState::Pending);
        scene.refuse_mesh(key(9), vec![], MeshSpace::default(), |_| unreachable!());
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
        scene.refuse_mesh(refused, vec![], MeshSpace::default(), |_| unreachable!());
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
        scene.refuse_mesh(key, first.faces.clone(), MeshSpace::default(), |f| released += f.vertex_count);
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
        scene.refuse_mesh(key, Vec::new(), MeshSpace::default(), |_| unreachable!());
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
            scene.refuse_mesh(key, vec![], MeshSpace::default(), |_| unreachable!());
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
