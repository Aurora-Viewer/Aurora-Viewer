//! Deep profile (AURORA_PROFILE=1): beside the `perf summary` and `net
//! summary` lines of each second, every 10 s one line per area, so that a
//! long session can be ranked by what costs the most: `msg summary` (UDP
//! messages by type, object updates by kind), `http summary` (requests by
//! kind of asset and by host), `asset summary` (texture and mesh decodes,
//! their queues, GPU uploads, disk caches), `object flow` (arrivals,
//! outstanding work and visibility), `avatar summary` (how the
//! avatars are drawn, what they wear and play), `memory summary` (the
//! process and the GPU by kind), and `memory largest` (the largest things
//! that the renderer keeps on the GPU, by their label). The `cpu summary` line
//! comes from its own thread (sys_probe.rs). Off without the variable: the
//! counting points read one flag (`aurora_net::probe::enabled`) and stop there.
//! docs/TESTING.md #profiling lists the fields.

use crate::scene::{AvatarCounts, AvatarSample};
use crate::sys_probe::ProcessMemory;
use aurora_net::probe::{self, Durations, Hist, HttpTotals, MessageCount};
use parking_lot::Mutex;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Time covered by one set of lines.
const PERIOD: Duration = Duration::from_secs(10);
/// The probes are read this often (the resource monitor's second).
const SECOND: Duration = Duration::from_secs(1);
/// Message types listed in each direction.
const TOP_MESSAGES: usize = 15;
/// Hosts listed in `http summary`.
const TOP_HOSTS: usize = 5;

/// Durations of the background jobs, counted by the jobs themselves.
struct AssetProbes {
    /// A texture made, from its JPEG 2000 file or from its record to its staged
    /// chain: from when its worker took it, or ended the one before it if that
    /// is later.
    texture: Hist,
    /// A mesh level of detail decoded and turned into GPU geometry.
    mesh_lod: Hist,
    /// The header and skin of downloaded or cached mesh bytes.
    mesh_parse: Hist,
    /// Generated faces (indexed and unsplit/skipped), input corners and worker time
    /// in nanoseconds. Cached replays bypass tangent generation entirely.
    tangents: Mutex<[u64; 4]>,
    /// Vertices in fours, scalar vertices, worker nanoseconds and vertices
    /// in eights. Disjoint counts keep shares bounded across sample windows.
    vertices: Mutex<[u64; 4]>,
    /// P22 and baseline face counts, triangle counts, total worker nanoseconds.
    order: Mutex<[u64; 5]>,
}

static ASSETS: AssetProbes = AssetProbes {
    texture: Hist::new(),
    mesh_lod: Hist::new(),
    mesh_parse: Hist::new(),
    tangents: Mutex::new([0; 4]),
    vertices: Mutex::new([0; 4]),
    order: Mutex::new([0; 5]),
};

/// Mesh disk cache reads found, missed: cumulative, never reset, so the
/// monitor and the profiler each read them against their own baseline.
#[derive(Default)]
struct MeshCacheReads([AtomicU64; 2]);

impl MeshCacheReads {
    fn record(&self, hit: bool) {
        self.0[usize::from(!hit)].fetch_add(1, Relaxed);
    }

    fn totals(&self) -> [u64; 2] {
        self.0.each_ref().map(|counter| counter.load(Relaxed))
    }
}

static MESH_CACHE: MeshCacheReads = MeshCacheReads([const { AtomicU64::new(0) }; 2]);

/// The start of a timed job, when the probes are on.
pub fn timer() -> Option<Instant> {
    probe::enabled().then(Instant::now)
}

/// A texture decode job that started at `start` ended.
pub fn texture_decoded(start: Option<Instant>) {
    if let Some(start) = start {
        ASSETS.texture.add(start.elapsed());
    }
}

/// A mesh level of detail built from `start`.
pub fn mesh_built(start: Option<Instant>) {
    if let Some(start) = start {
        ASSETS.mesh_lod.add(start.elapsed());
    }
}

/// One timing per face, including faces that reuse cached tangents.
pub(crate) fn mesh_vertices_prepared(start: Option<Instant>, batched: usize, scalar: usize, wide: usize) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        // Publish each operation as a unit so the interval boundary can
        // never separate its work counts from its duration.
        let mut totals = ASSETS.vertices.lock();
        totals[0] += (batched - wide) as u64;
        totals[1] += scalar as u64;
        totals[2] += ns;
        totals[3] += wide as u64;
    }
}

/// Includes the adaptive choice. Replays that already have ordered indices
/// never reach this probe.
pub(crate) fn mesh_ordered(start: Option<Instant>, p22: bool, triangles: usize) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        let slot = usize::from(!p22);
        let mut totals = ASSETS.order.lock();
        totals[slot] += 1;
        totals[slot + 2] += triangles as u64;
        totals[4] += ns;
    }
}

/// Record one calculation per face, including the 16-bit unsplit case.
pub(crate) fn tangents_generated(start: Option<Instant>, indexed: bool, corners: usize) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        let mut totals = ASSETS.tangents.lock();
        totals[usize::from(!indexed)] += 1;
        totals[2] += corners as u64;
        totals[3] += ns;
    }
}

