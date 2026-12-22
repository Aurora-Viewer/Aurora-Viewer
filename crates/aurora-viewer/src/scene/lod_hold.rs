//! When the generated levels of detail are made: once the scene has loaded.
//!
//! With "Repair poor levels of detail" or "Lighten dense meshes seen from a
//! distance" on, a mesh is drawn as uploaded first and its generated levels
//! are made afterwards (meshes.rs, "Shown as uploaded first"). While the
//! scene loads they are held back (`MeshStreamer::set_hold`): the block of
//! the high level a repair downloads and the simplifier's job would compete
//! with the meshes and textures still arriving, for the connections to the
//! asset servers and for the job pool. Aurora's own: the reference viewers
//! draw every level as uploaded.
//!
//! **The signal.** The scene loads while:
//! - a mesh arrives (`MeshStreamer::loading`): a download that what is
//!   shown first waits for, a disk cache read or a parse not kept yet, a
//!   first geometry not on the GPU yet. Any of them, since a mesh not shown
//!   yet is what the generated levels must not delay;
//! - more than `TEXTURES_QUIET` textures are downloading or decoding
//!   (`TextureStats::fetching`, `decoding`). Not none: a few textures
//!   refine at every move of the camera, which is not an arrival, and each
//!   takes one thread of a pool of a dozen or more.
//!
//! It is calm once neither was true for `QUIET`, so that a gap between two
//! bursts of an arrival does not let everything go. `Jobs::pending` is not
//! read: it counts every job, those of the generated levels too, which
//! would hold each other back; the downloads and jobs of the generated
//! levels are left out of `MeshStreamer::loading` for the same reason.
//!
//! A short idle interval can serve a few requested levels whose blocks
//! are already in memory. Only static meshes qualify: their jobs cannot
//! recruit extra workers to process faces. Arrival, the visible textures,
//! pending uploads, pipeline builds and other jobs take priority. Neither the usual
//! two-second hold nor the maximum wait of the remaining meshes changes.
//!
//! **Never for ever.** A busy region may never stop streaming (avatars
//! come and go, the camera turns). The levels of a mesh held for `LONGEST`
//! (30 s, or the seconds of `AURORA_LOD_AFTER_LOAD`) are let go although
//! the scene still loads. Each mesh waits its own time
//! (`MeshStreamer::release_held_since`): in an arrival longer than that,
//! the generated levels are made in the order and at the pace the meshes
//! came, `LONGEST` later, and not all together when the first one has
//! waited long enough, which flooded the job pool.
//!
//! **What the disk cache kept does not wait.** In a place seen before, the
//! generated levels were made by an earlier visit and kept
//! (`level_cache`): reading them back costs neither a download nor the
//! simplifier. The first geometry of a level under the high one takes the
//! repaired level kept (`MeshEntry::takes_kept`). A lighter version of the
//! high level, asked for once the level as uploaded is drawn, is tried
//! from the cache alone while the scene loads (`MeshEntry::tries_kept`):
//! held back like the others, the dense high levels were drawn for the
//! time of the hold (on the grid 36 million triangles at the peak of an
//! arrival in a busy region, for 16 in the order before). A job that finds
//! nothing kept makes nothing, and the version is held back then
//! (`Scene::geometry_not_kept`).
//!
//! **Shown meanwhile** (`Scene::stand_in`). An object that wants a
//! generated geometry not made yet draws the level as uploaded: when it has
//! nothing else to draw, and when the generated one is held back (the
//! scene loads: every level is drawn as with the setting off). An object
//! that already draws another level while the scene is calm keeps it for
//! the few frames of the job, as before: a poor level does not flash at
//! each change of level.

use super::{GeomKey, Scene, sync_plan};
use std::time::{Duration, Instant};

/// Textures downloading or decoding at once under which the textures are
/// not an arrival (the module comment).
pub(super) const TEXTURES_QUIET: usize = 8;

/// Time without loading after which the scene is calm.
const QUIET: Duration = Duration::from_secs(2);

/// Uninterrupted idle time before each small batch already in memory.
const LOCAL_QUIET: Duration = Duration::from_millis(250);

/// Bound the number of mesh entries checked as well as the jobs started.
pub(super) const LOCAL_BATCH: usize = 4;

/// The longest a generated level is held back while the scene loads.
const LONGEST: Duration = Duration::from_secs(30);

/// `AURORA_LOD_AFTER_LOAD` (docs/TESTING.md): `off` is the order before
/// (None: a level built generated first, nothing held back), a number the
/// longest hold in seconds (0: never held back, only shown as uploaded
/// first), anything else or nothing the default.
fn longest_from(value: Option<&str>) -> Option<Duration> {
    let value = value.map(str::trim);
    if value.is_some_and(|v| v.eq_ignore_ascii_case("off")) {
        return None;
    }
    let seconds = value.and_then(|v| v.parse::<f32>().ok()).filter(|s| s.is_finite() && *s >= 0.0);
    Some(seconds.map_or(LONGEST, |s| Duration::from_secs_f32(s.min(3600.0))))
}

