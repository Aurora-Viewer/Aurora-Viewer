//! The scene's pipelines compiled together on worker threads
//! (`Backend::make_pipelines`). A first start, or that of a build whose
//! shaders all changed, finds no pipeline of its own in the cache
//! (`pipeline_cache.rs`): one after another on the making thread, the driver
//! took 11 s for them on a fast PC, and over the 90 s an update's helper
//! waits for the first frame on slower ones, which then rolled the update
//! back. Drivers compile pipelines on several threads at once.
//!
//! Each `pipe` of the scene set is added to a [`Batch`], which gives back a
//! [`Slot`]; the batch is then run, and every slot taken from what it made
//! ([`Resolve`]). Every worker keeps the error scopes of the making thread's
//! [`crate::gpu_alloc::scoped_apart`] (`gpu_alloc::on_worker`): a pipeline
//! refused at the start still makes the renderer again.

use super::{PipeDesc, make_pipeline_folded};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Pipelines made since the last drain, for the profile timeline:
/// (when the make started, when it finished, its label, worker slot).
/// Collected only while the viewer asks (a recording is active), so
/// compiles from before one never enter it; drained every frame
/// regardless, and capped so a viewer that never asks cannot grow it.
static COMPILES: Mutex<Vec<(Instant, Instant, String, u32)>> = Mutex::new(Vec::new());
static COLLECT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether pipeline makes are noted for the profile timeline (the
/// viewer sets this with its recording state).
pub fn set_compile_collect(on: bool) {
    COLLECT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the viewer is recording (the same flag [`set_compile_collect`]
/// sets): the gate for the other recording-only timers in this crate
/// (the staging sink's write times, a direct make's span), which the
/// launch-only `AURORA_PROFILE` log flag must not decide — a recording
/// switched on in the viewer (`P7`) has that flag off.
pub(crate) fn collecting() -> bool {
    COLLECT.load(std::sync::atomic::Ordering::Relaxed)
}

fn note_compile(started: Instant, ended: Instant, label: &str, worker: u32) {
    if !COLLECT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut compiles = COMPILES.lock().unwrap_or_else(|e| e.into_inner());
    if compiles.len() > 16_384 {
        compiles.drain(..8_192);
    }
    compiles.push((started, ended, label.to_owned(), worker));
}

/// Every compile noted since the last drain: (when its make started,
/// when it finished, its label, worker slot; `u32::MAX` on the making
/// thread). The viewer drains this each frame for the profile timeline.
pub fn drain_compiles() -> Vec<(Instant, Instant, String, u32)> {
    std::mem::take(&mut COMPILES.lock().unwrap_or_else(|e| e.into_inner()))
}

thread_local! {
    /// This thread is inside a batch job's make (which notes its
    /// compile itself): a direct make must not note twice.
    static IN_BATCH: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is making a batch job's pipeline.
pub(super) fn in_batch() -> bool {
    IN_BATCH.with(Cell::get)
}

/// The next direct-compile lane index, handed out per producing
/// thread (see [`note_direct_compile`]).
static NEXT_DIRECT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

thread_local! {
    /// This thread's direct-compile index (`u32::MAX` until its first
    /// direct make).
    static DIRECT_ID: Cell<u32> = const { Cell::new(u32::MAX) };
}

/// Worker slot base for a direct make's producing thread: past every
/// batch lane, so the two never map to one track (the exporter knows
/// the same base).
const DIRECT_WORKER_BASE: u32 = 1_000_000;

/// Note a pipeline made outside the batch (a feature's, made lazily
/// on the thread that first draws with it): its make takes the
/// producing thread's own compile lane when the viewer is recording,
/// so a stall it causes inside a frame is visible as a compile span
/// and two producing threads (the render thread rebuilding on a
/// resize, the main thread reloading shaders) never cross on one
/// lane. The lane index is `DIRECT_WORKER_BASE +` a per-thread counter
/// encoded in the worker slot (the exporter maps it to its own track
/// ids).
pub(super) fn note_direct_compile(started: Instant, label: &str) {
    if in_batch() {
        return;
    }
    let worker = DIRECT_ID.with(|id| {
        let known = id.get();
        if known != u32::MAX {
            known
        } else {
            let fresh = NEXT_DIRECT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            id.set(fresh);
            fresh
        }
    });
    note_compile(started, Instant::now(), label, DIRECT_WORKER_BASE + worker);
}

/// Instant marks of render-thread events worth a place in the
/// trace (a texture page given back, the staging pool growing):
/// (when, label). Collected and drained like [`COMPILES`].
static MARKERS: Mutex<Vec<(Instant, String)>> = Mutex::new(Vec::new());

/// Note such a mark (only while the viewer is recording).
pub(crate) fn note_marker(label: String) {
    if !COLLECT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut markers = MARKERS.lock().unwrap_or_else(|e| e.into_inner());
    if markers.len() > 4096 {
        markers.drain(..2048);
    }
    markers.push((Instant::now(), label));
}

/// Every mark noted since the last drain. The viewer drains this
/// each frame for the profile timeline.
pub fn drain_markers() -> Vec<(Instant, String)> {
    std::mem::take(&mut MARKERS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// At most this many workers: drivers compile in parallel, but each
/// compile holds memory of its own.
const MAX_WORKERS: usize = 12;

/// Worker slots recorded per batch: the workers and the making-thread
/// fallback slot (`MAIN_SLOT`), each batch in its own range so two
/// batches compiling at once never share a lane.
const LANES_PER_BATCH: u32 = 16;
const MAIN_SLOT: u32 = MAX_WORKERS as u32;
static NEXT_BATCH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The initial set holds up the first frame. Later sets can compile
/// alongside scene downloads, decoding and geometry builds. A settings
/// build is useful only as long as its receiver still wants it.
#[derive(Clone, Copy)]
pub(super) enum Schedule<'a> {
    Immediate,
    Background,
    Settings(&'a std::sync::Weak<()>),
}

impl Schedule<'_> {
    pub(super) fn cancelled(self) -> bool {
        matches!(self, Self::Settings(ticket) if ticket.strong_count()==0)
    }

    fn workers(self, available: usize) -> usize {
        let n = match self {
            Self::Immediate => available,
            _ => available.div_ceil(2),
        };
        n.clamp(1, MAX_WORKERS)
    }

    /// Only call on a dedicated compiler thread. On Windows the scene
    /// workers already run below normal, so let them run before us.
    pub(super) fn set_priority(self) {
        #[cfg(windows)]
        if !matches!(self, Self::Immediate) {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
            // SAFETY: the pseudo-handle for this thread is always valid.
            // A refused request only leaves its priority unchanged.
            unsafe {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
        }
    }
}

/// The order the workers take pipelines in, from what each is compiled from
/// (`keys`): the first of every key, then the seconds, and so on. Two of
/// the same shaders side by side (a face's and its two-sided one) kept two
/// workers for one's work: the driver makes the second wait for the first.
fn order<K: PartialEq>(keys: &[K]) -> Vec<usize> {
    let repeat = |i: &usize| keys[..*i].iter().filter(|k| **k == keys[*i]).count();
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by_cached_key(repeat);
    order
}

/// A pipeline the batch will make.
pub(super) struct Slot(usize);

/// A [`PipeDesc`] whose texts outlive the closure that wrote it.
#[derive(Clone)]
pub(super) struct Owned {
    label: String,
    vs: String,
    fs: Option<String>,
    constants: Vec<(String, f64)>,
    /// More constants for the fragment stage alone (pipeline_fold.rs).
    fold: Vec<(String, f64)>,
    /// The rest of the description (its texts left empty).
    rest: PipeDesc<'static>,
}

impl Owned {
    pub(super) fn new(d: PipeDesc<'_>) -> Self {
        Self {
            label: d.label.to_owned(),
            vs: d.vs.to_owned(),
            fs: d.fs.map(str::to_owned),
            constants: d.constants.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
            fold: Vec::new(),
            rest: PipeDesc {
                label: "",
                vs: "",
                fs: None,
                constants: &[],
                ..d
            },
        }
    }

    /// Reuse a colour pass for a target with its own samples and blending.
    pub(super) fn with_target(&self, samples: u32, blend: wgpu::BlendState) -> Self {
        let mut target = self.clone();
        target.rest.samples = samples;
        target.rest.blend = Some(blend);
        target
    }

    /// This description with a fragment entry point no module has, which
    /// every device refuses (`AURORA_PIPELINE_FOLD_BREAK`, pipeline_fold.rs).
    pub(super) fn without_fragment_entry(&self) -> Self {
        Self {
            fs: Some("fs_absent_for_a_test".to_owned()),
            ..self.clone()
        }
    }
}

struct Job<'a> {
    module: &'a wgpu::ShaderModule,
    /// The fragment stage's module where it is not `module`
    /// ([`Batch::add_folded`]).
    fragment: Option<&'a wgpu::ShaderModule>,
    layout: &'a wgpu::PipelineLayout,
    desc: Owned,
}

impl Job<'_> {
    /// What its shaders are compiled from ([`order`]).
    fn key(&self) -> impl PartialEq + '_ {
        let d = &self.desc;
        (
            std::ptr::from_ref(self.module),
            self.fragment.map(std::ptr::from_ref),
            &d.vs,
            &d.fs,
            &d.constants,
            &d.fold,
        )
    }

    fn make(&self, device: &wgpu::Device) -> wgpu::RenderPipeline {
        let d = &self.desc;
        fn borrowed(c: &[(String, f64)]) -> Vec<(&str, f64)> {
            c.iter().map(|(k, v)| (k.as_str(), *v)).collect()
        }
        let constants = borrowed(&d.constants);
        let was = IN_BATCH.with(|c| c.replace(true));
        let made = make_pipeline_folded(
            device,
            self.module,
            self.fragment,
            self.layout,
            PipeDesc {
                label: &d.label,
                vs: &d.vs,
                fs: d.fs.as_deref(),
                constants: &constants,
                ..d.rest
            },
            &borrowed(&d.fold),
        );
        IN_BATCH.with(|c| c.set(was));
        made
    }
}

/// Pipelines to make together.
#[derive(Default)]
pub(super) struct Batch<'a> {
    jobs: RefCell<Vec<Job<'a>>>,
}

impl<'a> Batch<'a> {
    pub(super) fn add(&self, module: &'a wgpu::ShaderModule, layout: &'a wgpu::PipelineLayout, d: PipeDesc<'_>) -> Slot {
        let mut jobs = self.jobs.borrow_mut();
        jobs.push(Job {
            module,
            fragment: None,
            layout,
            desc: Owned::new(d),
        });
        Slot(jobs.len() - 1)
    }

    /// A pipeline already described, made again with `fold` as constants of
    /// its fragment stage (pipeline_fold.rs). `fragment`: that stage's
    /// module when it has one made for these very constants
    /// (`shader_prune::folded_module`), `module` otherwise.
    pub(super) fn add_folded(
        &self,
        module: &'a wgpu::ShaderModule,
        fragment: Option<&'a wgpu::ShaderModule>,
        layout: &'a wgpu::PipelineLayout,
        desc: &Owned,
        fold: &[(&str, f64)],
    ) -> Slot {
        let mut jobs = self.jobs.borrow_mut();
        jobs.push(Job {
            module,
            fragment,
            layout,
            desc: Owned {
                // (named apart from the generic one: pipeline_fold.rs
                // `note_gpu_error`)
                label: super::pipeline_fold::folded_label(&desc.label),
                fold: fold.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
                ..desc.clone()
            },
        });
        Slot(jobs.len() - 1)
    }

    /// A background fold has no settings receiver that can withdraw it.
    pub(super) fn run(self, device: &wgpu::Device) -> Done {
        self.compile(device, Schedule::Background).expect("a fold cannot be cancelled")
    }

    /// Leave driver calls in progress alone. Once the receiver goes
    /// away, stop taking jobs and never resolve a partial set.
    pub(super) fn compile(self, device: &wgpu::Device, schedule: Schedule<'_>) -> Option<Done> {
        if schedule.cancelled() {
            return None;
        }
        let jobs = self.jobs.into_inner();
        let batch = NEXT_BATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let lane = |slot: u32| batch * LANES_PER_BATCH + slot;
        let started = Instant::now();
        let made: Vec<OnceLock<wgpu::RenderPipeline>> = jobs.iter().map(|_| OnceLock::new()).collect();
        let available = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        let workers = schedule.workers(available).min(jobs.len());
        let parent = crate::gpu_alloc::enclosing();
        // the workers take this thread's cache, its scope's on a renderer's
        // pipeline worker (pipeline_cache::enter)
        let cache = crate::pipeline_cache::capture(device);
        let order = order(&jobs.iter().map(Job::key).collect::<Vec<_>>());
        let next = AtomicUsize::new(0);
        let mut ran = 0;
        std::thread::scope(|s| {
            for n in 0..workers {
                let (jobs, made, order, next, parent, cache) = (&jobs, &made, &order, &next, parent.as_deref(), &cache);
                let spawned = std::thread::Builder::new()
                    .name(format!("aurora-pipelines-{n}"))
                    .spawn_scoped(s, move || {
                        schedule.set_priority();
                        let _cache = crate::pipeline_cache::enter(cache);
                        crate::gpu_alloc::on_worker(device, parent, || {
                            while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                                if schedule.cancelled() {
                                    break;
                                }
                                let (job, slot) = (&jobs[i], &made[i]);
                                let started = Instant::now();
                                let pipeline = job.make(device);
                                note_compile(started, Instant::now(), &job.desc.label, lane(n as u32));
                                let _ = slot.set(pipeline);
                            }
                        });
                    });
                match spawned {
                    Ok(_) => ran += 1,
                    Err(e) => {
                        log::warn!("pipelines: cannot start worker {n}: {e}");
                        break;
                    }
                }
            }
        });
        if schedule.cancelled() {
            log::debug!(
                "pipelines: superseded after {}/{} on {ran} threads",
                made.iter().filter(|v| v.get().is_some()).count(),
                jobs.len()
            );
            return None;
        }
        // No worker could start. Finish on this thread instead.
        for (job, slot) in jobs.iter().zip(&made) {
            if slot.get().is_none() {
                if schedule.cancelled() {
                    return None;
                }
                let started = Instant::now();
                let pipeline = job.make(device);
                note_compile(started, Instant::now(), &job.desc.label, lane(MAIN_SLOT));
                let _ = slot.set(pipeline);
            }
        }
        log::info!(
            "pipelines: {} made on {ran} threads in {:.0} ms",
            jobs.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        Some(Done(made.into_iter().map(OnceLock::into_inner).collect()))
    }
}

/// What a batch made, each taken once by its slot.
pub(super) struct Done(Vec<Option<wgpu::RenderPipeline>>);

/// A slot, or a value holding slots, turned into what the batch made.
pub(super) trait Resolve {
    type Out;
    fn resolve(self, done: &mut Done) -> Self::Out;
}

impl Resolve for Slot {
    type Out = wgpu::RenderPipeline;
    fn resolve(self, done: &mut Done) -> wgpu::RenderPipeline {
        done.0[self.0].take().expect("a batch's slot is taken once, after its run")
    }
}

impl<T: Resolve, const N: usize> Resolve for [T; N] {
    type Out = [T::Out; N];
    fn resolve(self, done: &mut Done) -> Self::Out {
        self.map(|t| t.resolve(done))
    }
}

impl<T: Resolve> Resolve for Option<T> {
    type Out = Option<T::Out>;
    fn resolve(self, done: &mut Done) -> Self::Out {
        self.map(|t| t.resolve(done))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Vb;
    use super::*;

    #[test]
    fn retiring_a_settings_build_cancels_only_its_own_jobs() {
        let first = std::sync::Arc::new(());
        let next = std::sync::Arc::new(());
        let (old, new) = (std::sync::Arc::downgrade(&first), std::sync::Arc::downgrade(&next));
        let running = Schedule::Settings(&old);
        assert!(!running.cancelled());
        drop(first);
        assert!(running.cancelled());
        assert!(!Schedule::Settings(&new).cancelled());
        assert!(!Schedule::Immediate.cancelled());
        assert!(!Schedule::Background.cancelled());
    }

    #[test]
    fn concurrent_compilers_leave_room_for_scene_workers() {
        for available in 1..=64 {
            assert_eq!(Schedule::Immediate.workers(available), available.min(MAX_WORKERS));
            assert_eq!(Schedule::Background.workers(available), available.div_ceil(2).min(MAX_WORKERS));
        }
    }

    #[test]
    fn a_description_keeps_its_texts_and_constants_once_owned() {
        // the constants of a closure's temporary, as `blend_pipe` writes them
        let owned = {
            let early = true;
            let constants = [("BLEND_EARLY_DISCARD", if early { 1.0 } else { 0.0 }), ("WATER_CLIP", 2.0)];
            Owned::new(PipeDesc {
                label: "blend",
                vs: "vs_main",
                fs: Some("fs_blend"),
                vb: Vb::Mesh,
                cull: Some(wgpu::Face::Back),
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::GreaterEqual,
                a2c: false,
                samples: 4,
                format: Some(wgpu::TextureFormat::Rgba16Float),
                gbuf: Some(wgpu::TextureFormat::Rgba16Unorm),
                albedo: false,
                range: None,
                depth_format: Some(wgpu::TextureFormat::Depth32Float),
                depth_bias: Default::default(),
                constants: &constants,
                polygon_line: false,
                unclipped_depth: true,
            })
        };
        assert_eq!(owned.label, "blend");
        assert_eq!(owned.vs, "vs_main");
        assert_eq!(owned.fs.as_deref(), Some("fs_blend"));
        assert_eq!(
            owned.constants,
            vec![("BLEND_EARLY_DISCARD".to_owned(), 1.0), ("WATER_CLIP".to_owned(), 2.0)]
        );
        // the rest as written
        assert_eq!(owned.rest.samples, 4);
        assert_eq!(owned.rest.gbuf, Some(wgpu::TextureFormat::Rgba16Unorm));
        assert!(owned.rest.unclipped_depth && !owned.rest.depth_write);
        assert_eq!(owned.rest.cull, Some(wgpu::Face::Back));
        assert_eq!(owned.rest.format, Some(wgpu::TextureFormat::Rgba16Float));
        // (no constant of the fragment stage alone unless folded)
        assert!(owned.fold.is_empty());
    }

    #[test]
    fn a_pipeline_of_the_same_shaders_waits_for_the_others() {
        // two pipelines of the same shaders side by side are one worker's
        // work and another's wait
        assert_eq!(order(&["opaque", "opaque", "mask", "mask", "blend"]), [0, 2, 4, 1, 3]);
        // a third is after the second ones
        assert_eq!(order(&[1, 1, 1, 2, 2]), [0, 3, 1, 4, 2]);
        // nothing left out, nothing moved without a reason
        assert_eq!(order(&[3, 1, 2]), [0, 1, 2]);
        assert!(order::<u8>(&[]).is_empty());
    }
}
