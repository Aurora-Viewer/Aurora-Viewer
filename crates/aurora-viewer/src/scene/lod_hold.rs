//! Showing original meshes and scheduling optional geometry.
//!
//! With mesh optimization and the default order, a viewer can draw a
//! mesh as uploaded as soon as its level arrives. Lighter high versions
//! use source blocks already held. `load` samples the whole machine in
//! the background. On pools of two or more workers, spare capacity and
//! steady frames allow small batches even during network activity.
//! Admission leaves room for streaming. A lone build can borrow the
//! second worker of a small pool for simplification. When short jobs use
//! the pool every frame but drain before the next, one high can follow them.
//!
//! With both options, one last dense lower level can also be
//! lightened early when its original and the high mesh are resident.
//! Lower-level repairs may need another download. Keep their usual
//! release after `QUIET` without initial mesh work and with at most
//! `TEXTURES_QUIET` textures downloading or decoding. In repair-only
//! mode, a fully idle pool can build small batches of local static
//! meshes before that. Generated requests do not count as initial
//! loading, so they cannot keep each other waiting.
//!
//! A busy region may never settle. After `LONGEST` each request can
//! leave the hold independently. On the paced path even overdue high
//! variants, and those of a calm scene, are limited to one at a time when
//! normal admission is blocked, the one that waited the longest first:
//! every `BACKSTOP` with spare capacity and steady frames, every `FLOOR`
//! without them or with a single worker, every `QUEUED` when no worker is
//! ever free.
//!
//! Cached repairs can supply the first geometry of a lower level.
//! Lighter high versions are probed on disk before joining the hold.
//! A miss schedules the full job if still wanted. An object can draw
//! the original or a finer resident high version in the meantime.
//! See `MeshStreamer::want_variant` and `Scene::stand_in`.

mod load;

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

/// Timing of the ordinary releases and permission for a single
/// backstop job when the machine has stayed busy for a long time.
#[derive(Clone, Copy)]
pub(super) struct Pace {
    pub calm: bool,
    pub overdue: bool,
    pub limit: Option<Instant>,
}

impl Pace {
    pub fn expired(self, since: Instant) -> bool {
        self.limit.is_some_and(|t| since <= t)
    }
}

/// Whether the scene loads, from one frame to the next.
pub(super) struct LodHold {
    /// Since when nothing loads.
    quiet_since: Option<Instant>,
    idle_since: Option<Instant>,
    load: load::Load,
    /// Dropped as soon as the renderer begins the next frame.
    frame: Option<std::sync::Arc<()>>,
    longest: Duration,
    /// Meshes let go while the scene loads that the log has not told of
    /// yet, and since when.
    untold: usize,
    untold_since: Option<Instant>,
}

impl LodHold {
    pub(super) fn end_frame(&mut self) {
        self.frame = None;
    }

    pub(super) fn new() -> Self {
        Self::lasting(longest().unwrap_or(LONGEST))
    }