/// The longest hold; None: the generated levels are made first, as before.
pub(super) fn longest() -> Option<Duration> {
    static LONGEST_SET: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *LONGEST_SET.get_or_init(|| longest_from(std::env::var("AURORA_LOD_AFTER_LOAD").ok().as_deref()))
}

/// How often the log tells of the meshes let go one after the other while
/// the scene loads.
const TOLD_EVERY: Duration = Duration::from_secs(10);

/// Whether the scene loads, from one frame to the next.
pub(super) struct LodHold {
    /// Since when nothing loads.
    quiet_since: Option<Instant>,
    idle_since: Option<Instant>,
    longest: Duration,
    /// Meshes let go while the scene loads that the log has not told of
    /// yet, and since when.
    untold: usize,
    untold_since: Option<Instant>,
}

impl LodHold {
    pub(super) fn new() -> Self {
        Self::lasting(longest().unwrap_or(LONGEST))
    }

    fn lasting(longest: Duration) -> Self {
        LodHold {
            quiet_since: None,
            idle_since: None,
            longest,
            untold: 0,
            untold_since: None,
        }
    }

    /// One frame: the scene loads (`busy`) or not. Whether it is calm.
    pub(super) fn step(&mut self, now: Instant, busy: bool) -> bool {
        if busy {
            self.quiet_since = None;
        } else if self.quiet_since.is_none() {
            self.quiet_since = Some(now);
        }
        self.quiet_since.is_some_and(|t| now.saturating_duration_since(t) >= QUIET)
    }

    /// At most half the workers. Reserve the entire pool on a small CPU
    /// with a single background worker, and restart the clock between batches.
    fn local_room(&mut self, now: Instant, workers: usize, pipelines_ready: impl FnOnce() -> bool) -> usize {
        if workers < 2 {
            self.idle_since = None;
            return 0;
        }
        if now.saturating_duration_since(*self.idle_since.get_or_insert(now)) < LOCAL_QUIET {
            return 0;
        }
        self.idle_since = None;
        // Check the last completed frame only when a batch is due. A pipeline
        // build gets the CPU until the next opportunity or the usual release.
        if !pipelines_ready() {
            return 0;
        }
        (workers / 2).min(LOCAL_BATCH)
    }

    /// While the scene loads: the levels held since this time or before
    /// waited long enough.
    pub(super) fn limit(&self, now: Instant) -> Option<Instant> {
        now.checked_sub(self.longest)
    }

    /// `meshes` were let go at this frame although the scene loads. They
    /// go a few at a frame: how many to tell of in the log, once every
    /// `TOLD_EVERY`, and at once when the series `ends`. Never with a hold
    /// under a second, which lets go at every frame.
    pub(super) fn tell(&mut self, now: Instant, meshes: usize, ends: bool) -> Option<usize> {
        if self.longest < Duration::from_secs(1) {
            return None;
        }
        self.untold += meshes;
        if self.untold > 0 && self.untold_since.is_none() {
            self.untold_since = Some(now);
        }
        let since = self.untold_since?;
        if !ends && now.saturating_duration_since(since) < TOLD_EVERY {
            return None;
        }
        self.untold_since = None;
        Some(std::mem::take(&mut self.untold))
    }
}

/// Find the nearest complete uploaded level without starting another
/// download. The waiting list and the binding path must agree on it.
pub(super) fn available_level(
    geoms: &super::FastMap<GeomKey, super::GeomEntry>,
    wanted: GeomKey,
    drawn: Option<GeomKey>,
) -> Option<GeomKey> {
    let GeomKey::Mesh { id, lod, .. } = wanted else { return None };
    let key = |lod| GeomKey::Mesh { id, lod, alt: 0 };
    let ready = |key: &GeomKey| matches!(geoms.get(key).map(|e| &e.state), Some(super::GeomState::Ready(_)));
    if id != crate::demo::CROWD_DENSE_MESH
        && let Some(
            shown @ GeomKey::Mesh {
                id: previous,
                lod: current,
                ..
            },
        ) = drawn
        && previous == id
        && ready(&shown)
    {
        // On zooming in, a refused high level need not leave the coarsest
        // one on screen. Never overshoot the request or trade the current
        // variant for another at the same or a lower level.
        return (current + 1..=lod).rev().map(key).find(ready).or(Some(shown));
    }
    (0_u8..4)
        .rev()
        .filter(|&level| ready(&key(level)))
        .min_by_key(|&level| (lod.abs_diff(level), if id == crate::demo::CROWD_DENSE_MESH { 0 } else { level }))
        .map(key)
}