/// Mesh bytes parsed from `start`.
pub fn mesh_parsed(start: Option<Instant>) {
    if let Some(start) = start {
        ASSETS.mesh_parse.add(start.elapsed());
    }
}

/// A mesh's disk cache file was found (`hit`) or not.
pub fn mesh_cache_read(hit: bool) {
    if probe::enabled() {
        MESH_CACHE.record(hit);
    }
}

/// Cumulative reads while monitoring or profiling. Each reader keeps
/// its own baseline, independent of the current probe sample.
pub fn mesh_cache_counts() -> [u64; 2] {
    MESH_CACHE.totals()
}

/// The reads counted between two [`mesh_cache_counts`] readings.
pub fn mesh_cache_delta(before: [u64; 2], after: [u64; 2]) -> [u64; 2] {
    std::array::from_fn(|i| after[i].saturating_sub(before[i]))
}

/// What the main thread knows of each frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct FrameSample {
    /// Texture bytes sent to the GPU this frame.
    pub texture_upload_bytes: u64,
    /// Textures waiting for a decode or being decoded, and decoded ones
    /// waiting for their upload.
    pub decoding: usize,
    pub pending_upload: usize,
    /// Background jobs queued or running, and geometries being built.
    pub jobs: usize,
    pub geom_pending: usize,
    pub meshes_fetching: usize,
    pub avatars: AvatarCounts,
    /// Skeletons posed this frame and those built again.
    pub posed: usize,
    pub skeletons_rebuilt: usize,
}

/// GPU memory at the end of a period (bytes).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GpuMemory {
    /// What the system lets the process use and what the driver counts for
    /// it, and its live textures and buffers (VK_EXT_memory_budget; None
    /// when the driver does not say).
    pub video: Option<aurora_render::vram::VideoMemory>,
    pub textures: u32,
    pub texture_bytes: u64,
    pub pages: u32,
    pub page_bytes: u64,
    pub geometry_bytes: u64,
    /// Geometry arena in use: vertices and indices.
    pub geometry_used: u64,
    /// What the texture streamer keeps the pages under, and its pressure
    /// step (texture_budget.rs).
    pub texture_target: u64,
    pub pressure: u8,
}

/// What the main thread reads at the end of a period only.
#[derive(Debug, Default, Clone, Copy)]
pub struct PeriodSample {
    pub avatars: AvatarSample,
    pub added: [u64; 2],
    pub known: usize,
    pub missing_roots: Option<usize>,
    pub sync_wait: usize,
    /// Main-thread time given to them since the start (scene/arrival_share.rs).
    pub given_to_arrivals: Duration,
    pub visible: usize,
    /// The mesh files in memory, and those of them that nothing uses, as
    /// they were last counted.
    pub mesh_files: Option<crate::scene::meshes::HeldBytes>,
    pub gpu: GpuMemory,
    pub process: Option<ProcessMemory>,
    /// Texture disk cache since the start: JPEG 2000 reads found, missed,
    /// and pictures made from a record of the pack.
    pub texture_cache: [u64; 3],
    /// Geometry bytes written to the GPU since the start.
    pub geometry_uploaded: u64,
    /// Asset requests waiting for a slot now.
    pub http_queued: u32,
}

/// Sums of the frames of a period.
#[derive(Debug, Default, Clone, Copy)]
struct Frames {
    count: u32,
    texture_upload_bytes: u64,
    decoding: (u64, usize),
    pending_upload: (u64, usize),
    jobs: (u64, usize),
    geom_pending: usize,
    meshes_fetching: usize,
    avatars_total_max: usize,
    pictured: u64,
    posed: (u64, usize),
    skeletons_rebuilt: (u64, usize),
    last: AvatarCounts,
}

/// Totals since the start, kept to report the period's share.
#[derive(Debug, Default, Clone, Copy)]
struct Before {
    texture_cache: [u64; 3],
    geometry_uploaded: u64,
    page_faults: u32,
    given_to_arrivals: Duration,
}

/// What the probes counted over a span: the network's messages and
/// requests, the background jobs' durations.
#[derive(Debug, Default, Clone)]
pub struct ProbeTotals {
    pub messages: [Vec<MessageCount>; 2],
    pub objects: [u64; 9],
    pub http: HttpTotals,
    texture: Durations,
    mesh_lod: Durations,
    mesh_parse: Durations,
    tangents: [u64; 4],
    vertices: [u64; 4],
    order: [u64; 5],
    /// Length of the span (s).
    pub secs: f32,
}

impl ProbeTotals {
    /// What the probes counted since the last take; they start again from
    /// nothing.
    fn take(secs: f32) -> ProbeTotals {
        ProbeTotals {
            messages: probe::take_messages(),
            objects: probe::take_objects(),
            http: probe::take_http(),
            texture: ASSETS.texture.take(),
            mesh_lod: ASSETS.mesh_lod.take(),
            mesh_parse: ASSETS.mesh_parse.take(),
            tangents: std::mem::take(&mut *ASSETS.tangents.lock()),
            vertices: std::mem::take(&mut *ASSETS.vertices.lock()),
            order: std::mem::take(&mut *ASSETS.order.lock()),
            secs,
        }
    }