    fn lasting(longest: Duration) -> Self {
        LodHold {
            quiet_since: None,
            idle_since: None,
            load: load::Load::default(),
            frame: None,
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

/// Find a complete resident level without starting another download.
/// The waiting list and the binding path must agree on it.
pub(super) fn available_level(
    geoms: &super::FastMap<GeomKey, super::GeomEntry>,
    wanted: GeomKey,
    drawn: Option<GeomKey>,
) -> Option<GeomKey> {
    let GeomKey::Mesh { id, lod, alt } = wanted else { return None };
    let key = |lod| GeomKey::Mesh { id, lod, alt: 0 };
    let ready = |key: &GeomKey| matches!(geoms.get(key).map(|e| &e.state), Some(super::GeomState::Ready(_)));
    if id != crate::demo::CROWD_DENSE_MESH
        && let Some(
            shown @ GeomKey::Mesh {
                id: previous,
                lod: current,
                alt: band,
            },
        ) = drawn
        && previous == id
        && ready(&shown)
    {
        // A distant version can finish first. On zooming in, a failed
        // allocation for a finer version must not hide an already resident
        // original. Use the closest finer version, as for a pending build.
        if lod == 3
            && current == lod
            && band > alt
            && alt > 0
            && let Some(finer) = (0..alt).rev().map(|alt| GeomKey::Mesh { id, lod, alt }).find(ready)
        {
            return Some(finer);
        }
        // Only switch between uploaded levels on the way up to the
        // requested level. Otherwise keep the current variant.
        return (current + 1..=lod).rev().map(key).find(ready).or(Some(shown));
    }
    (0_u8..4)
        .rev()
        .filter(|&level| ready(&key(level)))
        .min_by_key(|&level| (lod.abs_diff(level), if id == crate::demo::CROWD_DENSE_MESH { 0 } else { level }))
        .map(key)
}

impl Scene {
    /// Give the asset streamers first use of the job pool each frame.
    pub(super) fn hold_generated_levels(&mut self, now: Instant, spare_before: bool, pipelines_ready: impl FnOnce() -> bool) {
        let textures = self.textures.stats.fetching + self.textures.stats.decoding;
        let busy = self.meshes.loading() || textures > TEXTURES_QUIET;
        let calm = self.lod_hold.step(now, busy);
        if self.lod_lighten && self.meshes.after_load && !self.lod_hold.longest.is_zero() {
            self.pace_high_levels(now, calm, spare_before, pipelines_ready);
            // The CPU probe counts as work. Queue it after all the checks
            // for idle workers, including the last local reduction.
            self.lod_hold.load.request_sample(now, &self.jobs);
            return;
        }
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

    /// A busy network alone need not occupy workers. Sample the CPU
    /// while the first meshes arrive. When the renderer is still applying
    /// settings, one job can use spare capacity on a steady machine.
    fn pace_high_levels(&mut self, now: Instant, calm: bool, spare_before: bool, pipelines_ready: impl FnOnce() -> bool) {
        self.meshes.set_hold(true, now);
        let waiting = self.meshes.held() > 0;
        let sampling = waiting || self.meshes.loading();
        let (limit, overdue) = self.lod_hold.load.capacity(now, &self.jobs, sampling, calm, spare_before);
        if !waiting {
            return;
        }
        let room = if limit == 0 || !self.sets.arrivals.is_empty() || !self.sets.backlog.is_empty() {
            0
        } else if self.results_wait() {
            usize::from(spare_before)
        } else if limit > 1 && !pipelines_ready() {
            1
        } else {
            limit
        };
        let pace = Pace {
            calm,
            // A continuous stream of arrivals may never empty all queues,
            // and a busy computer may never have room to spare.
            overdue,
            limit: self.lod_hold.limit(now),
        };
        // (the repairs under way take their part of the room: the version
        // that starts all the same is a single overdue one)
        let single = room <= self.meshes.generated_builds();
        // A two-worker pool builds one optional level at a time. When
        // quiet, let several objects waiting for the same level benefit
        // from the first job. Once done, one lower level can use a
        // spare slot if it needs only its own triangles.
        let by_demand =
            !single && !calm && (self.jobs.workers() == 2 || self.meshes.held() == 1) && !self.meshes.loading() && !self.results_wait();
        let spare = by_demand && self.meshes.held() == 1 && self.local_lod_workers() >= 2;
        let users = |key| {
            if matches!(key, GeomKey::Mesh { lod: 0..=2, .. }) && !spare {
                return 0;
            }
            self.idle_geometry.resident_demand(key, &self.geoms)
        };
        // A two-worker pool can finish a short reduction well before the
        // next frame. Use any time left on that same worker. Leave
        // the other worker for arrivals, and never extend a backstop job.
        let window = if !single
            && room == 1
            && self.jobs.workers() == 2
            && self.meshes.held() >= 2
            && !self.meshes.loading()
            && self.textures.stats.fetching + self.textures.stats.decoding <= TEXTURES_QUIET
            && (spare_before || self.jobs.spare_workers() >= 2)
        {
            self.lod_hold.load.follow_up_budget().map(|(limit, budget)| {
                let frame = self.lod_hold.frame.insert(std::sync::Arc::new(()));
                super::meshes::FollowUp {
                    limit,
                    frame: std::sync::Arc::downgrade(frame),
                    until: Instant::now() + budget,
                }
            })
        } else {
            None
        };
        let levels = self.meshes.dispatch_levels(
            &self.jobs,
            &self.avatar_lib.rig,
            room,
            Some(pace),
            by_demand.then_some(&users),
            window,
        );
        if levels > 0 {
            if single {
                self.lod_hold.load.started_overdue(now);
            }
            if crate::frame_profile::collecting() {
                log::info!(
                    "generated levels of detail: started={levels} room={room} cpu={:.1}% calm={calm} queued={}",
                    self.lod_hold.load.last_percent().unwrap_or(-1.),
                    self.meshes.held()
                );
            }
        }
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
            || self.results_wait()
        {
            return 0;
        }
        workers
    }

    /// What an object can draw while its generated geometry is pending.
    /// Prefer a resident finer high version over the full original.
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
        // A finer high variant of the same asset is a valid stand-in.
        // Never ask for another version just to bridge the wait.
        if lod == 3
            && let Some(finer) = (1..alt)
                .rev()
                .map(|alt| GeomKey::Mesh { id, lod, alt })
                .find(|k| self.geom_drawn(k))
        {
            return Some(finer);
        }
        let shown = match drawn {
            None => self.geom_drawn(&uploaded) || self.meshes.slow_variant(&id, lod, alt),
            Some(drawn) => {
                // A cache probe can change the request to a lighter
                // version on the very frame the uploaded one arrives.
                // Don't keep showing a previous outfit or a coarser LOD.
                let current = matches!(drawn, GeomKey::Mesh { id: other, lod: level, alt: band }
                    if other == id && (level > lod || (level == lod && (lod != 3 || band <= alt))));
                drawn == uploaded || self.meshes.held_back(&id, lod, alt) || (!current && self.geom_drawn(&uploaded))
            }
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

    /// A reservation that expired or yielded to other work. No probe failed
    /// and the original geometry is still available.
    pub(super) fn geometry_deferred(&mut self, key: GeomKey, build: u64) {
        let GeomKey::Mesh { id, lod, alt } = key else { return };
        if self.meshes.on_geometry_deferred(&id, lod, alt, build) {
            self.retry_level(key, id, lod, alt);
        }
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
        if self.meshes.on_not_kept(&id, lod, alt, build) {
            self.retry_level(key, id, lod, alt);
        }
    }

    fn retry_level(&mut self, key: GeomKey, id: uuid::Uuid, lod: u8, alt: u8) {
        if matches!(self.geoms.get(&key).map(|e| &e.state), Some(super::GeomState::Pending)) {
            self.meshes.want_variant(id, lod, alt);
            // The last user may have gone while the job ran. The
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
    fn only_a_resident_original_allows_distant_versions_to_pass_near_ones() {
        let mut scene = scene();
        let id = Uuid::from_u128(84);
        let key = |alt| GeomKey::Mesh { id, lod: 3, alt };
        let idx = scene.gpu.len();
        scene.gpu.push(ObjGpu::default());
        scene.gpu.push(ObjGpu::default());
        scene.update_mesh_demand(idx, Some(key(3)), None);
        scene.update_mesh_demand(idx + 1, Some(key(3)), None);
        let users = |scene: &Scene| scene.idle_geometry.resident_demand(key(3), &scene.geoms);
        assert_eq!(users(&scene), 0);
        scene.geom_insert(key(0), GeomState::Pending);
        assert_eq!(users(&scene), 0);
        scene.geom_insert(key(0), built());
        assert_eq!(users(&scene), 2);
        scene.update_mesh_demand(idx + 1, Some(key(1)), Some(key(0)));
        assert_eq!(users(&scene), 1);
        assert_eq!(scene.idle_geometry.resident_demand(key(1), &scene.geoms), 1);
    }

    #[test]
    fn a_lower_reduction_waits_for_both_originals_and_the_high_builds() {
        let mut scene = scene();
        let id = Uuid::from_u128(85);
        let key = |lod, alt| GeomKey::Mesh { id, lod, alt };
        let idx = scene.gpu.len();
        scene.gpu.push(ObjGpu::default());
        let target = key(2, 1);
        let users = |scene: &Scene| scene.idle_geometry.resident_demand(target, &scene.geoms);
        scene.update_mesh_demand(idx, Some(target), None);
        scene.geom_insert(target, GeomState::Pending);
        scene.geom_insert(key(3, 3), built());
        scene.geom_insert(key(2, 0), built());
        assert_eq!(users(&scene), 0, "a cache hit may leave the high original absent");
        scene.geom_insert(key(3, 0), built());
        scene.geom_insert(key(3, 1), GeomState::Pending);
        assert_eq!(users(&scene), 0);
        scene.geom_insert(key(3, 1), GeomState::Refused);
        assert_eq!(users(&scene), 1, "the refused level no longer occupies a worker");
        scene.geom_insert(key(3, 1), built());
        assert_eq!(users(&scene), 1);
        scene.geom_insert(key(2, 0), GeomState::Refused);
        assert_eq!(users(&scene), 0);
        scene.geom_insert(key(2, 0), built());
        scene.geom_insert(target, GeomState::Refused);
        assert_eq!(users(&scene), 0);
    }

    #[test]
    fn the_last_local_reduction_gives_way_to_an_arrival_then_starts_before_quiet() {
        let mut scene = scene();
        (scene.jobs, scene.job_rx) = super::super::jobs::Jobs::with_parallelism(4);
        let start = Instant::now();
        scene.lod_hold = LodHold::lasting(LONGEST);
        scene.lod_hold.load = load::Load::with_spare_cpu(start);
        scene.lod_lighten = true;
        let id = Uuid::from_u128(86);
        let (asset, _) = crate::demo::lod_repair::asset(false).expect("dense mesh");
        let header = aurora_assets::parse_mesh_header(&asset).expect("header");
        scene.meshes.set_hold(true, start);
        scene.meshes.insert_local(id, Arc::new(asset), header, None);
        scene.meshes.repair_local(&id);
        for lod in [2, 3] {
            scene.meshes.test_uploaded_level(id, lod);
            scene.geom_insert(GeomKey::Mesh { id, lod, alt: 0 }, built());
        }
        let target = GeomKey::Mesh { id, lod: 2, alt: 1 };
        let idx = scene.gpu.len();
        scene.gpu.push(ObjGpu::default());
        scene.update_mesh_demand(idx, Some(target), None);
        scene.geom_insert(target, GeomState::Pending);
        scene.meshes.want_variant(id, 2, 1);
        assert!(scene.sets.arrivals.push(1));
        scene.hold_generated_levels(start + secs(0.250), true, || true);
        assert_eq!((scene.meshes.held(), scene.meshes.generated_builds()), (1, 0));
        assert_eq!(scene.sets.arrivals.pop(), Some(1));
        scene.hold_generated_levels(start + secs(0.267), true, || true);
        assert_eq!((scene.meshes.held(), scene.meshes.generated_builds()), (0, 1));
    }

    #[test]
    fn a_refused_closer_band_can_use_a_resident_finer_mesh_on_zoom() {
        let mut scene = scene();
        let id = Uuid::from_u128(83);
        let key = |alt| GeomKey::Mesh { id, lod: 3, alt };
        scene.geom_insert(key(3), built());
        scene.geom_insert(key(2), GeomState::Refused);
        // Keep showing the only copy when there is no better choice.
        assert_eq!(scene.stand_in(key(2), Some(key(3))), Some(key(3)));
        scene.geom_insert(key(0), built());
        assert_eq!(scene.stand_in(key(2), Some(key(3))), Some(key(0)));
        assert_eq!(scene.stand_in(key(2), Some(key(0))), Some(key(0)));
        scene.geom_insert(key(1), built());
        assert_eq!(scene.stand_in(key(2), Some(key(3))), Some(key(1)));
        assert_eq!(scene.stand_in(key(2), Some(key(1))), Some(key(1)));
        scene.geom_insert(key(1), GeomState::Refused);
        assert_eq!(scene.stand_in(key(1), Some(key(3))), Some(key(0)));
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

    /// A calm scene whose computer has no room for a batch, over the frames
    /// of 17 ms of a clock of its own: the lighter versions start one after
    /// the other, the oldest request first, and never all at once. A single
    /// worker takes one every two seconds, and a repair under way that takes
    /// the only place does not change the pace.
    #[test]
    fn the_lighter_versions_of_a_calm_scene_start_one_by_one() {
        let (asset, _) = crate::demo::lod_repair::asset(true).unwrap();
        let header = aurora_assets::parse_mesh_header(&asset).unwrap();
        let asset = Arc::new(asset);
        for (threads, repair, every) in [(3, false, 2.), (4, false, 0.5), (4, true, 0.5)] {
            let mut scene = scene();
            (scene.jobs, scene.job_rx) = super::super::jobs::Jobs::with_parallelism(threads);
            assert_eq!(scene.jobs.workers(), threads - 2);
            scene.lod_hold.load = load::Load::without_readings();
            if repair {
                scene.lod_hold.load = load::Load::with_one_place();
                scene.meshes.test_generated_build();
            }
            scene.lod_lighten = true;
            // (errors large enough for this mesh to lose triangles)
            scene.meshes.budgets = [0.02, 0.01, 0.002, 0.0005, 0.001, 0.002];
            let first = Instant::now();
            scene.meshes.set_hold(true, first);
            let ids = [21, 22, 23].map(Uuid::from_u128);
            for id in ids {
                scene.meshes.insert_local(id, asset.clone(), header.clone(), None);
                scene.meshes.repair_local(&id);
                scene.meshes.test_uploaded_level(id, 3);
                scene.meshes.want_variant(id, 3, 1);
            }
            assert_eq!(scene.meshes.held(), 3);
            let (mut now, mut starts) = (first, Vec::new());
            while starts.len() < ids.len() {
                assert!(now < first + secs(20.), "{starts:?}");
                let held = scene.meshes.held();
                scene.hold_generated_levels(now, false, || true);
                if scene.meshes.held() < held {
                    assert_eq!(scene.meshes.held(), held - 1, "one at a time");
                    let (key, build) = loop {
                        match scene.job_rx.recv_timeout(secs(10.)).expect("its geometry") {
                            super::super::jobs::JobResult::Geometry { key, geom, .. } => break (key, geom.mesh_build),
                            super::super::jobs::JobResult::Done => continue,
                            _ => panic!("not a lighter version"),
                        }
                    };
                    let GeomKey::Mesh { id, .. } = key else {
                        panic!("not a mesh");
                    };
                    assert!(scene.meshes.on_geometry_done(&id, 3, 1, build));
                    // (the job counts until it returns, just after its result)
                    while scene.jobs.idle_workers() == 0 {
                        std::thread::yield_now();
                    }
                    starts.push((id, now.duration_since(first).as_secs_f32()));
                }
                now += Duration::from_millis(17);
            }
            assert_eq!(starts.iter().map(|s| s.0).collect::<Vec<_>>(), ids);
            for (i, &(_, at)) in starts.iter().enumerate() {
                let expected = QUIET.as_secs_f32() + i as f32 * every;
                assert!((expected..expected + 0.1).contains(&at), "{threads} threads, {repair}: {starts:?}");
            }
        }
    }

    /// What an object draws while the generated level it wants is not made.
    #[test]
    fn a_replacement_outfit_uses_a_ready_source_while_its_cache_is_checked() {
        let mut scene = scene();
        let [id, old] = [9, 10].map(Uuid::from_u128);
        let mesh = |id, lod, alt| GeomKey::Mesh { id, lod, alt };
        let source = mesh(id, 3, 0);
        let wanted = mesh(id, 3, 1);
        let previous = mesh(old, 3, 1);
        scene.meshes.test_uploaded_level(id, 3);
        scene.geom_insert(previous, built());
        scene.geom_insert(wanted, GeomState::Pending);
        assert_eq!(scene.stand_in(wanted, Some(previous)), None);
        scene.geom_insert(source, built());
        assert_eq!(scene.stand_in(wanted, Some(previous)), Some(source));
        assert_eq!(scene.stand_in(wanted, Some(mesh(id, 2, 0))), Some(source));
        assert_eq!(scene.stand_in(wanted, Some(mesh(id, 3, 3))), Some(source));
        assert_eq!(scene.stand_in(source, Some(previous)), None);
        scene.meshes.after_load = false;
        assert_eq!(scene.stand_in(wanted, Some(previous)), None);
    }

    #[test]
    fn a_distant_version_can_borrow_only_finer_resident_geometry_of_the_same_mesh() {
        let mut scene = scene();
        let id = Uuid::from_u128(9);
        let key = |alt| GeomKey::Mesh { id, lod: 3, alt };
        scene.meshes.test_uploaded_level(id, 3);
        scene.meshes.set_hold(true, Instant::now());
        scene.meshes.want_variant(id, 3, 3);
        scene.geom_insert(key(0), built());
        scene.geom_insert(
            GeomKey::Mesh {
                id: Uuid::from_u128(10),
                lod: 3,
                alt: 1,
            },
            built(),
        );
        assert_eq!(scene.stand_in(key(3), Some(key(0))), Some(key(0)));
        scene.geom_insert(key(1), built());
        scene.geom_insert(key(2), GeomState::Pending);
        assert_eq!(scene.stand_in(key(3), Some(key(1))), Some(key(1)));
        assert_eq!(scene.stand_in(key(3), None), Some(key(1)));
        scene.geom_insert(key(2), built());
        assert_eq!(scene.stand_in(key(3), Some(key(0))), Some(key(2)));
        assert_eq!(scene.stand_in(key(1), None), Some(key(0)));
        assert_eq!(scene.stand_in(key(0), Some(key(2))), None);
        scene.meshes.after_load = false;
        assert_eq!(scene.stand_in(key(3), Some(key(1))), None);
    }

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
