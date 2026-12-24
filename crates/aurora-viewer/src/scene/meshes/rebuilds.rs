//! Distinguish a new level from another preparation of the same mesh,
//! level and variant. No asset identifiers are recorded in the log.

use super::{GeomKey, Instant, MeshStreamer, Stage, Uuid, wanted_code};

#[derive(Default)]
pub(super) struct Stats {
    first: u64,
    pub(super) cached_first: u64,
    repeated: u64,
    after_refusal: u64,
    cancelled: u64,
    changed: bool,
    logged: Option<Instant>,
}

impl Stats {
    pub(super) fn report(&mut self, now: Instant, final_sample: bool) {
        if !self.changed || !final_sample && self.logged.is_some_and(|last| now.duration_since(last).as_secs() < 10) {
            return;
        }
        self.logged = Some(now);
        self.changed = false;
        log::info!(
            "mesh builds: first={} repeated={} repeated_after_refusal={} cancelled_before_build={} cached_high_first={}",
            self.first,
            self.repeated,
            self.after_refusal,
            self.cancelled,
            self.cached_first
        );
    }
}

impl MeshStreamer {
    /// A real geometry reached the upload step. A failed parse, an empty
    /// cache lookup or a generated variant identical to the original does
    /// not count. A refusal is a subset of the repeated preparations.
    pub(in crate::scene) fn on_level_prepared(&mut self, id: &Uuid, lod: u8, alt: u8, build: u64) -> bool {
        if !self.on_geometry_done(id, lod, alt, build) {
            return false;
        }
        self.record_prepared(id, lod, alt);
        true
    }

    pub(super) fn record_prepared(&mut self, id: &Uuid, lod: u8, alt: u8) {
        let code = wanted_code(lod, alt);
        if let Some(e) = self.entries.get_mut(id) {
            let bit = 1 << code;
            if e.prepared & bit == 0 {
                self.rebuilds.first += 1;
            } else {
                e.rebuilt |= bit;
                self.rebuilds.repeated += 1;
                self.rebuilds.after_refusal += u64::from(e.refused & bit != 0);
            }
            e.prepared |= bit;
            e.refused &= !bit;
            self.rebuilds.changed = true;
        }
    }

    pub(in crate::scene) fn level_refused(&mut self, key: GeomKey) {
        if let GeomKey::Mesh { id, lod, alt } = key
            && let Some(e) = self.entries.get_mut(&id)
        {
            e.refused |= 1 << wanted_code(lod, alt);
        }
    }

    pub(in crate::scene) fn note_reuse(&mut self, key: GeomKey) {
        if let GeomKey::Mesh { id, lod, alt } = key
            && let Some(e) = self.entries.get_mut(&id)
        {
            e.reused |= 1 << wanted_code(lod, alt);
        }
    }

    /// Keep the rebuild count separate from hits. A generated level may
    /// require the simplifier again, even before its first round trip.
    pub(in crate::scene) fn level_history(&self, key: &GeomKey) -> (bool, bool) {
        if let &GeomKey::Mesh { id, lod, alt } = key
            && let Some(e) = self.entries.get(&id)
        {
            let bit = 1 << wanted_code(lod, alt);
            return (
                e.rebuilt & bit != 0,
                e.reused & bit != 0 || e.made(lod, alt) == super::MADE_GENERATED,
            );
        }
        (false, false)
    }

    /// The geometry cache can outlive a disk read, a long download or
    /// the wait for admission to the workers. Only protect live requests.
    pub(in crate::scene) fn level_pending(&self, key: &GeomKey) -> bool {
        let &GeomKey::Mesh { id, lod, alt } = key else { return false };
        let code = wanted_code(lod, alt);
        self.entries.get(&id).is_some_and(|e| {
            e.building.contains_key(&code)
                || e.held.contains(&code)
                || (e.wanted_lods.contains(&code) && (e.stage != Stage::Failed || e.retries()))
        })
    }

