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
//!
//! A batch run inside [`checked`] catches each pipeline's own errors and
//! names the pipelines refused: the lean scene pipelines (Metal) are made
//! that way, so that a shader the driver's compiler fails on leaves the full
//! shader drawing instead of a black window. On M3 and later Apple GPUs a
//! crash of the compiler (`MTLCompilerService`, #4945) fails every pipeline
//! compiling beside it (`XPC_ERROR_CONNECTION_INTERRUPTED`), so a parallel
//! run names the victims too: a `serial` one makes them one after another,
//! and names the ones at fault. [`ResolveOr`] then takes another pipeline
//! (the full shader's) in the place of each one refused.

use super::{PipeDesc, make_pipeline_folded};
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// At most this many workers: drivers compile in parallel, but each
/// compile holds memory of its own.
const MAX_WORKERS: usize = 12;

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

    /// Only call on a dedicated compiler thread. On Windows the workers of
    /// the scene, its saves and its writes, below normal, go before us.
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
        )
    }
}

impl Job<'_> {
    /// [`Job::make`], and whether wgpu refused it (an internal error: the
    /// driver's compiler failed; or a validation error): its label then
    /// noted in `check`. `make_pipeline` catches the error in scopes of its
    /// own and says it in the log; it counts it for this thread, read here
    /// (the job is made on the thread that checks it).
    fn make_checked(&self, device: &wgpu::Device, check: &Check) -> (wgpu::RenderPipeline, bool) {
        let before = super::pipelines_failed_here();
        let made = self.make(device);
        let failed = super::pipelines_failed_here() != before;
        let tested = crate::scene_variant::refused_for_test(&self.desc.label);
        if tested {
            log::error!("pipeline '{}' refused: AURORA_SCENE_VARIANT=refuse", self.desc.label);
        }
        let refused = failed || tested;
        if refused && let Ok(mut labels) = check.refused.lock() {
            labels.push(self.desc.label.clone());
        }
        (made, refused)
    }
}

/// The batches run inside [`checked`] on this thread.
struct Check {
    serial: bool,
    refused: Mutex<Vec<String>>,
}

thread_local! {
    static CHECK: RefCell<Option<Arc<Check>>> = const { RefCell::new(None) };
}

/// Runs `make` and gives back the labels of the pipelines its batches made
/// that wgpu refused, none when every one was made. `serial`: one after
/// another on this thread, so that a compiler crash fails only the pipeline
/// that caused it.
pub(super) fn checked<T>(serial: bool, make: impl FnOnce() -> T) -> (T, Vec<String>) {
    let check = Arc::new(Check {
        serial,
        refused: Mutex::new(Vec::new()),
    });
    let outer = CHECK.with(|c| c.replace(Some(check.clone())));
    let made = make();
    CHECK.with(|c| *c.borrow_mut() = outer);
    let refused = check.refused.lock().map(|r| r.clone()).unwrap_or_default();
    (made, refused)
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
        let started = Instant::now();
        let made: Vec<OnceLock<(wgpu::RenderPipeline, bool)>> = jobs.iter().map(|_| OnceLock::new()).collect();
        let check = CHECK.with(|c| c.borrow().clone());
        let make = |job: &Job<'_>| match &check {
            Some(check) => job.make_checked(device, check),
            None => (job.make(device), false),
        };
        let available = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        // (a serial check makes every one on this thread, below)
        let workers = if check.as_ref().is_some_and(|c| c.serial) {
            0
        } else {
            schedule.workers(available).min(jobs.len())
        };
        let parent = crate::gpu_alloc::enclosing();
        // the workers take this thread's cache, its scope's on a renderer's
        // pipeline worker (pipeline_cache::enter)
        let cache = crate::pipeline_cache::capture(device);
        let order = order(&jobs.iter().map(Job::key).collect::<Vec<_>>());
        let next = AtomicUsize::new(0);
        let mut ran = 0;
        std::thread::scope(|s| {
            for n in 0..workers {
                let (jobs, made, order, next, parent, make, cache) = (&jobs, &made, &order, &next, parent.as_deref(), &make, &cache);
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
                                let _ = slot.set(make(job));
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
                let _ = slot.set(make(job));
            }
        }
        log::info!(
            "pipelines: {} made on {ran} threads in {:.0} ms",
            jobs.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        let (made, refused) = made
            .into_iter()
            .map(|m| m.into_inner().map_or((None, false), |(p, r)| (Some(p), r)))
            .unzip();
        Some(Done { made, refused })
    }
}