    /// Adds a later span.
    fn merge(&mut self, later: &ProbeTotals) {
        probe::merge_messages(&mut self.messages, &later.messages);
        for (a, b) in self.objects.iter_mut().zip(later.objects) {
            *a += b;
        }
        self.http.merge(&later.http);
        self.texture.merge(&later.texture);
        self.mesh_lod.merge(&later.mesh_lod);
        self.mesh_parse.merge(&later.mesh_parse);
        for (total, more) in self.tangents.iter_mut().zip(later.tangents) {
            *total += more;
        }
        for (total, more) in self.vertices.iter_mut().zip(later.vertices) {
            *total += more;
        }
        for (total, more) in self.order.iter_mut().zip(later.order) {
            *total += more;
        }
        self.secs += later.secs;
    }

    /// Texture decodes of the span: (count, median ms).
    pub fn texture_decodes(&self) -> (u64, f32) {
        (self.texture.count(), self.texture.percentile(50.0))
    }

    /// Mesh levels of detail built over the span: (count, median ms).
    pub fn mesh_builds(&self) -> (u64, f32) {
        (self.mesh_lod.count(), self.mesh_lod.percentile(50.0))
    }
}

/// Compare with the first view of each second so a zoom that returns to
/// its start within the interval still shows up. Never log coordinates.
#[derive(Clone, Copy)]
struct View {
    eye: glam::Vec3,
    aim: glam::Vec3,
    distance: f32,
    fov: f32,
}

#[derive(Default)]
struct CameraActivity {
    since: Option<Instant>,
    start: Option<View>,
    moved: bool,
    turned: bool,
    zoomed: bool,
    fov_changed: bool,
}

impl CameraActivity {
    // The probe window restarts when the resource monitor opens. Keep the
    // camera's interval independent of that cut.
    fn sample(&mut self, view: View, now: Instant) {
        self.observe(view);
        if now.duration_since(*self.since.get_or_insert(now)) >= SECOND {
            self.finish_second(view);
            self.since = Some(now);
        }
    }

    fn observe(&mut self, view: View) {
        let start = self.start.get_or_insert(view);
        self.moved |= start.eye.distance_squared(view.eye) > 0.01_f32.powi(2);
        self.turned |= start.aim.distance_squared(view.aim) > 0.002_f32.powi(2);
        self.zoomed |= (start.distance - view.distance).abs() > 0.01;
        self.fov_changed |= (start.fov - view.fov).abs() > 0.001;
    }

    fn finish_second(&mut self, view: View) {
        if self.moved || self.turned || self.zoomed || self.fov_changed {
            log::info!(
                "camera activity: moved={} turned={} focus_distance_changed={} fov_changed={}",
                self.moved,
                self.turned,
                self.zoomed,
                self.fov_changed
            );
        }
        *self = Self {
            start: Some(view),
            ..Self::default()
        };
    }
}

pub struct DeepProfile {
    camera: CameraActivity,
    enabled: bool,
    /// The probes count for the resource monitor, without a log line.
    live: bool,
    start: Option<Instant>,
    frames: Frames,
    before: Option<Before>,
    /// Start of the second being counted.
    second: Option<Instant>,
    /// The probes of the 10 s period so far (with AURORA_PROFILE).
    probes: ProbeTotals,
    /// The last complete probe sample shown by the monitor.
    last_second: Option<ProbeTotals>,
    /// A shared profiling interval is visible only if it starts after the monitor opened.
    monitor_opened: Option<Instant>,
    /// The mesh cache reads at the last logged period (with AURORA_PROFILE).
    mesh_cache_base: [u64; 2],
}

impl Default for DeepProfile {
    fn default() -> Self {
        DeepProfile::new(std::env::var_os("AURORA_PROFILE").is_some())
    }
}

impl DeepProfile {
    /// Turns the probes on and starts the CPU thread when `enabled`; call
    /// it from the main thread (its id names the `main` group).
    pub fn new(enabled: bool) -> Self {
        let mesh_cache_base = mesh_cache_counts();
        if enabled {
            probe::enable();
            crate::sys_probe::start(crate::sys_probe::current_thread_id());
        }
        DeepProfile {
            camera: CameraActivity::default(),
            enabled,
            live: false,
            start: None,
            frames: Frames::default(),
            before: None,
            second: None,
            probes: ProbeTotals::default(),
            last_second: None,
            monitor_opened: None,
            mesh_cache_base,
        }
    }

    /// The probes count while the resource monitor is open (they are on
    /// for good with AURORA_PROFILE); nothing more is logged.
    pub fn set_live(&mut self, live: bool) {
        self.set_live_with(
            live,
            || {
                ProbeTotals::take(0.0);
            },
            probe::set_enabled,
        );
    }