impl Scene {
    /// Once a frame, after the mesh streamer's visit: the generated levels
    /// are held back while the scene loads (the module comment). Except for
    /// the in-memory batch, those let go are asked for at its next visit.
    pub(super) fn hold_generated_levels(&mut self, now: Instant, pipelines_ready: impl FnOnce() -> bool) {
        let textures = self.textures.stats.fetching + self.textures.stats.decoding;
        let busy = self.meshes.loading() || textures > TEXTURES_QUIET;
        let calm = self.lod_hold.step(now, busy);
        let mut long_held = 0;
        if calm {
            let waited = self.meshes.held_since().map(|t| now.saturating_duration_since(t));
            let meshes = self.meshes.release_held();
            // (not those asked for a frame ago, at every move of the camera)
            if let Some(waited) = waited.filter(|w| meshes > 0 && *w >= Duration::from_secs(1)) {
                log::info!(
                    "generated levels of detail: those of {meshes} meshes let go after up to {:.1} s (the scene is calm)",
                    waited.as_secs_f32()
                );
            }
        } else if let Some(limit) = self.lod_hold.limit(now) {
            long_held = self.meshes.release_held_since(limit);
        }
        let workers = if !calm && !busy && long_held == 0 && self.meshes.held() > 0 {
            self.local_lod_workers()
        } else {
            0
        };
        let room = self.lod_hold.local_room(now, workers, pipelines_ready);
        if room > 0 {
            let levels = self.meshes.build_held_local(&self.jobs, &self.avatar_lib.rig, room);
            if levels > 0 && crate::frame_profile::collecting() {
                log::info!("generated levels of detail: {levels} started from memory while idle");
            }
        }
        if let Some(meshes) = self.lod_hold.tell(now, long_held, calm) {
            log::info!(
                "generated levels of detail: those of {meshes} meshes let go after {:.1} s each (held long enough, the scene still loads)",
                self.lod_hold.longest.as_secs_f32()
            );
        }
        self.meshes.set_hold(!calm, now);
    }

    /// No work still to upload or apply. `stats.listed` includes missing
    /// textures on a long retry timer. Only count reachable ones in view.
    fn local_lod_workers(&self) -> usize {
        let workers = self.jobs.idle_workers();
        let t = &self.textures.stats;
        if workers == 0
            || t.fetching != 0
            || t.decoding != 0
            || t.pending_upload != 0
            || self.textures.pending_in_view() != 0
            || !self.geom_waiting.is_empty()
            || !self.geom_delayed.is_empty()
            || !self.sets.arrivals.is_empty()
            || !self.sets.backlog.is_empty()
            || !self.job_rx.is_empty()
        {
            return 0;
        }
        workers
    }

    /// The geometry an object draws while `wanted`, a generated level of a
    /// mesh, is not made yet: the level as uploaded (the module comment).
    /// `drawn`: what the object draws now. None when it waits for `wanted`
    /// as it is.
    pub(super) fn stand_in(&self, wanted: GeomKey, drawn: Option<GeomKey>) -> Option<GeomKey> {
        let GeomKey::Mesh { id, lod, alt } = wanted else {
            return None;
        };
        // Generated crowd shirts have no backing asset to fetch again.
        // Use the nearest complete level after a failed arena upload.
        // A streamed mesh under pressure can also lose an arena allocation.
        // Keep the available copy until its requested level can be retried.
        if (id == crate::demo::CROWD_DENSE_MESH && self.geom_failed(&wanted))
            || matches!(self.geoms.get(&wanted).map(|e| &e.state), Some(super::GeomState::Refused))
        {
            return available_level(&self.geoms, wanted, drawn);
        }
        if !self.meshes.after_load {
            return None;
        }
        let uploaded = GeomKey::Mesh {
            id,
            lod,
            alt: self.meshes.variant_wanted(&id, lod, 0),
        };
        if uploaded == wanted {
            return None;
        }
        let shown = match drawn {
            // (already built for another object, or `wanted` takes a while)
            None => self.geom_drawn(&uploaded) || self.meshes.slow_variant(&id, lod, alt),
            Some(drawn) => drawn == uploaded || self.meshes.held_back(&id, lod, alt),
        };
        shown.then_some(uploaded)
    }