    /// Only unscheduled work can be withdrawn. A job already dispatched
    /// still delivers its result, including when another user arrives.
    pub(in crate::scene) fn cancel_queued_level(&mut self, key: GeomKey) -> bool {
        let GeomKey::Mesh { id, lod, alt } = key else { return false };
        let Some(e) = self.entries.get_mut(&id) else { return false };
        let code = wanted_code(lod, alt);
        if e.local || e.wanted_physics || e.external & (1 << code) != 0 || e.building.contains_key(&code) {
            return false;
        }
        let queued = e.wanted_lods.remove(&code);
        let held = e.held.remove(&code);
        if !queued && !held {
            return false;
        }
        if e.held.is_empty()
            && let Some(since) = e.held_since.take()
        {
            // A disk miss can just have parked this level. Retire its
            // ticket at either end in constant time. As in skip_finished,
            // stale tickets in the middle are skipped on release.
            let ticket = (id, since);
            if self.held.back() == Some(&ticket) {
                self.held.pop_back();
                self.local_cursor = self.local_cursor.min(self.held.len());
                self.oldest_cursor = self.oldest_cursor.min(self.held.len());
            } else if self.held.front() == Some(&ticket) {
                self.held.pop_front();
                self.local_cursor = self.local_cursor.saturating_sub(1);
                self.oldest_cursor = self.oldest_cursor.saturating_sub(1);
            }
        }
        e.kept_tries &= !(1 << code);
        if code == 3 {
            e.first_view = None;
        }
        self.admission.withdrawn(e);
        self.rebuilds.cancelled += 1;
        self.rebuilds.changed = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_a_second_real_geometry_of_the_same_level_and_variant_counts() {
        let mut meshes = MeshStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(100);
        let other = Uuid::from_u128(101);
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        let prepare = |s: &mut MeshStreamer, id, lod, alt| {
            let build = s.test_build(id, lod, alt);
            assert!(s.on_level_prepared(&id, lod, alt, build));
            assert!(!s.on_level_prepared(&id, lod, alt, build));
        };
        prepare(&mut meshes, id, 3, 0);
        meshes.level_refused(key);
        prepare(&mut meshes, other, 3, 0);
        prepare(&mut meshes, id, 2, 0);
        prepare(&mut meshes, id, 3, 1);
        assert_eq!(meshes.rebuilds.first, 4);
        assert_eq!(meshes.rebuilds.repeated, 0);
        assert_eq!(meshes.level_history(&key), (false, false));
        meshes.note_reuse(key);
        assert_eq!(meshes.level_history(&key), (false, true));
        meshes.unwant(&id);
        prepare(&mut meshes, id, 3, 0);
        prepare(&mut meshes, id, 3, 0);
        assert_eq!(meshes.rebuilds.repeated, 2);
        assert_eq!(meshes.rebuilds.after_refusal, 1);
        assert_eq!(meshes.level_history(&key), (true, true));
        assert_eq!(meshes.level_history(&GeomKey::Mesh { id, lod: 3, alt: 1 }), (false, false));
    }

    #[test]
    fn only_a_current_build_can_update_counts_and_history() {
        let mut s = MeshStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(103);
        let old = s.test_build(id, 2, 0);
        s.gpu_reset();
        let new = s.test_build(id, 2, 0);
        assert!(!s.on_level_prepared(&id, 2, 0, old));
        assert_eq!((s.builds, s.first_builds, s.rebuilds.first), (1, 1, 0));
        assert!(s.on_level_prepared(&id, 2, 0, new));
        assert_eq!((s.builds, s.first_builds, s.rebuilds.first), (0, 0, 1));
        let again = s.test_build(id, 2, 0);
        assert!(!s.on_geometry_done(&id, 2, 0, new));
        assert_eq!((s.builds, s.first_builds), (1, 1));
        assert!(s.on_geometry_done(&id, 2, 0, again));
        assert_eq!((s.builds, s.first_builds), (0, 0));
    }

    #[test]
    fn a_request_during_a_build_uses_the_result_already_in_flight() {
        let mut s = MeshStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(101);
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        let build = s.test_build(id, 3, 0);
        s.want_variant(id, 3, 0);
        assert!(s.level_pending(&key));
        assert!(!s.cancel_queued_level(key));
        assert!(s.on_level_prepared(&id, 3, 0, build));
        assert!(!s.level_pending(&key));
        assert!(s.todo.is_empty());
    }

    #[test]
    fn withdrawing_the_last_scene_level_keeps_a_separate_export_request() {
        use crate::scene::{AvatarLibrary, GeomState, Scene};
        let mut scene = Scene::new(Default::default(), std::sync::Arc::new(AvatarLibrary::load()));
        let id = Uuid::from_u128(104);
        let low = GeomKey::Mesh { id, lod: 2, alt: 0 };
        let high = GeomKey::Mesh { id, lod: 3, alt: 0 };
        scene.meshes.want(id, 3);
        scene.meshes.want_variant(id, 2, 0);
        scene.geom_insert(low, GeomState::Pending);
        scene.mesh_demand_changed(None, Some(low));
        scene.mesh_demand_changed(Some(low), None);
        scene.cancel_superseded_meshes();
        assert!(!scene.geoms.contains_key(&low));
        assert!(!scene.meshes.level_pending(&low));
        assert!(scene.meshes.level_pending(&high));
    }

    #[test]
    fn a_held_variant_can_be_withdrawn_but_an_export_or_physics_request_survives() {
        let mut s = MeshStreamer::new(PathBuf::new());
        s.after_load = true;
        let id = Uuid::from_u128(102);
        let key = GeomKey::Mesh { id, lod: 1, alt: 1 };
        s.test_uploaded_level(id, 1);
        s.set_hold(true, Instant::now());
        s.want_variant(id, 1, 1);
        assert!(s.level_pending(&key));
        assert!(s.cancel_queued_level(key));
        assert!(!s.level_pending(&key));
        assert_eq!(s.release_held(), 0);
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        s.want_variant(id, 3, 0);
        s.want_physics(id, true);
        assert!(!s.cancel_queued_level(key));
        s.want_physics(id, false);
        s.want(id, 3);
        assert!(!s.cancel_queued_level(key));
        s.want_variant(id, 2, 0);
        assert!(s.cancel_queued_level(GeomKey::Mesh { id, lod: 2, alt: 0 }));
        assert!(s.level_pending(&key));
        assert_eq!(s.rebuilds.cancelled, 2);
    }
}