    /// [`DeepProfile::set_live`] with the process-wide probe calls passed
    /// in, so a test can check that opening drains before it enables.
    fn set_live_with(&mut self, live: bool, drain: impl FnOnce(), set_enabled: impl FnOnce(bool)) {
        if live == self.live {
            return;
        }
        self.live = live;
        if self.enabled {
            self.monitor_opened = live.then(Instant::now);
            self.last_second = None;
        } else {
            self.reset_probe_window(live, drain);
            set_enabled(live);
        }
    }

    fn reset_probe_window(&mut self, live: bool, drain: impl FnOnce()) {
        // Drop the UDP message and object counts left from before the
        // monitor opened. probe::set_enabled already drops the HTTP bytes
        // (#5043); a take keeps the in-flight HTTP gauge either way.
        if live {
            drain();
        }
        self.second = live.then(Instant::now);
        self.last_second = None;
    }

    /// Reads the probes once a second, while they count; true when the
    /// main thread should call [`DeepProfile::end_frame`] too (logging).
    pub fn tick(&mut self, camera: Option<&crate::camera::Camera>) -> bool {
        if !self.enabled && !self.live {
            return false;
        }
        let now = Instant::now();
        if self.enabled {
            self.camera(camera, now);
        }
        self.sample_at(now, ProbeTotals::take);
        self.enabled
    }

    fn sample_at(&mut self, now: Instant, take: impl FnOnce(f32) -> ProbeTotals) {
        let second = *self.second.get_or_insert(now);
        let elapsed = now.duration_since(second);
        if elapsed >= SECOND {
            self.second = Some(now);
            let taken = take(elapsed.as_secs_f32());
            if self.enabled {
                self.probes.merge(&taken);
            }
            if self.monitor_opened.is_none_or(|opened| second >= opened) {
                self.last_second = Some(taken);
            }
        }
    }

    /// What the probes counted over the latest complete interval.
    pub fn last_second(&self) -> Option<&ProbeTotals> {
        self.last_second.as_ref()
    }

    /// Log at a sample boundary so the logger never drains an interval
    /// before the monitor has seen it.
    fn take_log_probes(&mut self) -> Option<ProbeTotals> {
        (self.probes.secs >= PERIOD.as_secs_f32()).then(|| std::mem::take(&mut self.probes))
    }

    /// Only called while logging.
    fn camera(&mut self, camera: Option<&crate::camera::Camera>, now: Instant) {
        let Some(camera) = camera else {
            self.camera = CameraActivity::default();
            return;
        };
        let view = View {
            eye: camera.position,
            aim: camera.forward(),
            distance: camera.position.distance(camera.target),
            fov: camera.fov_y,
        };
        self.camera.sample(view, now);
    }

    /// End of a frame: adds it to the period, and every 10 s writes the
    /// lines, reading what only the end of a period needs from `period`.
    pub fn end_frame(&mut self, frame: FrameSample, period: impl FnOnce() -> PeriodSample) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        let start = *self.start.get_or_insert(now);
        self.add(&frame);
        let elapsed = now.duration_since(start);
        let Some(p) = self.take_log_probes() else {
            return;
        };
        self.start = Some(now);
        let sample = period();
        let frames = std::mem::take(&mut self.frames);
        let secs = elapsed.as_secs_f32();
        let before = self.before.replace(Before {
            texture_cache: sample.texture_cache,
            geometry_uploaded: sample.geometry_uploaded,
            page_faults: sample.process.map_or(0, |p| p.page_faults),
            given_to_arrivals: sample.given_to_arrivals,
        });
        log::info!(
            "msg summary: {}",
            probe::message_line(&p.messages, &p.objects, p.secs, TOP_MESSAGES)
        );
        log::info!("http summary: {}", probe::http_line(&p.http, sample.http_queued, p.secs, TOP_HOSTS));
        let mesh_cache = mesh_cache_counts();
        let jobs = JobTimes {
            texture: p.texture,
            mesh_lod: p.mesh_lod,
            mesh_parse: p.mesh_parse,
            mesh_cache: mesh_cache_delta(self.mesh_cache_base, mesh_cache),
        };
        self.mesh_cache_base = mesh_cache;
        let before = before.unwrap_or(Before {
            // (these reads begin with the frames, as the time given to the arrivals
            // does: the first line has all of them)
            texture_cache: [0; 3],
            geometry_uploaded: sample.geometry_uploaded,
            page_faults: sample.process.map_or(0, |p| p.page_faults),
            given_to_arrivals: Duration::ZERO,
        });
        log::info!("asset summary: {}", asset_line(&frames, &jobs, &sample, &before, secs));
        log::info!("object flow: {}", object_line(&sample, &before));
        let [four, scalar, ns, wide] = p.vertices;
        let batched = four + wide;
        log::info!(
            "mesh vertices: mode={} batched={batched} scalar={scalar} worker_ms={:.3} wide={wide}",
            crate::scene::jobs::vertex_mode_name(),
            ns as f64 / 1e6
        );
        let [p22, baseline, p22_triangles, baseline_triangles, ns] = p.order;
        log::info!(
            "mesh order: mode={} p22={p22} baseline={baseline} p22_triangles={p22_triangles} baseline_triangles={baseline_triangles} worker_ms={:.3}",
            crate::scene::jobs::mesh_order_name(),
            ns as f64 / 1e6
        );
        let [indexed, other, corners, ns] = p.tangents;
        log::info!(
            "tangent generation: mode={} indexed={indexed} unsplit_or_skipped={other} corners={corners} worker_ms={:.3}",
            crate::scene::tangents::generator_name(),
            ns as f64 / 1e6
        );
        log::info!("avatar summary: {}", avatar_line(&frames, &sample.avatars, secs));
        log::info!("memory summary: {}", memory_line(&sample, &before, secs));
    }

    fn add(&mut self, f: &FrameSample) {
        let s = &mut self.frames;
        s.count += 1;
        s.texture_upload_bytes += f.texture_upload_bytes;
        let sum_max = |acc: &mut (u64, usize), v: usize| {
            acc.0 += v as u64;
            acc.1 = acc.1.max(v);
        };
        sum_max(&mut s.decoding, f.decoding);
        sum_max(&mut s.pending_upload, f.pending_upload);
        sum_max(&mut s.jobs, f.jobs);
        sum_max(&mut s.posed, f.posed);
        sum_max(&mut s.skeletons_rebuilt, f.skeletons_rebuilt);
        s.geom_pending = s.geom_pending.max(f.geom_pending);
        s.meshes_fetching = s.meshes_fetching.max(f.meshes_fetching);
        s.avatars_total_max = s.avatars_total_max.max(f.avatars.total);
        s.pictured += f.avatars.pictured as u64;
        s.last = f.avatars;
    }
}