    /// For the demo's report of an arrival (`demo_lod_repair.rs`): among
    /// the objects that want a geometry of one of `meshes`, how many there
    /// are, how many draw something, how many draw the level as uploaded
    /// while the generated one they want is not made, and how many draw
    /// the geometry they want.
    pub fn mesh_objects_shown(&self, meshes: &[uuid::Uuid]) -> [usize; 4] {
        let mut counts = [0; 4];
        for g in &self.gpu {
            if !matches!(g.wanted_geom, Some(GeomKey::Mesh { id, .. }) if meshes.contains(&id)) {
                continue;
            }
            counts[0] += 1;
            counts[1] += usize::from(g.geom.is_some());
            counts[2] += usize::from(g.stands_in());
            counts[3] += usize::from(g.geom == g.wanted_geom);
        }
        counts
    }

    /// The generated variant `key` of a mesh level was tried and the level
    /// kept as uploaded (`JobResult::GeometrySame`): there is nothing to
    /// draw from it, and what waited for it asks again, for the geometry
    /// the level has (`MeshStreamer::variant_wanted`).
    pub(super) fn geometry_same(&mut self, key: GeomKey, build: u64) {
        if let GeomKey::Mesh { id, lod, alt } = key
            && !self.meshes.on_geometry_done(&id, lod, alt, build)
        {
            return;
        }
        if matches!(self.geoms.get(&key).map(|e| &e.state), Some(super::GeomState::Pending)) {
            self.geoms.remove(&key);
            self.geom_pending = self.geom_pending.saturating_sub(1);
            // (its last object may have gone during the build)
            self.release_mesh_if_unused(key);
        }
        self.sets.geometry_changed(sync_plan::wait_token(&key));
    }

    /// The lighter version `key` of a mesh's high level, tried from the
    /// disk cache alone while the scene loads, is not kept there
    /// (`JobResult::GeometryNotKept`): while an object still waits for it,
    /// it is asked for again, and held back like the other generated
    /// levels. Its objects go on drawing the level as uploaded.
    pub(super) fn geometry_not_kept(&mut self, key: GeomKey, build: u64) {
        let GeomKey::Mesh { id, lod, alt } = key else {
            return;
        };
        if !self.meshes.on_not_kept(&id, lod, alt, build) {
            return;
        }
        if matches!(self.geoms.get(&key).map(|e| &e.state), Some(super::GeomState::Pending)) {
            self.meshes.want_variant(id, lod, alt);
            // The final user may have gone during the disk probe. The
            // full build is now queued and can be withdrawn again.
            self.idle_geometry.check_unwanted(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{GeomState, GpuGeom, ObjGpu};
    use super::*;
    use std::sync::Arc;
    use uuid::Uuid;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    fn scene() -> Scene {
        let mut scene = Scene::new(Default::default(), Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        scene.meshes.after_load = true;
        scene.meshes.repair = true;
        scene
    }

    fn built() -> GeomState {
        GeomState::Ready(Arc::new(GpuGeom {
            faces: Vec::new(),
            min: glam::Vec3::ZERO,
            max: glam::Vec3::ZERO,
            joint_bounds: Vec::new(),
            pick_faces: Vec::new(),
        }))
    }

    #[test]
    fn a_refused_upgrade_uses_the_finest_complete_intermediate_level() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        let key = |lod| GeomKey::Mesh { id, lod, alt: 0 };
        scene.geom_insert(key(0), built());
        scene.geom_insert(key(1), built());
        scene.geom_insert(key(2), GeomState::Pending);
        scene.geom_insert(GeomKey::Mesh { id, lod: 2, alt: 1 }, built());
        scene.geom_insert(key(3), GeomState::Refused);
        assert_eq!(scene.stand_in(key(3), Some(key(0))), Some(key(1)));
        scene.geom_insert(key(2), built());
        assert_eq!(scene.stand_in(key(3), Some(key(0))), Some(key(2)));
        assert_eq!(scene.stand_in(key(3), Some(key(2))), Some(key(2)));
    }

    #[test]
    fn a_refusal_fallback_remains_bound_only_for_the_same_pending_retry() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        let key = |lod| GeomKey::Mesh { id, lod, alt: 0 };
        let idx = scene.gpu.len();
        scene.gpu.push(ObjGpu {
            geom: Some(key(1)),
            ..Default::default()
        });
        scene.geom_insert(key(1), built());
        scene.geom_insert(key(3), GeomState::Refused);
        scene.update_mesh_demand(idx, Some(key(3)), scene.stand_in(key(3), Some(key(1))));
        assert!(scene.gpu[idx].stands_in());
        scene.geom_insert(key(3), GeomState::Pending);
        scene.update_mesh_demand(idx, Some(key(3)), scene.stand_in(key(3), Some(key(1))));
        assert!(scene.gpu[idx].geometry_built());
        scene.geom_insert(key(2), GeomState::Pending);
        scene.update_mesh_demand(idx, Some(key(2)), None);
        assert!(!scene.gpu[idx].geometry_built());
        scene.update_mesh_demand(idx, Some(key(3)), Some(key(1)));
        scene.geom_insert(key(3), built());
        scene.update_mesh_demand(idx, Some(key(3)), None);
        assert_eq!(scene.gpu[idx].stand_in, None);
    }

    #[test]
    fn a_refused_level_keeps_the_current_variant_and_never_overshoots() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        let key = |lod, alt| GeomKey::Mesh { id, lod, alt };
        scene.geom_insert(key(0, 0), built());
        scene.geom_insert(key(1, 0), built());
        scene.geom_insert(key(1, 1), built());
        scene.geom_insert(key(2, 0), GeomState::Refused);
        scene.geom_insert(key(3, 0), built());
        assert_eq!(scene.stand_in(key(2, 0), Some(key(1, 1))), Some(key(1, 1)));
        assert_eq!(scene.stand_in(key(2, 0), Some(key(3, 0))), Some(key(3, 0)));
        scene.geom_insert(key(1, 1), GeomState::Refused);
        assert_eq!(scene.stand_in(key(1, 1), Some(key(0, 0))), Some(key(1, 0)));
        assert_eq!(scene.stand_in(key(1, 1), Some(key(1, 0))), Some(key(1, 0)));
    }

    /// What an object draws while the generated level it wants is not made.
    #[test]
    fn an_object_shows_the_level_as_uploaded_until_its_generated_one_is_made() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        scene.meshes.test_uploaded_level(id, 1);
        let (uploaded, generated) = (GeomKey::Mesh { id, lod: 1, alt: 0 }, GeomKey::Mesh { id, lod: 1, alt: 1 });
        let other = GeomKey::Mesh { id, lod: 2, alt: 0 };
        // nothing to draw: the level as uploaded
        assert_eq!(scene.stand_in(generated, None), Some(uploaded));
        // the level as uploaded itself, or what is not a mesh: nothing else
        assert_eq!(scene.stand_in(uploaded, None), None);
        assert_eq!(scene.stand_in(GeomKey::Sculpt { hash: 1, lod: 2 }, None), None);
        // drawing another level while the scene is calm: it keeps it
        assert_eq!(scene.stand_in(generated, Some(other)), None);
        // already drawing the level as uploaded: that is what it shows
        assert_eq!(scene.stand_in(generated, Some(uploaded)), Some(uploaded));
        // the scene loads and the generated one is held back: every level
        // as with the setting off
        scene.meshes.set_hold(true, Instant::now());
        scene.meshes.want_variant(id, 1, 1);
        assert_eq!(scene.stand_in(generated, Some(other)), Some(uploaded));
        // the order before: never
        scene.meshes.after_load = false;
        assert_eq!(scene.stand_in(generated, None), None);
        assert_eq!(scene.stand_in(generated, Some(uploaded)), None);
    }