/// What a batch made, each taken once by its slot, and which of them wgpu
/// refused (in a [`checked`] run).
pub(super) struct Done {
    made: Vec<Option<wgpu::RenderPipeline>>,
    refused: Vec<bool>,
}

/// A slot, or a value holding slots, turned into what the batch made.
pub(super) trait Resolve {
    type Out;
    fn resolve(self, done: &mut Done) -> Self::Out;
}

impl Resolve for Slot {
    type Out = wgpu::RenderPipeline;
    fn resolve(self, done: &mut Done) -> wgpu::RenderPipeline {
        done.made[self.0].take().expect("a batch's slot is taken once, after its run")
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

/// [`Resolve`], with `instead` (of the same shape) taken in the place of
/// each pipeline wgpu refused in a [`checked`] run: the lean scene
/// pipelines a compiler fails on are drawn with the full shader's, which
/// differ from them in their override constants only.
pub(super) trait ResolveOr: Resolve {
    fn resolve_or(self, done: &mut Done, instead: &Self::Out) -> Self::Out;
}

impl ResolveOr for Slot {
    fn resolve_or(self, done: &mut Done, instead: &wgpu::RenderPipeline) -> wgpu::RenderPipeline {
        let refused = done.refused.get(self.0).copied().unwrap_or(false);
        let made = self.resolve(done);
        if refused { instead.clone() } else { made }
    }
}

impl<T: ResolveOr, const N: usize> ResolveOr for [T; N] {
    fn resolve_or(self, done: &mut Done, instead: &[T::Out; N]) -> Self::Out {
        let mut n = 0;
        self.map(|t| {
            let out = t.resolve_or(done, &instead[n]);
            n += 1;
            out
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Vb, make_pipeline};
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

    fn plain(label: &str, fs: &'static str) -> PipeDesc<'static> {
        PipeDesc {
            label: Box::leak(label.to_owned().into_boxed_str()),
            vs: "vs",
            fs: Some(fs),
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
        }
    }

    #[test]
    fn a_checked_batch_names_the_pipelines_refused_and_only_them() {
        let _guard = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("batch check"),
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
                 @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }"
                    .into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor::default());
        for serial in [false, true] {
            let (made, refused) = checked(serial, || {
                let batch = Batch::default();
                let slots = [
                    batch.add(&module, &layout, plain("good 1", "fs")),
                    // an entry point the module does not have: refused
                    batch.add(&module, &layout, plain("bad", "fs_missing")),
                    batch.add(&module, &layout, plain("good 2", "fs")),
                ];
                let mut done = batch.run(&device);
                slots.resolve(&mut done)
            });
            assert_eq!(made.len(), 3);
            assert_eq!(refused, vec!["bad".to_owned()], "serial: {serial}");
        }
        // made one at a time, a refused one takes the pipeline given at its
        // own place, in nested arrays too (as the lean set's [variant][pipe]),
        // and only it (`ResolveOr`)
        let instead: [[wgpu::RenderPipeline; 2]; 2] =
            [0, 1].map(|i| [0, 1].map(|j| make_pipeline(&device, &module, &layout, plain(&format!("instead {i}{j}"), "fs"))));
        let (made, refused) = checked(true, || {
            let batch = Batch::default();
            let slots = [
                [
                    batch.add(&module, &layout, plain("good 00", "fs")),
                    batch.add(&module, &layout, plain("bad 01", "fs_missing")),
                ],
                [
                    batch.add(&module, &layout, plain("bad 10", "fs_missing")),
                    batch.add(&module, &layout, plain("good 11", "fs")),
                ],
            ];
            let mut done = batch.run(&device);
            slots.resolve_or(&mut done, &instead)
        });
        assert_eq!(refused, vec!["bad 01".to_owned(), "bad 10".to_owned()]);
        assert!(made[0][1] == instead[0][1] && made[1][0] == instead[1][0]);
        let others = instead.iter().flatten().collect::<Vec<_>>();
        assert!(!others.contains(&&made[0][0]) && !others.contains(&&made[1][1]));
        // outside a check, a batch notes nothing (and leaves no check behind)
        let (_, refused) = checked(false, || ());
        assert!(refused.is_empty());
        assert!(CHECK.with(|c| c.borrow().is_none()));
    }
}