/// The jobs' durations over a period.
struct JobTimes {
    texture: Durations,
    mesh_lod: Durations,
    mesh_parse: Durations,
    mesh_cache: [u64; 2],
}

fn avg((sum, _): (u64, usize), frames: u32) -> f32 {
    sum as f32 / frames.max(1) as f32
}

const MB: f32 = 1024.0 * 1024.0;

/// `asset summary`: decodes (ms), queues (average and most over the
/// frames), disk caches, uploads to the GPU (MB/s).
fn asset_line(f: &Frames, j: &JobTimes, s: &PeriodSample, before: &Before, secs: f32) -> String {
    let secs = secs.max(1e-3);
    let cache: [u64; 3] = std::array::from_fn(|i| s.texture_cache[i].saturating_sub(before.texture_cache[i]));
    format!(
        "texture_decode {} | decoding avg={:.1} max={} upload_wait avg={:.1} max={} | j2k_cache hit={} miss={} record_hit={} \
         | mesh_decode {} | mesh_parse {} | mesh_cache hit={} miss={} meshes_fetching_max={} | jobs avg={:.1} max={} geom_pending_max={} \
         | gpu_upload textures={:.2} MB/s geometry={:.2} MB/s",
        j.texture.describe(),
        avg(f.decoding, f.count),
        f.decoding.1,
        avg(f.pending_upload, f.count),
        f.pending_upload.1,
        cache[0],
        cache[1],
        cache[2],
        j.mesh_lod.describe(),
        j.mesh_parse.describe(),
        j.mesh_cache[0],
        j.mesh_cache[1],
        f.meshes_fetching,
        avg(f.jobs, f.count),
        f.jobs.1,
        f.geom_pending,
        f.texture_upload_bytes as f32 / MB / secs,
        s.geometry_uploaded.saturating_sub(before.geometry_uploaded) as f32 / MB / secs,
    )
}

/// Additions count new slots during this period, even if an object left
/// again. The rest are snapshots. A bound fallback can be both prepared
/// and waiting, and a prepared object can be outside the camera.
fn object_line(s: &PeriodSample, before: &Before) -> String {
    let [added, new_roots] = s.added;
    let given = s.given_to_arrivals.saturating_sub(before.given_to_arrivals).as_secs_f32() * 1000.0;
    let missing = s.missing_roots.map_or_else(|| "-".to_owned(), |n| n.to_string());
    format!(
        "added={added} new_roots={new_roots} known={} worn={} missing_roots={missing} sync_wait={} geometry_wait={} prepared={} visible={} given_ms={given:.0}",
        s.known, s.avatars.attachments, s.sync_wait, s.avatars.geometry_wait, s.avatars.prepared, s.visible
    )
}