    /// An object drawn from the level as uploaded is shown: the loading bar
    /// of an avatar and the rez effect do not wait for the generated one.
    #[test]
    fn an_object_shown_as_uploaded_counts_as_built() {
        let id = Uuid::from_u128(9);
        let (uploaded, generated) = (GeomKey::Mesh { id, lod: 1, alt: 0 }, GeomKey::Mesh { id, lod: 1, alt: 1 });
        let mut g = ObjGpu {
            wanted_geom: Some(generated),
            ..Default::default()
        };
        assert!(!g.geometry_built());
        g.stand_in = Some(uploaded);
        assert!(!g.geometry_built());
        g.geom = Some(uploaded);
        assert!(g.geometry_built());
        g.stand_in = None;
        assert!(!g.geometry_built());
        g.geom = Some(generated);
        assert!(g.geometry_built());
    }

    #[test]
    fn late_mesh_results_after_gpu_loss_leave_the_replacement_pending() {
        let mut scene = scene();
        let id = Uuid::from_u128(11);
        let key = GeomKey::Mesh { id, lod: 3, alt: 1 };
        let old = scene.meshes.test_build(id, 3, 1);
        scene.meshes.gpu_reset();
        let replacement = scene.meshes.test_build(id, 3, 1);
        scene.geom_insert(key, GeomState::Pending);
        scene.geometry_failed(key, old);
        scene.geometry_same(key, old);
        scene.geometry_not_kept(key, old);
        assert!(!scene.meshes.on_level_prepared(&id, 3, 1, old));
        assert!(scene.meshes.loading());
        assert!(matches!(scene.geoms[&key].state, GeomState::Pending));
        assert_eq!(scene.geom_pending, 1);
        scene.geometry_failed(key, replacement);
        assert!(!scene.meshes.loading());
        assert!(scene.geom_failed(&key));
        assert_eq!(scene.geom_pending, 0);
    }

