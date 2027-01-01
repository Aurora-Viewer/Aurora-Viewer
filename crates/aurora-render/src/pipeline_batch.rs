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
use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

/// At most this many workers: drivers compile in parallel, but each
/// compile holds memory of its own.
const MAX_WORKERS: usize = 12;

/// The initial set holds up the first frame. Later sets can compile
/// alongside scene downloads, decoding and geometry builds. A settings
/// build is useful only as long as its receiver still wants it, and so is
/// the second camera's: its window shows nothing until then, so it is not
/// left for the time other programs leave over.
#[derive(Clone, Copy)]
pub(super) enum Schedule<'a> {
    Immediate,
    Background,
    Settings(&'a std::sync::Weak<()>),
    SecondCamera(&'a std::sync::Weak<()>),
}

impl Schedule<'_> {
    pub(super) fn cancelled(self) -> bool {
        matches!(self, Self::Settings(ticket) | Self::SecondCamera(ticket) if ticket.strong_count()==0)
    }

    fn workers(self, available: usize) -> usize {
        let n = match self {
            Self::Immediate => available,
            _ => available.div_ceil(2),
        };
        n.clamp(1, MAX_WORKERS)
    }

    /// Below every other work of the PC (Windows). The frames' threads go
    /// before those at normal priority too (frame_priority.rs).
    #[cfg(any(windows, test))]
    fn last(self) -> bool {
        matches!(self, Self::Background | Self::Settings(_))
    }

    /// Only call on a dedicated compiler thread, for as long as what it
    /// returns lives. On Windows the workers of the scene, its saves and its
    /// writes, below normal, go before us.
    #[must_use = "the thread is back at normal priority when this is dropped"]
    pub(super) fn set_priority(self) -> Lowered {
        #[cfg(windows)]
        if self.last() {
            use windows_sys::Win32::System::Threading::THREAD_PRIORITY_LOWEST;
            priority(THREAD_PRIORITY_LOWEST);
        }
        Lowered
    }
}

/// A compiler thread at its [`Schedule`]'s priority. Dropped before the thread
/// ends, which then ends at normal priority: Windows holds a lock of the whole
/// process while a thread ends, that every other one needs to start or to end.
/// With the processor full, a frame that started or ended a thread was seen to
/// wait more than two seconds, until such a compile was over: 5 times in 251
/// openings of the second camera, 2 in 1366 since its threads end like this.
pub(super) struct Lowered;

impl Drop for Lowered {
    fn drop(&mut self) {
        #[cfg(windows)]
        priority(windows_sys::Win32::System::Threading::THREAD_PRIORITY_NORMAL);
    }
}

#[cfg(windows)]
fn priority(wanted: i32) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    // SAFETY: the pseudo-handle for this thread is always valid.
    // A refused request only leaves its priority unchanged.
    unsafe {
        SetThreadPriority(GetCurrentThread(), wanted);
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

/// A failed optimization may fall back to a different pipeline in the
/// same batch. Its caller must handle the absence of the optimized one.
pub(super) struct OptionalSlot(Slot);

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
    /// Distinguish failures of a material variant from the original pipeline.
    pub(super) fn with_label(&self, label: &str) -> Self {
        Self {
            label: label.to_owned(),
            ..self.clone()
        }
    }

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
    /// every device refuses (`AURORA_PIPELINE_FOLD_BREAK`, pipeline_fold.rs,
    /// and [`Batch::break_for_test`]).
    pub(super) fn without_fragment_entry(&self) -> Self {
        Self {
            fs: Some("fs_absent_for_a_test".to_owned()),
            ..self.clone()
        }
    }
}