/// `avatar summary`: how the avatars of the last frame are drawn, what they
/// wear (triangles in thousands) and play, and the skeletons posed and
/// built again per frame.
fn avatar_line(f: &Frames, a: &AvatarSample, secs: f32) -> String {
    let c = &f.last;
    let mut out = format!(
        "total={} max={} full={} full_in_view={} impostors={} impostors_in_view={} pictures/s={:.1} silhouettes={} loading={}",
        c.total,
        f.avatars_total_max,
        c.full,
        c.full_in_view,
        c.impostors,
        c.impostors_in_view,
        f.pictured as f32 / secs.max(1e-3),
        c.silhouettes,
        c.loading,
    );
    let _ = write!(
        out,
        " | focus_full={} focus_meshes={} focus_high_requested={} focus_high_bound={} \
         | complexity total={} max={} avg={:.0} known={} | attachments={} full={} rigged={} rigged_tris_k={:.0} full={:.0} worn_tris_k_full={:.0} \
         | animations={} max={} | posed avg={:.1} max={} skeletons_rebuilt avg={:.2} max={}",
        a.focus_full,
        a.focus_meshes,
        a.focus_high_requested,
        a.focus_high_bound,
        a.complexity_total,
        a.complexity_max,
        a.complexity_total as f32 / a.complexity_known.max(1) as f32,
        a.complexity_known,
        a.attachments,
        a.attachments_full,
        a.rigged,
        a.rigged_triangles as f32 / 1000.0,
        a.rigged_triangles_full as f32 / 1000.0,
        a.worn_triangles_full as f32 / 1000.0,
        a.animations,
        a.animations_max,
        avg(f.posed, f.count),
        f.posed.1,
        avg(f.skeletons_rebuilt, f.count),
        f.skeletons_rebuilt.1,
    );
    out
}