    /// A generated variant that came out as the level uploaded leaves
    /// nothing pending; a geometry drawn is left alone.
    #[test]
    fn a_level_kept_as_uploaded_leaves_no_second_geometry() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        let (uploaded, generated) = (GeomKey::Mesh { id, lod: 1, alt: 0 }, GeomKey::Mesh { id, lod: 1, alt: 1 });
        scene.geom_insert(uploaded, built());
        scene.geom_insert(generated, GeomState::Pending);
        assert_eq!(scene.geom_pending, 1);
        let build = scene.meshes.test_build(id, 1, 1);
        scene.geometry_same(generated, build);
        assert!(!scene.geoms.contains_key(&generated) && scene.geom_pending == 0);
        let build = scene.meshes.test_build(id, 1, 0);
        scene.geometry_same(uploaded, build);
        assert!(scene.geom_drawn(&uploaded) && scene.geom_pending == 0);
    }

    /// The last object left while a generated variant was being built: the
    /// variant came out as the level uploaded, and nothing of the mesh is
    /// left in the scene.
    #[test]
    fn a_level_kept_as_uploaded_after_the_last_object_left_lets_its_mesh_go() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        let generated = GeomKey::Mesh { id, lod: 1, alt: 1 };
        scene.meshes.want_variant(id, 1, 1);
        scene.geom_insert(generated, GeomState::Pending);
        let build = scene.meshes.test_build(id, 1, 1);
        assert!(scene.meshes.test_in_scene(&id));
        scene.geometry_same(generated, build);
        assert!(!scene.geoms.contains_key(&generated) && !scene.meshes.test_in_scene(&id));
    }

    /// A lighter high level the disk cache did not keep is asked for again
    /// while an object waits for it, and held back then; one nothing waits
    /// for any more is left alone.
    #[test]
    fn a_lighter_high_level_not_kept_on_disk_is_held_back() {
        let mut scene = scene();
        let (waited, gone) = (Uuid::from_u128(9), Uuid::from_u128(10));
        scene.meshes.set_hold(true, Instant::now());
        for id in [waited, gone] {
            scene.meshes.test_uploaded_level(id, 3);
        }
        let lighter = |id| GeomKey::Mesh { id, lod: 3, alt: 1 };
        scene.geom_insert(lighter(waited), GeomState::Pending);
        scene.mesh_demand_changed(None, Some(lighter(waited)));
        scene.geom_insert(lighter(gone), GeomState::Pending);
        let first = scene.meshes.test_build(waited, 3, 1);
        let second = scene.meshes.test_build(gone, 3, 1);
        scene.geometry_not_kept(lighter(waited), first);
        scene.geometry_not_kept(lighter(gone), second);
        scene.cancel_superseded_meshes();
        assert!(!scene.geoms.contains_key(&lighter(gone)));
        assert!(scene.meshes.held_back(&waited, 3, 1) && !scene.meshes.held_back(&gone, 3, 1));
        assert_eq!((scene.meshes.held(), scene.geom_pending), (1, 1));
        // its objects go on drawing the level as uploaded
        let uploaded = GeomKey::Mesh {
            id: waited,
            lod: 3,
            alt: 0,
        };
        assert_eq!(scene.stand_in(lighter(waited), Some(uploaded)), Some(uploaded));
        assert_eq!(scene.meshes.release_held(), 1);
        assert!(scene.meshes.level_pending(&lighter(waited)));
        assert!(!scene.meshes.level_pending(&lighter(gone)));
    }

    /// What the demo reports of an arrival.
    #[test]
    fn the_objects_of_a_mesh_are_counted_as_they_are_shown() {
        let mut scene = scene();
        let (id, other) = (Uuid::from_u128(9), Uuid::from_u128(10));
        let (uploaded, generated) = (GeomKey::Mesh { id, lod: 1, alt: 0 }, GeomKey::Mesh { id, lod: 1, alt: 1 });
        let object = |geom, stand_in| ObjGpu {
            wanted_geom: Some(generated),
            geom,
            stand_in,
            ..Default::default()
        };
        scene.gpu = vec![
            object(None, None),
            object(None, Some(uploaded)),
            object(Some(uploaded), Some(uploaded)),
            object(Some(generated), None),
            // (another mesh, and what is not a mesh)
            ObjGpu {
                wanted_geom: Some(GeomKey::Mesh { id: other, lod: 1, alt: 0 }),
                ..Default::default()
            },
            ObjGpu::default(),
        ];
        assert_eq!(scene.mesh_objects_shown(&[id]), [4, 2, 1, 1]);
        assert_eq!(scene.mesh_objects_shown(&[other]), [1, 0, 0, 0]);
        assert_eq!(scene.mesh_objects_shown(&[]), [0; 4]);
    }

    #[test]
    fn the_scene_is_calm_once_nothing_loaded_for_a_moment() {
        let t = Instant::now();
        let mut hold = LodHold::lasting(LONGEST);
        // (at the start nothing was seen quiet yet)
        assert!(!hold.step(t, false));
        assert!(!hold.step(t + QUIET - secs(0.1), false));
        assert!(hold.step(t + QUIET, false));
        assert!(hold.step(t + QUIET + secs(60.0), false));
    }

    #[test]
    fn local_work_needs_an_uninterrupted_idle_interval_for_every_batch() {
        let t = Instant::now();
        let mut hold = LodHold::lasting(LONGEST);
        assert_eq!(hold.local_room(t, 24, || true), 0);
        assert_eq!(hold.local_room(t + secs(0.2), 0, || true), 0);
        let t = t + secs(0.3);
        assert_eq!(hold.local_room(t, 24, || true), 0);
        assert_eq!(hold.local_room(t + LOCAL_QUIET - Duration::from_millis(1), 24, || true), 0);
        assert_eq!(hold.local_room(t + LOCAL_QUIET, 24, || true), 4);
        assert_eq!(hold.local_room(t + secs(0.5), 5, || true), 0);
        assert_eq!(hold.local_room(t + secs(1.0), 5, || true), 2);
        assert_eq!(hold.local_room(t + secs(1.5), 1, || true), 0);
        assert_eq!(hold.local_room(t + secs(2.0), 1, || true), 0);
    }

    #[test]
    fn pipeline_builds_defer_only_the_optional_batch() {
        let t = Instant::now();
        let mut hold = LodHold::lasting(LONGEST);
        assert!(!hold.step(t, false));
        assert_eq!(hold.local_room(t, 24, || panic!("too early")), 0);
        assert_eq!(hold.local_room(t + LOCAL_QUIET, 24, || false), 0);
        let next = t + LOCAL_QUIET + Duration::from_millis(10);
        assert_eq!(hold.local_room(next, 24, || panic!("too early")), 0);
        assert_eq!(hold.local_room(next + LOCAL_QUIET, 24, || true), 4);
        assert!(hold.step(t + QUIET, false));
    }

    #[test]
    fn optional_levels_yield_to_texture_work_and_unapplied_results() {
        let mut scene = scene();
        scene.textures.stats.fetching = 1;
        assert_eq!(scene.local_lod_workers(), 0);
        scene.textures.stats.fetching = 0;
        scene.textures.stats.decoding = 1;
        assert_eq!(scene.local_lod_workers(), 0);
        scene.textures.stats.decoding = 0;
        scene.textures.stats.pending_upload = 1;
        assert_eq!(scene.local_lod_workers(), 0);
        scene.textures.stats.pending_upload = 0;
        // A newly arrived object can still be waiting for its first sync
        // even when all assets are cached and the update backlog is empty.
        assert!(scene.sets.arrivals.push(1));
        assert!(scene.sets.backlog.is_empty());
        assert_eq!(scene.local_lod_workers(), 0);
        assert_eq!(scene.sets.arrivals.pop(), Some(1));
        assert_eq!(scene.local_lod_workers(), scene.jobs.workers());
        scene.jobs.spawn(|| crate::scene::jobs::JobResult::Done);
        assert_eq!(scene.local_lod_workers(), 0);
    }

    #[test]
    fn loading_that_starts_again_holds_again() {
        let t = Instant::now();
        let mut hold = LodHold::lasting(LONGEST);
        hold.step(t, false);
        assert!(hold.step(t + secs(5.0), false));
        // a teleport: at once
        assert!(!hold.step(t + secs(5.1), true));
        // a gap shorter than the quiet time between two bursts is not calm
        assert!(!hold.step(t + secs(6.0), false));
        assert!(!hold.step(t + secs(7.0), true));
        assert!(!hold.step(t + secs(8.0), false));
        assert!(!hold.step(t + secs(9.9), false));
        assert!(hold.step(t + secs(10.0), false));
    }

    /// In a scene that never stops loading, each mesh waits its own time:
    /// the levels of an arrival go as the meshes came, not all together.
    #[test]
    fn levels_never_wait_for_ever_in_a_scene_that_never_stops_loading() {
        let t = Instant::now() + secs(100.0);
        let hold = LodHold::lasting(secs(30.0));
        let mut scene = scene();
        let (first, second) = (Uuid::from_u128(9), Uuid::from_u128(10));
        for id in [first, second] {
            scene.meshes.test_uploaded_level(id, 1);
        }
        scene.meshes.set_hold(true, t);
        scene.meshes.want_variant(first, 1, 1);
        scene.meshes.set_hold(true, t + secs(20.0));
        scene.meshes.want_variant(second, 1, 1);
        assert_eq!((scene.meshes.held(), scene.meshes.held_since()), (2, Some(t)));
        let go = |scene: &mut Scene, at: f32| scene.meshes.release_held_since(hold.limit(t + secs(at)).expect("a limit"));
        assert_eq!(go(&mut scene, 29.9), 0);
        // the first one, and only it
        assert_eq!(go(&mut scene, 30.0), 1);
        assert_eq!(go(&mut scene, 49.9), 0);
        assert!(!scene.meshes.held_back(&first, 1, 1) && scene.meshes.held_back(&second, 1, 1));
        assert_eq!((scene.meshes.held(), scene.meshes.held_since()), (1, Some(t + secs(20.0))));
        // the second one, 30 s after it came
        assert_eq!(go(&mut scene, 50.0), 1);
        assert_eq!((scene.meshes.held(), scene.meshes.held_since()), (0, None));
        assert_eq!(go(&mut scene, 500.0), 0);
    }

    /// A mesh no longer drawn, then drawn again, waits from then on; one
    /// held while the scene was calm goes with the calm.
    #[test]
    fn a_wait_that_ended_is_not_counted() {
        let t = Instant::now() + secs(100.0);
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        scene.meshes.test_uploaded_level(id, 1);
        scene.meshes.set_hold(true, t);
        scene.meshes.want_variant(id, 1, 1);
        scene.meshes.unwant(&id);
        assert_eq!(scene.meshes.held_since(), None);
        scene.meshes.set_hold(true, t + secs(10.0));
        scene.meshes.want_variant(id, 1, 1);
        assert_eq!(scene.meshes.held_since(), Some(t + secs(10.0)));
        assert_eq!(scene.meshes.release_held_since(t + secs(9.0)), 0);
        assert!(scene.meshes.held_back(&id, 1, 1));
        // calm: all of them, counted once
        assert_eq!(scene.meshes.release_held(), 1);
        assert_eq!((scene.meshes.held(), scene.meshes.release_held()), (0, 0));
        assert!(!scene.meshes.held_back(&id, 1, 1));
    }

    #[test]
    fn a_hold_of_zero_seconds_lets_every_level_go() {
        let t = Instant::now() + secs(100.0);
        let mut hold = LodHold::lasting(Duration::ZERO);
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        scene.meshes.test_uploaded_level(id, 1);
        scene.meshes.set_hold(true, t);
        scene.meshes.want_variant(id, 1, 1);
        assert!(!hold.step(t, true));
        assert_eq!(scene.meshes.release_held_since(hold.limit(t).expect("a limit")), 1);
        // (at every frame: not a line of the log each time)
        assert_eq!(hold.tell(t, 1, false), None);
        assert_eq!(hold.tell(t + secs(60.0), 1, true), None);
    }

    /// The meshes let go one after the other are told of together.
    #[test]
    fn the_log_tells_of_the_meshes_let_go_every_ten_seconds() {
        let t = Instant::now();
        let mut hold = LodHold::lasting(LONGEST);
        assert_eq!(hold.tell(t, 0, false), None);
        assert_eq!(hold.tell(t + secs(1.0), 3, false), None);
        assert_eq!(hold.tell(t + secs(5.0), 0, false), None);
        assert_eq!(hold.tell(t + secs(10.9), 4, false), None);
        assert_eq!(hold.tell(t + secs(11.0), 1, false), Some(8));
        // (nothing let go since: nothing to tell)
        assert_eq!(hold.tell(t + secs(30.0), 0, false), None);
        // the scene calms down: what is left is told at once
        assert_eq!(hold.tell(t + secs(31.0), 2, false), None);
        assert_eq!(hold.tell(t + secs(32.0), 0, true), Some(2));
        assert_eq!(hold.tell(t + secs(33.0), 0, true), None);
    }

    #[test]
    fn the_variable_gives_the_order_before_or_the_longest_hold() {
        assert_eq!(longest_from(None), Some(LONGEST));
        assert_eq!(longest_from(Some("off")), None);
        assert_eq!(longest_from(Some(" OFF ")), None);
        assert_eq!(longest_from(Some("0")), Some(Duration::ZERO));
        assert_eq!(longest_from(Some("12.5")), Some(secs(12.5)));
        // (not a number, or not a duration: the default)
        assert_eq!(longest_from(Some("on")), Some(LONGEST));
        assert_eq!(longest_from(Some("-3")), Some(LONGEST));
        assert_eq!(longest_from(Some("nan")), Some(LONGEST));
        assert_eq!(longest_from(Some("1e9")), Some(secs(3600.0)));
    }
}