struct Job<'a> {
    module: &'a wgpu::ShaderModule,
    optional: bool,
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

    fn make(&self, device: &wgpu::Device) -> Option<wgpu::RenderPipeline> {
        let d = &self.desc;
        fn borrowed(c: &[(String, f64)]) -> Vec<(&str, f64)> {
            c.iter().map(|(k, v)| (k.as_str(), *v)).collect()
        }
        let constants = borrowed(&d.constants);
        let make = || {
            make_pipeline_folded(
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
                self.optional,
            )
        };
        if !self.optional {
            return Some(make());
        }
        let (pipeline, error) = crate::gpu_alloc::scoped_error(device, make);
        if let Some(error) = error {
            log::warn!("pipeline '{}': using the regular shader ({error})", d.label);
            return None;
        }
        Some(pipeline)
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
            optional: false,
            fragment: None,
            layout,
            desc: Owned::new(d),
        });
        Slot(jobs.len() - 1)
    }

    pub(super) fn add_optional(&self, module: &'a wgpu::ShaderModule, layout: &'a wgpu::PipelineLayout, d: PipeDesc<'_>) -> OptionalSlot {
        let slot = self.add(module, layout, d);
        self.jobs.borrow_mut()[slot.0].optional = true;
        OptionalSlot(slot)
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
            optional: false,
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

    /// Debug: `AURORA_PIPELINES_BREAK=<from>[-<to>]` has the device refuse the
    /// opaque pipeline of those sets of the scene's, counted from the start's
    /// (docs/TESTING.md): on any PC, what a Mac whose compiler fails meets.
    pub(super) fn break_for_test(&self) {
        static AT: OnceLock<Option<std::ops::RangeInclusive<u64>>> = OnceLock::new();
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let Some(at) = AT.get_or_init(|| crate::dlss::fg_fail_range(&std::env::var("AURORA_PIPELINES_BREAK").ok()?)) else {
            return;
        };
        let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        if at.contains(&n) {
            log::warn!("AURORA_PIPELINES_BREAK: set {n} of the scene's pipelines made with one to be refused");
            self.break_pipeline("opaque");
        }
    }

    /// The pipeline `label` made so that every device refuses it.
    fn break_pipeline(&self, label: &str) {
        for job in self.jobs.borrow_mut().iter_mut().filter(|j| j.desc.label == label) {
            job.desc = job.desc.without_fragment_entry();
        }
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
        let started = Instant::now();
        let made: Vec<OnceLock<Option<wgpu::RenderPipeline>>> = jobs.iter().map(|_| OnceLock::new()).collect();
        let available = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        let workers = schedule.workers(available).min(jobs.len());
        let parent = crate::gpu_alloc::enclosing();
        // the workers take this thread's cache, its scope's on a renderer's
        // pipeline worker (pipeline_cache::enter)
        let cache = crate::pipeline_cache::capture(device);
        let mut order = order(&jobs.iter().map(Job::key).collect::<Vec<_>>());
        if cfg!(target_os = "macos") {
            // A Metal compiler crash also fails concurrent jobs. Leave the
            // optional shaders for this thread after the required ones.
            order.retain(|&i| !jobs[i].optional);
        }
        let next = AtomicUsize::new(0);
        let mut ran = 0;
        std::thread::scope(|s| {
            for n in 0..workers {
                let (jobs, made, order, next, parent, cache) = (&jobs, &made, &order, &next, parent.as_deref(), &cache);
                let spawned = std::thread::Builder::new()
                    .name(format!("aurora-pipelines-{n}"))
                    .spawn_scoped(s, move || {
                        let _lowered = schedule.set_priority();
                        let _cache = crate::pipeline_cache::enter(cache);
                        crate::gpu_alloc::on_worker(device, parent, || {
                            while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                                if schedule.cancelled() {
                                    break;
                                }
                                let (job, slot) = (&jobs[i], &made[i]);
                                let _ = slot.set(job.make(device));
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
        // Finish jobs held back on Metal, or all jobs if no worker started.
        for (job, slot) in jobs.iter().zip(&made) {
            if slot.get().is_none() {
                if schedule.cancelled() {
                    return None;
                }
                let _ = slot.set(job.make(device));
            }
        }
        log::info!(
            "pipelines: {} made on {ran} threads in {:.0} ms",
            jobs.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        Some(Done(
            made.into_iter().map(|slot| slot.into_inner().expect("all jobs ran")).collect(),
        ))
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

impl Resolve for OptionalSlot {
    type Out = Option<wgpu::RenderPipeline>;
    fn resolve(self, done: &mut Done) -> Self::Out {
        let Slot(index) = self.0;
        done.0[index].take()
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

    /// The second camera's window waits for its set: given up with it, on
    /// half of the processor, and not after every other work of the PC.
    #[test]
    fn the_second_cameras_set_is_not_compiled_last() {
        let window = std::sync::Arc::new(());
        let waiting = std::sync::Arc::downgrade(&window);
        let schedule = Schedule::SecondCamera(&waiting);
        assert!(!schedule.last() && Schedule::Settings(&waiting).last() && Schedule::Background.last());
        assert_eq!(schedule.workers(12), 6);
        assert!(!schedule.cancelled());
        drop(window);
        assert!(schedule.cancelled());
    }

    #[cfg(windows)]
    #[test]
    fn a_thread_that_compiles_last_ends_at_normal_priority() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL};
        std::thread::spawn(|| {
            // SAFETY: the calling thread's own pseudo-handle.
            let now = || unsafe { GetThreadPriority(GetCurrentThread()) };
            let lowered = Schedule::Background.set_priority();
            assert_eq!(now(), THREAD_PRIORITY_LOWEST);
            drop(lowered);
            assert_eq!(now(), THREAD_PRIORITY_NORMAL);
        })
        .join()
        .expect("thread");
    }

    #[test]
    fn rejecting_an_optional_pipeline_preserves_the_regular_batch_on_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("optional pipeline test"),
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs() -> @builtin(position) vec4f { return vec4f(0.0,0.0,0.0,1.0); }
                 @fragment fn fs() -> @location(0) vec4f { return vec4f(1.0); }"
                    .into(),
            ),
        });
        let layout = device.create_pipeline_layout(&Default::default());
        let d = PipeDesc {
            label: "regular",
            vs: "vs",
            fs: Some("fs"),
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            a2c: false,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            gbuf: None,
            albedo: false,
            range: None,
            depth_format: None,
            depth_bias: Default::default(),
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        let batch = Batch::default();
        let regular = batch.add(&module, &layout, d);
        let missing = batch.add_optional(
            &module,
            &layout,
            PipeDesc {
                label: "bad",
                fs: Some("absent"),
                ..d
            },
        );
        let fast = batch.add_optional(&module, &layout, d);
        let (mut done, error) = crate::gpu_alloc::scoped_error(&device, || batch.run(&device));
        assert!(error.is_none(), "regular batch failed: {error:?}");
        let _regular = regular.resolve(&mut done);
        assert!(missing.resolve(&mut done).is_none());
        assert!(fast.resolve(&mut done).is_some());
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