/// `memory summary` (MB): the process, then the GPU by kind; `other` is
/// what the process holds on the GPU beside the texture pages and the
/// geometry (render targets, shadow maps, tables…).
fn memory_line(s: &PeriodSample, before: &Before, secs: f32) -> String {
    let mb = |b: u64| b as f32 / MB;
    let mut out = match s.process {
        Some(p) => format!(
            "process working_set={:.0} peak={:.0} private={:.0} page_faults/s={:.0}",
            mb(p.working_set),
            mb(p.peak_working_set),
            mb(p.private),
            p.page_faults.wrapping_sub(before.page_faults) as f32 / secs.max(1e-3)
        ),
        None => "process -".to_string(),
    };
    let _ = match s.mesh_files {
        Some(held) => write!(
            out,
            " | mesh_files={} mesh_files_mb={:.0} unused_mb={:.0}",
            held.meshes,
            mb(held.bytes as u64),
            mb(held.unused as u64)
        ),
        None => write!(out, " | mesh_files=-"),
    };
    let g = &s.gpu;
    match g.video {
        Some(v) => {
            let _ = write!(
                out,
                " | gpu budget={:.0} usage={:.0} allocated={:.0} other={:.0}",
                mb(v.budget),
                mb(v.usage),
                mb(v.allocated),
                mb(v.allocated.saturating_sub(g.page_bytes + g.geometry_bytes))
            );
        }
        None => out.push_str(" | gpu budget=-"),
    }
    let _ = write!(
        out,
        " | textures={} texture_mb={:.0} pages={} pages_mb={:.0} texture_target_mb={:.0} pressure={} | geometry_mb={:.0} geometry_used_mb={:.0}",
        g.textures,
        mb(g.texture_bytes),
        g.pages,
        mb(g.page_bytes),
        mb(g.texture_target),
        g.pressure,
        mb(g.geometry_bytes),
        mb(g.geometry_used),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_intervals_span_a_partial_probe_second() {
        let view = View {
            eye: glam::Vec3::ZERO,
            aim: glam::Vec3::X,
            distance: 4.,
            fov: 1.,
        };
        let start = Instant::now();
        let mut activity = CameraActivity::default();
        activity.sample(view, start);
        activity.sample(View { distance: 3.9, ..view }, start + Duration::from_millis(800));
        assert!(activity.zoomed);
        activity.sample(view, start + SECOND);
        assert!(!activity.zoomed);
        assert_eq!(activity.since, Some(start + SECOND));
    }

    #[test]
    fn a_small_zoom_and_return_still_marks_the_second() {
        let view = View {
            eye: glam::Vec3::ZERO,
            aim: glam::Vec3::X,
            distance: 4.,
            fov: 1.,
        };
        let mut activity = CameraActivity::default();
        activity.observe(view);
        activity.observe(View { distance: 4.001, ..view });
        assert!(!activity.moved && !activity.turned && !activity.zoomed && !activity.fov_changed);
        activity.observe(View {
            eye: glam::Vec3::X * 0.1,
            distance: 3.9,
            ..view
        });
        activity.observe(view);
        assert!(activity.moved && activity.zoomed && !activity.turned && !activity.fov_changed);
        activity.finish_second(view);
        activity.observe(View {
            aim: glam::Vec3::Y,
            fov: 0.9,
            ..view
        });
        assert!(!activity.moved && !activity.zoomed && activity.turned && activity.fov_changed);
    }

    #[test]
    fn object_progress_keeps_arrivals_separate_from_prepared_and_visible_counts() {
        let sample = PeriodSample {
            avatars: AvatarSample {
                prepared: 78,
                attachments: 48,
                geometry_wait: 21,
                ..Default::default()
            },
            added: [20, 6],
            known: 100,
            sync_wait: 5,
            given_to_arrivals: Duration::from_millis(1250),
            visible: 16,
            ..Default::default()
        };
        let before = Before {
            given_to_arrivals: Duration::from_millis(1000),
            ..Default::default()
        };
        assert_eq!(
            object_line(&sample, &before),
            "added=20 new_roots=6 known=100 worn=48 missing_roots=- sync_wait=5 geometry_wait=21 prepared=78 visible=16 given_ms=250"
        );
        let none_missing = PeriodSample {
            missing_roots: Some(0),
            ..sample
        };
        assert!(object_line(&none_missing, &before).contains("missing_roots=0 "));
    }

    #[test]
    fn frames_add_up_to_averages_and_peaks() {
        let mut p = DeepProfile {
            camera: CameraActivity::default(),
            enabled: true,
            live: false,
            start: None,
            frames: Frames::default(),
            before: None,
            second: None,
            probes: ProbeTotals::default(),
            last_second: None,
            monitor_opened: None,
            mesh_cache_base: [0; 2],
        };
        for (decoding, rebuilt) in [(10, 0), (30, 2)] {
            p.add(&FrameSample {
                texture_upload_bytes: 1 << 20,
                decoding,
                skeletons_rebuilt: rebuilt,
                avatars: AvatarCounts {
                    total: 40,
                    pictured: 3,
                    ..AvatarCounts::default()
                },
                ..FrameSample::default()
            });
        }
        let f = p.frames;
        assert_eq!((f.count, f.decoding, f.skeletons_rebuilt, f.pictured), (2, (40, 30), (2, 2), 6));
        let jobs = JobTimes {
            texture: Durations::default(),
            mesh_lod: Durations::default(),
            mesh_parse: Durations::default(),
            mesh_cache: [4, 1],
        };
        let sample = PeriodSample {
            texture_cache: [15, 5, 7],
            geometry_uploaded: 30 << 20,
            ..PeriodSample::default()
        };
        let before = Before {
            texture_cache: [10, 5, 2],
            geometry_uploaded: 10 << 20,
            ..Before::default()
        };
        let line = asset_line(&f, &jobs, &sample, &before, 10.0);
        assert!(line.starts_with("texture_decode n=0 | decoding avg=20.0 max=30 "), "{line}");
        assert!(line.contains("| j2k_cache hit=5 miss=0 record_hit=5 |"), "{line}");
        assert!(line.contains("| mesh_cache hit=4 miss=1 "), "{line}");
        assert!(line.ends_with("| gpu_upload textures=0.20 MB/s geometry=2.00 MB/s"), "{line}");
        let line = avatar_line(&f, &AvatarSample::default(), 2.0);
        assert!(line.contains("| focus_full=false focus_meshes=0 focus_high_requested=0 focus_high_bound=0 |"));
        assert!(
            line.starts_with("total=40 max=40 full=0 full_in_view=0 impostors=0 impostors_in_view=0 pictures/s=3.0 "),
            "{line}"
        );
        assert!(line.ends_with("skeletons_rebuilt avg=1.00 max=2"), "{line}");
    }

    #[test]
    fn opening_the_monitor_drains_before_enabling_the_probes() {
        use std::cell::RefCell;

        let calls = RefCell::new(Vec::new());
        let drain = || calls.borrow_mut().push("drain");
        let set_enabled = |on: bool| calls.borrow_mut().push(if on { "enable" } else { "disable" });
        let mut p = DeepProfile::new(false);
        p.set_live_with(true, drain, set_enabled);
        assert_eq!(*calls.borrow(), ["drain", "enable"]);
        assert!(p.second.is_some() && p.last_second.is_none());

        p.last_second = Some(ProbeTotals::default());
        p.set_live_with(true, drain, set_enabled);
        assert_eq!(calls.borrow().len(), 2, "already live: nothing to do");
        p.set_live_with(false, drain, set_enabled);
        assert_eq!(*calls.borrow(), ["drain", "enable", "disable"]);
        assert!(p.second.is_none() && p.last_second.is_none());

        // With AURORA_PROFILE the probes stay on and nothing is drained.
        let mut p = DeepProfile::new(false);
        p.enabled = true;
        calls.borrow_mut().clear();
        p.set_live_with(true, drain, set_enabled);
        p.set_live_with(false, drain, set_enabled);
        assert!(calls.borrow().is_empty());
    }

    #[test]
    fn reopening_the_monitor_clears_the_old_window_and_unseen_counts() {
        use std::cell::Cell;

        let mut p = DeepProfile::new(false);
        let bytes = Cell::new(0);
        let take = |secs| {
            let mut sample = ProbeTotals {
                secs,
                ..ProbeTotals::default()
            };
            sample.http.kinds[0].bytes = bytes.replace(0);
            sample
        };
        p.reset_probe_window(true, || bytes.set(0));
        bytes.set(80);
        p.sample_at(p.second.unwrap() + SECOND, take);
        assert_eq!(p.last_second().unwrap().http.kinds[0].bytes, 80);

        bytes.set(150);
        p.reset_probe_window(false, || panic!("the monitor is stopping"));
        assert!(p.last_second().is_none());
        p.reset_probe_window(true, || bytes.set(0));
        assert!(p.last_second().is_none());
        bytes.set(20);
        p.sample_at(p.second.unwrap() + SECOND, take);
        assert_eq!(p.last_second().unwrap().http.kinds[0].bytes, 20);
    }

    #[test]
    fn profile_logging_uses_complete_samples_without_consuming_the_displayed_sample() {
        let mut p = DeepProfile::new(false);
        p.enabled = true;
        let start = Instant::now();
        p.sample_at(start, |_| panic!("the first interval has not elapsed"));
        for second in 1..=10 {
            p.sample_at(start + Duration::from_secs(second), |secs| {
                let mut sample = ProbeTotals {
                    secs,
                    ..ProbeTotals::default()
                };
                sample.http.kinds[0].bytes = second;
                sample
            });
            if second < 10 {
                assert!(p.take_log_probes().is_none());
            }
        }
        let period = p.take_log_probes().expect("ten complete intervals");
        assert_eq!(period.secs, 10.0);
        assert_eq!(period.http.kinds[0].bytes, 55);
        assert_eq!(p.last_second().unwrap().http.kinds[0].bytes, 10);
        assert!(p.take_log_probes().is_none());
        p.sample_at(start + Duration::from_millis(10_500), |_| {
            panic!("the logger must leave the window running")
        });
        p.sample_at(start + Duration::from_secs(11), |secs| ProbeTotals {
            secs,
            ..ProbeTotals::default()
        });
        assert_eq!(p.last_second().unwrap().secs, 1.0);
    }

    #[test]
    fn reopening_while_profiling_rejects_intervals_started_before_opening() {
        let mut p = DeepProfile::new(false);
        p.enabled = true;
        p.set_live(true);
        let first_open = p.monitor_opened.unwrap() - SECOND * 2;
        p.monitor_opened = Some(first_open);
        p.second = Some(first_open);
        let sample = |bytes| {
            move |secs| {
                let mut totals = ProbeTotals {
                    secs,
                    ..ProbeTotals::default()
                };
                totals.http.kinds[0].bytes = bytes;
                totals
            }
        };
        p.sample_at(first_open + SECOND, sample(80));
        assert_eq!(p.last_second().unwrap().http.kinds[0].bytes, 80);

        p.set_live(false);
        p.set_live(true);
        let reopened = p.monitor_opened.unwrap();
        assert!(p.last_second().is_none());

        p.sample_at(reopened + Duration::from_millis(500), sample(150));
        assert!(p.last_second().is_none());
        p.sample_at(reopened + Duration::from_millis(1500), sample(20));
        assert_eq!(p.last_second().unwrap().http.kinds[0].bytes, 20);
        assert_eq!(p.probes.http.kinds[0].bytes, 250);
    }

    #[test]
    fn mesh_cache_readers_use_independent_baselines_between_samples() {
        let cache = MeshCacheReads::default();
        cache.record(false);
        let monitor_open = cache.totals();
        cache.record(true);
        let log_boundary = cache.totals();
        // The monitor can skip snapshots during pause while the log is read.
        cache.record(false);
        cache.record(true);
        let resumed = cache.totals();
        assert_eq!(mesh_cache_delta(monitor_open, resumed), [2, 1]);
        assert_eq!(mesh_cache_delta(log_boundary, resumed), [1, 1]);
    }

    #[test]
    fn the_memory_line_splits_the_gpu_by_kind() {
        let sample = PeriodSample {
            process: Some(ProcessMemory {
                working_set: 2048 << 20,
                peak_working_set: 3072 << 20,
                private: 2560 << 20,
                page_faults: 5000,
            }),
            mesh_files: Some(crate::scene::meshes::HeldBytes {
                meshes: 4000,
                bytes: 600 << 20,
                unused: 200 << 20,
            }),
            gpu: GpuMemory {
                video: Some(aurora_render::vram::VideoMemory {
                    budget: 7000 << 20,
                    usage: 4000 << 20,
                    allocated: 3500 << 20,
                    shared_budget: 0,
                    passing: 0,
                }),
                textures: 1200,
                texture_bytes: 1500 << 20,
                pages: 40,
                page_bytes: 2000 << 20,
                geometry_bytes: 500 << 20,
                geometry_used: 300 << 20,
                texture_target: 2500 << 20,
                pressure: 1,
            },
            ..PeriodSample::default()
        };
        let before = Before {
            page_faults: 1000,
            ..Before::default()
        };
        assert_eq!(
            memory_line(&sample, &before, 10.0),
            "process working_set=2048 peak=3072 private=2560 page_faults/s=400 \
             | mesh_files=4000 mesh_files_mb=600 unused_mb=200 | gpu budget=7000 usage=4000 allocated=3500 other=1000 \
             | textures=1200 texture_mb=1500 pages=40 pages_mb=2000 texture_target_mb=2500 pressure=1 | geometry_mb=500 geometry_used_mb=300"
        );
        assert_eq!(
            memory_line(&PeriodSample::default(), &Before::default(), 10.0),
            "process - | mesh_files=- | gpu budget=- | textures=0 texture_mb=0 pages=0 pages_mb=0 texture_target_mb=0 pressure=0 | geometry_mb=0 geometry_used_mb=0"
        );
    }
}
