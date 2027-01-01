//! Frame generation's presentation: how the generated frames reach the
//! screen between the real ones.
//!
//! The renderer draws each frame offscreen (`target`, three images in
//! turn). At its end the render thread composes the generated frame with
//! the interface of the real one (`shaders/frame_gen_present.wgsl`: by how
//! much the interface covers each pixel, fg_interface.rs, or else the real
//! pixel wherever it drew) into a second offscreen image and hands both
//! to the pacing thread, which copies them to the swapchain in turn:
//!
//! the generated one at once, it shows when the GPU is through the frame;
//! then, half the mean frame interval after that, the real one. Its copy is
//! queued behind whatever the render thread submitted meanwhile (the next
//! frame): how late it shows is measured (`late`), the cost of one queue
//! (on the second queue, without vertical sync only: under Fifo the copy's
//! time would count the wait for a swapchain image).
//! Under vertical sync (Fifo) each shows at the refresh after its present:
//! drawn at half the refresh rate, the two land a refresh apart, as when
//! they were presented back to back; drawn slower (the viewer's frame rate
//! limit counts the frames shown, so a limit below the refresh rate halves
//! the drawn rate), they stay half a frame apart instead of a refresh apart
//! then a gap.
//!
//! AMD's FrameInterpolationSwapChainVK (FidelityFX SDK 1.1.4) paces on a
//! thread of its own the same way, with a second graphics queue for the
//! presents and the interface. So does Aurora on Vulkan (not macOS):
//! the device is opened through wgpu-hal with two queues in its graphics
//! family (`open_with_present_queue`), wgpu keeps the first, and the pacing
//! thread copies the frames into wgpu's own swapchain images and presents
//! them on the second (`raw::RawPresent`), so that the real frame no longer
//! waits behind the next frame's work. wgpu never acquires a swapchain image
//! while the pacing thread presents; `present::SWAPCHAIN` keeps its
//! reconfigurations apart, and a swapchain the pacing thread finds out of
//! date is configured again by the render thread
//! (`present::take_main_outdated`). Without the second queue (a family with
//! one, or frame generation turned on after the start) the pacing thread
//! presents through wgpu, under the same lock.
//! `AURORA_FG_PRESENT_QUEUE=0` keeps the one queue.
//!
//! On Metal (macOS, MetalFX's frames: metalfx_fg.rs) the pacing thread has a
//! command queue of its own too (`raw::RawPresent`), as Apple's frame
//! interpolation sample does: a Metal device gives a second queue whenever
//! it is asked, so it needs nothing at the device's opening. It takes the
//! layer's drawables itself, draws the frame's image into each and presents
//! it. On wgpu's one queue the real frame's copy ran behind the next
//! frame's work: with ray tracing on an Apple M5 Pro the real frame and the
//! next generated one reached the screen together.

use bytemuck::{Pod, Zeroable};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::outside::NoImage;
use crate::pipeline_cache::CachedPipelines;

/// Offscreen images in turn: the frame being drawn, the one the pacing
/// thread holds, and one ready in between, so that the render thread does
/// not wait for the pacing thread's half-frame sleep.
const SLOTS: usize = 3;

/// How long the pacing thread waits for wgpu's queue to be through a frame
/// before letting that frame go unshown: far past any frame a GPU draws
/// without being reset by its driver.
const GPU_WAIT_LIMIT: Duration = Duration::from_secs(2);

/// How long the render thread waits for the pacing thread to give an image
/// back (`Presenter::target`): past its own longest wait.
const TARGET_WAIT_LIMIT: Duration = Duration::from_secs(3);

/// Whether the device was opened with the second queue.
static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Frame generation is on as the device opens (`set_wanted`).
static WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A device is being opened: whatever it is, it has one queue until
/// `open_with_present_queue` opens it with two (a GPU recovery with frame
/// generation off, or a VR runtime's device, has one).
pub(crate) fn device_opening() {
    OPENED.store(false, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn set_wanted(on: bool) {
    WANTED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the device opens with a second queue for the presents: frame
/// generation on at the start, or `AURORA_FG_PROTO=present`; not with
/// `AURORA_FG_PRESENT_QUEUE=0`, nor on macOS. Turned on later, frame
/// generation presents on wgpu's queue until the next start.
pub(crate) fn present_queue() -> bool {
    cfg!(not(target_os = "macos")) && (WANTED.load(std::sync::atomic::Ordering::Relaxed) || crate::frame_gen::presents()) && queue_allowed()
}

/// The presents may have a queue of their own: not with
/// `AURORA_FG_PRESENT_QUEUE=0`.
fn queue_allowed() -> bool {
    std::env::var("AURORA_FG_PRESENT_QUEUE").map_or(true, |v| v.trim() != "0")
}

/// The gaps on the screen between the frames presented, from the times
/// the display showed each (`generated`, seconds; 0 for a frame it never
/// showed): real to generated and generated to real, in ms, and the frames
/// never shown.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn screen_gaps(mut shown: Vec<(bool, f64)>) -> (Vec<f32>, Vec<f32>, usize) {
    let before = shown.len();
    shown.retain(|(_, at)| *at > 0.0);
    let dropped = before - shown.len();
    shown.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (mut real_to_gen, mut gen_to_real) = (Vec::new(), Vec::new());
    for pair in shown.windows(2) {
        let gap = ((pair[1].1 - pair[0].1) * 1000.0) as f32;
        match (pair[0].0, pair[1].0) {
            (false, true) => real_to_gen.push(gap),
            (true, false) => gen_to_real.push(gap),
            _ => {}
        }
    }
    (real_to_gen, gen_to_real, dropped)
}

/// Whether the device was opened with the second queue.
pub(crate) fn opened() -> bool {
    OPENED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The device opened through wgpu-hal with two queues in its graphics
/// family, the second for the presents; `None` where it is not asked or
/// not possible (not Vulkan, a family with one queue), the caller then
/// opening it as usual.
#[cfg(not(target_os = "macos"))]
pub(crate) fn open_with_present_queue(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor,
    fault: &crate::gpu_diagnostics::vulkan::Plan,
) -> Option<Result<(wgpu::Device, wgpu::Queue), String>> {
    use wgpu::hal;
    if !present_queue() {
        return None;
    }
    static PRIORITIES: [f32; 2] = [1.0, 1.0];
    // SAFETY: the adapter outlives this call; the handles are only read.
    let hal_adapter = unsafe { adapter.as_hal::<hal::api::Vulkan>() }?;
    let instance = hal_adapter.shared_instance().raw_instance();
    // SAFETY: the physical device belongs to this instance.
    let families = unsafe { instance.get_physical_device_queue_family_properties(hal_adapter.raw_physical_device()) };
    // (wgpu-hal opens family 0)
    let count = families.first().map_or(0, |f| f.queue_count);
    if count < 2 {
        log::info!("frame gen: the graphics family has {count} queue(s), the presents share wgpu's");
        return None;
    }
    let mut fault_feature = fault.features();
    // SAFETY: the callback only raises the first family's queue count to
    // two, which the family offers, and adds the driver's fault report
    // where it is offered (its feature outliving the call); it removes
    // nothing. A refusal is wgpu-hal's panic, taken as the error while the
    // fault report or the markers are asked for (gpu_diagnostics::refusal_as_error).
    let opened = crate::gpu_diagnostics::refusal_as_error(fault.asks(), || unsafe {
        crate::geometry_memory::open_hal(
            &hal_adapter,
            (descriptor.required_features, &descriptor.required_limits, &descriptor.memory_hints),
            fault.geometry,
            Box::new(|args| {
                let first = args.queue_create_infos[0];
                args.queue_create_infos[0] = first.queue_priorities(&PRIORITIES);
                fault.add(args.extensions, args.create_info, &mut fault_feature);
            }),
        )
    });
    drop(hal_adapter);
    let opened = match opened {
        Ok(opened) => opened,
        Err(e) => return Some(Err(e)),
    };
    // SAFETY: the device was opened from this adapter with its features.
    let device = unsafe { adapter.create_device_from_hal::<hal::api::Vulkan>(opened, descriptor) }.map_err(|e| e.to_string());
    if device.is_ok() {
        OPENED.store(true, std::sync::atomic::Ordering::Relaxed);
        log::info!("frame gen: device opened with a second queue for the presents");
    }
    Some(device)
}

#[cfg(target_os = "macos")]
pub(crate) fn open_with_present_queue(
    _adapter: &wgpu::Adapter,
    _descriptor: &wgpu::DeviceDescriptor,
    _fault: &crate::gpu_diagnostics::vulkan::Plan,
) -> Option<Result<(wgpu::Device, wgpu::Queue), String>> {
    None
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct PresentU {
    srgb_target: u32,
    pad: [u32; 3],
}

struct Job {
    frame: u64,
    slot: usize,
    generated: bool,
    /// Set once wgpu's queue is through the submit after which both images
    /// are drawn (`Queue::on_submitted_work_done`).
    submitted: Arc<DoneAt>,
    /// When the render thread handed the frame over.
    sent: Instant,
}

/// The last frame the pacing thread is through with.
type Done = Arc<(Mutex<Option<u64>>, Condvar)>;

pub(crate) struct Presenter {
    pub format: wgpu::TextureFormat,
    /// The present mode the pacing thread was made for.
    pub mode: wgpu::PresentMode,
    pub size: (u32, u32),
    real: [wgpu::Texture; SLOTS],
    real_raw: [wgpu::TextureView; SLOTS],
    composed_tex: [wgpu::Texture; SLOTS],
    composed: [wgpu::TextureView; SLOTS],
    compose: wgpu::RenderPipeline,
    /// Where the real frame's alpha holds what its interface covers
    /// (fg_interface.rs).
    compose_apart: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    jobs: Option<SyncSender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Set when the presenter goes, on a Mac (`Drop`).
    ending: Arc<std::sync::atomic::AtomicBool>,
    done: Done,
    held: Held,
    /// The waits for an image, in a row, that reached `TARGET_WAIT_LIMIT`.
    held_waits: u32,
    /// Where a frame is drawn while the pacing thread still holds its
    /// image past `TARGET_WAIT_LIMIT`; made at the first such frame.
    spare: Option<wgpu::Texture>,
    /// Frame waits for the pacing thread (ms), logged with its statistics.
    pub waited_ms: Arc<Mutex<f32>>,
    /// From a frame's hand-over to its real image's present, on average
    /// (microseconds): what frame generation adds to the input's way to the
    /// screen (`RenderStats::input_ms`).
    added_us: Arc<std::sync::atomic::AtomicU32>,
}

/// The frames the pacing thread was handed, by the image each is in, and
/// the one drawn aside.
#[derive(Default)]
struct Held {
    /// The frame each image was last handed over with.
    pending: [Option<u64>; SLOTS],
    /// The frame being drawn into the spare image: it is never handed over.
    aside: Option<u64>,
}

impl Held {
    /// The frame the pacing thread must be through before `frame` is drawn
    /// into its image.
    fn before(&self, frame: u64) -> Option<u64> {
        self.pending[(frame % SLOTS as u64) as usize]
    }

    /// `frame` is drawn aside: its image is still held.
    fn aside(&mut self, frame: u64) {
        self.aside = Some(frame);
    }

    /// Whether `frame`, drawn, is handed to the pacing thread with its
    /// image: not one drawn aside, whose image still holds an older frame.
    fn handed(&mut self, frame: u64) -> bool {
        if self.aside.take() == Some(frame) {
            return false;
        }
        self.pending[(frame % SLOTS as u64) as usize] = Some(frame);
        true
    }
}

fn image(device: &wgpu::Device, label: &str, format: wgpu::TextureFormat, size: (u32, u32)) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[format.remove_srgb_suffix()],
    });
    // the values as they are, whatever the format's encoding
    let raw = texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(format.remove_srgb_suffix()),
        ..Default::default()
    });
    (texture, raw)
}

fn pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, entry: &str, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn draw(encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, pipeline: &wgpu::RenderPipeline, group: &wgpu::BindGroup) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("frame gen present"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

fn group(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, entries: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
    let entries: Vec<_> = entries
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("frame gen present"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

impl Presenter {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lost: &crate::device_lost::DeviceLost,
        surface: Arc<wgpu::Surface<'static>>,
        config: &wgpu::SurfaceConfiguration,
    ) -> Presenter {
        let (format, size) = (config.format, (config.width, config.height));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame gen present"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/frame_gen_present.wgsl").into()),
        });
        // (not wgpu's `create_buffer_init`, which panics on a refused buffer)
        let uniform = crate::gpu_alloc::buffer_init(
            device,
            "frame gen present",
            bytemuck::bytes_of(&PresentU {
                srgb_target: u32::from(format.is_srgb()),
                pad: [0; 3],
            }),
            wgpu::BufferUsages::UNIFORM,
        );
        let reals: [_; SLOTS] = std::array::from_fn(|_| image(device, "frame gen real", format, size));
        let composed: [_; SLOTS] = std::array::from_fn(|_| image(device, "frame gen composed", format, size));
        let compose = pipeline(device, &module, "fs_gen", format);
        let compose_apart = pipeline(device, &module, "fs_apart", format);
        let plain = pipeline(device, &module, "fs_real", format);
        // the pacing thread's copies: each image's group made once
        let copy = |view: &wgpu::TextureView| {
            group(
                device,
                &plain,
                &[(0, uniform.as_entire_binding()), (1, wgpu::BindingResource::TextureView(view))],
            )
        };
        let reals_copy = std::array::from_fn(|i| copy(&reals[i].1));
        let composed_copy = std::array::from_fn(|i| copy(&composed[i].1));
        #[cfg(not(target_os = "macos"))]
        // (the copies need swapchain images that can be copied to: the
        // renderer asks for them where the surface offers it)
        let raw = (OPENED.load(std::sync::atomic::Ordering::Relaxed) && config.usage.contains(wgpu::TextureUsages::COPY_DST))
            .then(|| {
                raw::RawPresent::new(
                    device,
                    surface.clone(),
                    size,
                    config.present_mode,
                    std::array::from_fn(|i| reals[i].0.clone()),
                    std::array::from_fn(|i| composed[i].0.clone()),
                )
            })
            .flatten();
        // (Metal: a second queue of the device, asked now)
        #[cfg(target_os = "macos")]
        let raw = queue_allowed()
            .then(|| {
                raw::RawPresent::new(
                    device,
                    surface.clone(),
                    size,
                    std::array::from_fn(|i| reals[i].0.clone()),
                    std::array::from_fn(|i| composed[i].0.clone()),
                )
            })
            .flatten();
        log::info!(
            "frame gen: presents on {}",
            if raw.is_some() { "a second queue" } else { "wgpu's queue" }
        );
        let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(SLOTS);
        let done: Done = Arc::new((Mutex::new(None), Condvar::new()));
        let waited_ms = Arc::new(Mutex::new(0.0));
        let added_us = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let ending = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pacer = Pacer {
            device: device.clone(),
            queue: queue.clone(),
            surface,
            config: config.clone(),
            plain,
            reals: reals_copy,
            composed: composed_copy,
            done: done.clone(),
            interval_ms: 0.0,
            last_done: None,
            stats: Stats::default(),
            waited_ms: waited_ms.clone(),
            raw,
            added_us: added_us.clone(),
            late_ms: 0.0,
            in_flight: std::collections::VecDeque::new(),
            rate_since: Instant::now(),
            rate_counts: (0, 0),
            ending: ending.clone(),
            lost: lost.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("frame gen pacing".into())
            .spawn(move || {
                crate::render_thread::enter_render_thread();
                pacer.run(rx)
            })
            .ok();
        let real = std::array::from_fn(|i| reals[i].0.clone());
        let real_raw = std::array::from_fn(|i| reals[i].1.clone());
        let composed_tex = std::array::from_fn(|i| composed[i].0.clone());
        let composed_views = std::array::from_fn(|i| composed[i].1.clone());
        Presenter {
            format,
            mode: config.present_mode,
            size,
            real,
            real_raw,
            composed_tex,
            composed: composed_views,
            compose,
            compose_apart,
            uniform,
            jobs: thread.is_some().then_some(tx),
            thread,
            ending,
            done,
            held: Held::default(),
            held_waits: 0,
            spare: None,
            waited_ms,
            added_us,
        }
    }

    /// The image frame `frame` is drawn into, once the pacing thread is
    /// through with it. Still held past `TARGET_WAIT_LIMIT` (the GPU hung
    /// short of a loss), the frame is drawn aside, into a spare image, and
    /// is not presented (`present`): the copy still queued does not read
    /// an image being drawn again, and a queue that recovers goes on.
    /// `None` when the image is held and video memory refuses the spare,
    /// when the next frame's wait reaches the limit too (`STALL_WAITS`: a
    /// copy that never ends would hold every frame that long, shown by
    /// nobody), or when the pacing thread ended without releasing it: no
    /// image can be drawn into, and the caller ends this presenter.
    pub(crate) fn target(&mut self, device: &wgpu::Device, frame: u64) -> Option<wgpu::Texture> {
        let slot = (frame % SLOTS as u64) as usize;
        if let Some(wanted) = self.held.before(frame) {
            let t = Instant::now();
            let (lock, cv) = &*self.done;
            let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut held = false;
            // until the pacing thread is through the image, or gone: drawn
            // into sooner, a copy still queued could read it half drawn.
            // Its own waits are bounded (`GPU_WAIT_LIMIT`, the acquire's).
            while done.is_none_or(|d| d < wanted) && self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
                if t.elapsed() > TARGET_WAIT_LIMIT {
                    log::warn!(
                        "frame gen: the pacing thread still holds image {slot} after {TARGET_WAIT_LIMIT:?}, frame {frame} is not shown"
                    );
                    held = true;
                    break;
                }
                done = cv
                    .wait_timeout(done, Duration::from_millis(100))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            self.held_waits = if held { self.held_waits + 1 } else { 0 };
            let image = image_after_wait(*done, wanted, self.held_waits);
            drop(done);
            *self.waited_ms.lock().unwrap_or_else(|e| e.into_inner()) += t.elapsed().as_secs_f32() * 1000.0;
            match image {
                ImageFor::Frame => {}
                ImageFor::Aside => {
                    let spare = self.spare(device)?;
                    self.held.aside(frame);
                    return Some(spare);
                }
                // (the pacing thread ended with the image unreleased, or
                // releases nothing: a copy still queued can read it)
                ImageFor::None => {
                    if stalled(self.held_waits) {
                        log::warn!(
                            "frame gen: the pacing thread released no image through {} waits of {TARGET_WAIT_LIMIT:?}, it ends",
                            self.held_waits
                        );
                    }
                    return None;
                }
            }
        }
        Some(self.real[slot].clone())
    }

    /// The spare image, made when first needed. `None` when the video
    /// memory refuses it.
    fn spare(&mut self, device: &wgpu::Device) -> Option<wgpu::Texture> {
        if self.spare.is_none() {
            let (format, size) = (self.format, self.size);
            let ((spare, _), refused) = crate::gpu_alloc::scoped(device, || image(device, "frame gen spare", format, size));
            if refused {
                log::warn!("frame gen: out of video memory for the spare image");
                return None;
            }
            self.spare = Some(spare);
        }
        self.spare.clone()
    }

    /// The end of frame `frame`, drawn into `target`: the generated frame
    /// (`generated`: its picture and the scene before the interface)
    /// composed with the interface, and both handed to the pacing thread.
    /// `over`: the real frame's alpha holds what its interface covers, and
    /// this is drawn over the generated one (fg_interface.rs). False for a frame drawn aside, which is not.
    pub(crate) fn present(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: u64,
        generated: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        over: crate::fg_interface::Over,
    ) -> bool {
        // (a frame drawn aside: its image still holds an older frame)
        if !self.held.handed(frame) {
            return false;
        }
        let slot = (frame % SLOTS as u64) as usize;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame gen compose"),
        });
        if let Some((picture, scene)) = generated {
            let images = [
                (0, self.uniform.as_entire_binding()),
                (1, wgpu::BindingResource::TextureView(&self.real_raw[slot])),
                (2, wgpu::BindingResource::TextureView(picture)),
                (3, wgpu::BindingResource::TextureView(scene)),
            ];
            let composed = &self.composed[slot];
            if let Some(over) = over {
                // (its images alone: `fs_apart` reads no uniform)
                let g = group(device, &self.compose_apart, &images[1..]);
                draw(&mut encoder, composed, &self.compose_apart, &g);
                over(&mut encoder, [composed, scene, picture]);
            } else {
                let g = group(device, &self.compose, &images);
                draw(&mut encoder, composed, &self.compose, &g);
            }
        }
        // left for copying: the second queue's copy finds them in the
        // layout wgpu tracks (TRANSFER_SRC_OPTIMAL)
        encoder.transition_resources(
            std::iter::empty(),
            [Some(&self.real[slot]), generated.is_some().then_some(&self.composed_tex[slot])]
                .into_iter()
                .flatten()
                .map(|texture| wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::COPY_SRC,
                }),
        );
        queue.submit([encoder.finish()]);
        let submitted = done_flag(queue);
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job {
                frame,
                slot,
                generated: generated.is_some(),
                submitted,
                sent: Instant::now(),
            });
        }
        true
    }

    /// The images frame `frame` was handed over in, for the test modes'
    /// files: the real frame, and the generated one as shown.
    pub(crate) fn shown_images(&self, frame: u64) -> (&wgpu::Texture, &wgpu::Texture) {
        let slot = (frame % SLOTS as u64) as usize;
        (&self.real[slot], &self.composed_tex[slot])
    }
}

impl Presenter {
    /// Whether the pacing thread runs (it could not be started otherwise).
    pub(crate) fn running(&self) -> bool {
        self.jobs.is_some()
    }

    /// The pacing thread ended by itself, or releases nothing any more (a
    /// copy the GPU never ends, `stalled`): nothing shows the frames handed
    /// to it.
    pub(crate) fn ended(&self) -> bool {
        stalled(self.held_waits) || self.thread.as_ref().is_some_and(|t| t.is_finished())
    }

    /// What frame generation adds to the input's way to the screen (ms).
    pub(crate) fn added_ms(&self) -> f32 {
        self.added_us.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        // On a Mac the pacing thread shows none of the frames still queued
        // (`next_job`): each asked for its drawables, a second's wait each
        // where the layer had none to give, and this thread, the render
        // thread, joins it below. (Elsewhere they are still shown, as
        // before: the wait for a swapchain image is short there,
        // `acquire_timeout`.)
        if cfg!(target_os = "macos") {
            self.ending.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.jobs = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // (no frame generated any more: the counters count the drawn ones)
        if let Ok(mut rates) = RATES.lock() {
            *rates = None;
        }
    }
}

#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    real: u32,
    generated: u32,
    last: Option<(Instant, bool)>,
    real_to_gen: Vec<f32>,
    gen_to_real: Vec<f32>,
    /// How late the real frame's copy finished on the GPU after its aim.
    late: Vec<f32>,
    gpu_wait_ms: f32,
    sleep_ms: f32,
}

/// How late the real frame's copy has been (ms), with one more copy timed:
/// `delay` from its start to its end, or to the wait's limit when it was
/// not `through` by then.
fn late_learnt(late_ms: f32, delay: f32, through: bool) -> f32 {
    if through { late_ms * 0.8 + delay * 0.2 } else { late_ms }
}

/// How late a real frame's copy ended after its aim (ms): it took `delay`
/// from its start, and was started `lead` before the aim.
/// Not from the mean as the copy's own time has just moved it
/// (`late_learnt`): that gave 80 % of the lateness, and none where a copy
/// came later than the mean alone.
fn late_by(delay: f32, lead: f32) -> f32 {
    (delay - lead).max(0.0)
}

/// How long after its start a copy ended on the GPU (ms): `elapsed_ms` to
/// the call of its completed handler at the host time `now` (s), less what
/// that call came after the end Metal gives for the copy (`gpu_end`, the
/// same clock; 0 when it gives none), so that a handler called late does
/// not start the next copies earlier.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn copy_delay(elapsed_ms: f32, now: f64, gpu_end: f64) -> f32 {
    if gpu_end <= 0.0 || gpu_end > now {
        return elapsed_ms;
    }
    (elapsed_ms - ((now - gpu_end) * 1000.0) as f32).max(0.0)
}

impl Stats {
    /// A frame presented at `now`, drawn or generated. Nothing is kept of
    /// it unless the statistics are `logged`: only `log` empties the
    /// samples, and without it they grew for as long as frame generation
    /// stayed on.
    fn presented(&mut self, now: Instant, generated: bool, logged: bool) {
        if !logged {
            return;
        }
        if let Some((at, was_generated)) = self.last {
            let gap = (now - at).as_secs_f32() * 1000.0;
            match (was_generated, generated) {
                (true, false) => self.gen_to_real.push(gap),
                (false, true) => self.real_to_gen.push(gap),
                _ => {}
            }
        }
        self.last = Some((now, generated));
        if generated {
            self.generated += 1;
        } else {
            self.real += 1;
        }
    }

    /// A real frame's copy finished `ms` after its aim.
    fn late(&mut self, ms: f32, logged: bool) {
        if logged {
            self.late.push(ms);
        }
    }
}

/// Whether the pacing's statistics are written to the log: in frame
/// generation's test modes and under `AURORA_PROFILE` only (the setting
/// does not fill the log).
fn stats_logged() -> bool {
    static PROFILE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let profile = *PROFILE.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some_and(|v| v != "0"));
    crate::frame_gen::mode().is_some() || profile
}

/// How long the pacing thread waits for a swapchain image. With vsync the
/// wait is how presents are paced, up to a refresh or two; without it an
/// image is free at once, and a longer wait (the compositor holding them
/// all, seen once in a few minutes on Wayland) held the render thread
/// behind it: one frame of 110 ms on the grid. The frame is let go
/// instead.
fn acquire_timeout(mode: wgpu::PresentMode) -> Duration {
    match mode {
        wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed => Duration::from_millis(100),
        _ => Duration::from_millis(20),
    }
}

fn mean_sd(v: &[f32]) -> (f32, f32) {
    if v.is_empty() {
        return (0.0, 0.0);
    }
    let m = v.iter().sum::<f32>() / v.len() as f32;
    (m, (v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32).sqrt())
}

/// The image a frame is drawn into once its wait in `Presenter::target`
/// is over.
#[derive(Debug, PartialEq)]
enum ImageFor {
    /// Its own, released by the pacing thread.
    Frame,
    /// The spare one: its own is still held past the wait's limit.
    Aside,
    /// None: the pacing thread ended before it released the image.
    None,
}

/// The waits in a row at their limit after which the pacing queue is
/// taken for stalled.
const STALL_WAITS: u32 = 2;

/// Whether the pacing thread released nothing through `held_waits` waits
/// in a row, each to its limit.
fn stalled(held_waits: u32) -> bool {
    held_waits >= STALL_WAITS
}

/// `done`: the last frame the pacing thread released; `wanted`: the one
/// whose release frees the image; `held_waits`: the waits in a row that
/// reached their limit, this one counted (0: it did not).
fn image_after_wait(done: Option<u64>, wanted: u64, held_waits: u32) -> ImageFor {
    if done.is_some_and(|d| d >= wanted) {
        ImageFor::Frame
    } else if held_waits > 0 && !stalled(held_waits) {
        ImageFor::Aside
    } else {
        ImageFor::None
    }
}

/// Whether the pacing thread's wait for the GPU goes on after `waited`:
/// not past `GPU_WAIT_LIMIT`, and not once the presenter goes, whose drop
/// joins this thread on the render thread.
fn wait_goes_on(waited: Duration, ending: bool) -> bool {
    !ending && waited <= GPU_WAIT_LIMIT
}

/// What the pacing thread does next.
enum Next<T> {
    Job(T),
    /// Nothing handed over for a millisecond.
    Idle,
    End,
}

/// The next frame handed over, waited for a millisecond. None once the
/// presenter is `ending`: the frames still queued are not shown.
fn next_job<T>(jobs: &Receiver<T>, ending: &std::sync::atomic::AtomicBool) -> Next<T> {
    if ending.load(std::sync::atomic::Ordering::Relaxed) {
        return Next::End;
    }
    received(
        jobs.recv_timeout(Duration::from_millis(1)),
        ending.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// What the pacing thread does with what its wait for a frame gave. A
/// frame handed over while the presenter went (`ending`, read after the
/// wait) is not shown: it would ask for its drawable while the render
/// thread joins this one.
fn received<T>(got: Result<T, std::sync::mpsc::RecvTimeoutError>, ending: bool) -> Next<T> {
    match got {
        Ok(_) if ending => Next::End,
        Ok(job) => Next::Job(job),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Next::Idle,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Next::End,
    }
}

/// [`next_job`], or the end once the device is `lost`: the frames still
/// queued are not shown. Outside a Mac the presenter's drop does not set
/// `ending` and the pacing thread shows every frame queued before it goes:
/// after a loss those were copies recorded on the lost device, where AMD's
/// and NVIDIA's drivers faulted (#6718, #6078).
fn next_frame<T>(jobs: &Receiver<T>, ending: &std::sync::atomic::AtomicBool, lost: bool) -> Next<T> {
    if lost {
        return Next::End;
    }
    next_job(jobs, ending)
}

struct Pacer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: Arc<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    plain: wgpu::RenderPipeline,
    reals: [wgpu::BindGroup; SLOTS],
    composed: [wgpu::BindGroup; SLOTS],
    done: Done,
    interval_ms: f32,
    last_done: Option<Instant>,
    stats: Stats,
    waited_ms: Arc<Mutex<f32>>,
    /// The presents on the second queue.
    raw: Option<raw::RawPresent>,
    added_us: Arc<std::sync::atomic::AtomicU32>,
    /// How late the real frame's copy has been done after its aim, on
    /// average (ms): the next aim is that much earlier.
    late_ms: f32,
    /// Frames presented on the second queue whose copies may still run.
    in_flight: std::collections::VecDeque<(u64, Option<raw::Copy>)>,
    /// The presents counted for `rates` since `rate_since`: real, generated.
    rate_since: Instant,
    rate_counts: (u32, u32),
    /// The presenter is going (`Presenter`'s `Drop`).
    ending: Arc<std::sync::atomic::AtomicBool>,
    /// The renderer's device lost (device_lost.rs): nothing more is
    /// recorded or presented on it, the frames still queued included.
    lost: crate::device_lost::DeviceLost,
}

/// The frames shown and drawn a second over the last second, and when
/// they were measured (`rates`).
static RATES: Mutex<Option<(Instant, f32, f32)>> = Mutex::new(None);

/// Frames shown and drawn a second, while frame generation shows frames:
/// what the pacing thread presented over its last second, if it presented
/// in the last two (perf.rs `fg_rates`, as DLSS frame generation's).
pub(crate) fn rates() -> Option<(f32, f32)> {
    let rates = *RATES.lock().ok()?;
    rates
        // (frames generated: more shown than drawn; none while every frame
        // resets the interpolation, or nothing is generated)
        .filter(|(at, shown, drawn)| at.elapsed() < Duration::from_secs(2) && *shown > *drawn)
        .map(|(_, shown, drawn)| (shown, drawn))
}

/// When the queue was through a submit: set by wgpu's callback, in
/// nanoseconds after `base()` (0 until then).
pub(crate) struct DoneAt(std::sync::atomic::AtomicU64);

fn base() -> Instant {
    static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *BASE.get_or_init(Instant::now)
}

impl DoneAt {
    fn get(&self) -> Option<Instant> {
        match self.0.load(std::sync::atomic::Ordering::Acquire) {
            0 => None,
            n => Some(base() + Duration::from_nanos(n)),
        }
    }
}

/// The time the queue is through what was submitted so far, once it is.
fn done_flag(queue: &wgpu::Queue) -> Arc<DoneAt> {
    let _ = base();
    let flag = Arc::new(DoneAt(std::sync::atomic::AtomicU64::new(0)));
    let set = flag.clone();
    queue.on_submitted_work_done(move || {
        let n = (Instant::now() - base()).as_nanos().max(1) as u64;
        set.0.store(n, std::sync::atomic::Ordering::Release);
    });
    flag
}

impl Pacer {
    /// wgpu runs its completion callbacks only while the device is polled:
    /// polled now and then, without blocking, so that the frames' times are
    /// the GPU's (a late stamp would stretch the measured interval, then the
    /// sleeps, then the interval again).
    ///
    /// Not while a surface is being configured (`present::SWAPCHAIN` held:
    /// the main window's, a window outside it, the VR mirror): wgpu waits
    /// for the whole device there, and NVIDIA's driver faulted once in a
    /// poll beside such work (renderer.rs `quiet_fsr_fg`). False once the
    /// device is lost, without polling it.
    fn poll(&self) -> bool {
        if self.lost.get() {
            return false;
        }
        let _configuring = match crate::present::SWAPCHAIN.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return true,
        };
        crate::device_lost::poll_guarded(&self.device, wgpu::PollType::Poll).is_some()
    }

    /// The presenter goes, or its device is lost: nothing more is shown.
    fn stopped(&self) -> bool {
        self.ending.load(std::sync::atomic::Ordering::Relaxed) || self.lost.get()
    }

    /// The time wgpu's queue was through `done` (not the time this thread
    /// looked: a pacing thread running late must not push its aims later
    /// still), waited for with the device polled without blocking: a
    /// blocking wait on the device holds its locks and would stall the
    /// render thread's submits. `None` when it is not through after `GPU_WAIT_LIMIT` or the device
    /// is lost: the second queue must not copy an image the first is still
    /// drawing (its layout is not yet the one the copy says), so that frame
    /// is not shown.
    fn wait(&mut self, done: &DoneAt) -> Option<Instant> {
        let t = Instant::now();
        let at = loop {
            if let Some(at) = done.get() {
                break Some(at);
            }
            let waited = t.elapsed();
            if !wait_goes_on(waited, self.stopped()) {
                if waited > GPU_WAIT_LIMIT {
                    log::warn!("frame gen: a frame not through after {GPU_WAIT_LIMIT:?}, not shown");
                }
                break None;
            }
            if !self.poll() {
                break None;
            }
            if let Some(at) = done.get() {
                break Some(at);
            }
            std::thread::sleep(Duration::from_micros(100));
        };
        self.stats.gpu_wait_ms += t.elapsed().as_secs_f32() * 1000.0;
        at
    }

    /// One image copied to a swapchain image and presented.
    /// Through wgpu (no second queue): the surface image held under
    /// `present::SWAPCHAIN` from its acquire to its present, since wgpu
    /// refuses to configure a surface whose image is out; an out-of-date
    /// one is left to the render thread to configure again.
    fn show(&mut self, generated: bool, slot: usize) -> Option<Arc<DoneAt>> {
        let _swapchain = crate::present::SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
        // (read once the lock is held: the wait for it can outlast the loss)
        if self.lost.get() || crate::present::main_size() != (self.config.width, self.config.height) {
            return None;
        }
        let image = match crate::outside::image(self.surface.get_current_texture()) {
            Ok(t) => t,
            Err(why) => {
                crate::present::main_no_image(why);
                if matches!(why, NoImage::Outdated | NoImage::Lost) {
                    crate::present::main_outdated();
                }
                return None;
            }
        };
        // (read again: the acquire can wait, and a loss meanwhile leaves
        // the image acquired but not presented, nothing more on that device)
        if self.lost.get() {
            return None;
        }
        let view = image.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame gen present"),
        });
        let group = if generated { &self.composed[slot] } else { &self.reals[slot] };
        draw(&mut encoder, &view, &self.plain, group);
        self.queue.submit([encoder.finish()]);
        let index = done_flag(&self.queue);
        crate::present_apart::show(&self.queue, image);
        self.note(generated);
        Some(index)
    }

    fn mark_done(&self, frame: u64) {
        let (lock, cv) = &*self.done;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
        cv.notify_all();
    }

    /// The real image of the frame handed over at `sent` is presented now.
    fn real_presented(&self, sent: Instant) {
        let us = sent.elapsed().as_micros().min(u128::from(u32::MAX)) as f32;
        let old = self.added_us.load(std::sync::atomic::Ordering::Relaxed) as f32;
        let new = if old == 0.0 { us } else { old * 0.9 + us * 0.1 };
        self.added_us.store(new as u32, std::sync::atomic::Ordering::Relaxed);
    }

    fn note(&mut self, generated: bool) {
        let now = Instant::now();
        self.stats.presented(now, generated, stats_logged());
        if generated {
            self.rate_counts.1 += 1;
        } else {
            self.rate_counts.0 += 1;
        }
        let el = now.saturating_duration_since(self.rate_since).as_secs_f32();
        if el >= 1.0 {
            let (real, generated) = self.rate_counts;
            if let Ok(mut rates) = RATES.lock() {
                *rates = Some((now, (real + generated) as f32 / el, real as f32 / el));
            }
            self.rate_since = now;
            self.rate_counts = (0, 0);
        }
    }

    /// The frames whose copies are through, released to the render thread
    /// (in order: a frame's images are drawn again three frames later).
    fn release(&mut self) {
        while let Some(&(frame, copy)) = self.in_flight.front() {
            let through = match (copy, self.raw.as_ref()) {
                (Some(copy), Some(raw)) => raw.finished(&copy),
                _ => true,
            };
            if !through {
                break;
            }
            self.in_flight.pop_front();
            self.mark_done(frame);
        }
    }

    /// The presents on the second queue: each frame copied once wgpu's
    /// queue is through it, the real one at its aim without waiting behind
    /// the next frame. The copies are not waited for: a frame's images go
    /// back to the render thread once they are through (`release`), so a
    /// copy that waits behind the first queue's work holds nothing back.
    fn run_raw(mut self, jobs: Receiver<Job>) {
        let fifo = matches!(self.config.present_mode, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed);
        let stats = crate::frame_gen::mode().is_some();
        loop {
            let job = match next_frame(&jobs, &self.ending, self.lost.get()) {
                Next::Job(job) => job,
                Next::Idle => {
                    self.poll();
                    self.release();
                    continue;
                }
                Next::End => break,
            };
            let Some(done) = self.wait(&job.submitted) else {
                // (its images back to the render thread, never copied)
                self.in_flight.push_back((job.frame, None));
                self.release();
                continue;
            };
            self.release();
            // (the presenter went, or the device was lost, while this frame
            // waited for wgpu's queue: no drawable asked for, the generated
            // frame's neither)
            if self.stopped() {
                break;
            }
            let Some(raw) = self.raw.as_mut() else { break };
            let mut generated_copy = None;
            // (how long before its aim the real frame's copy is started)
            let mut lead = 0.0;
            if job.generated {
                generated_copy = raw.show(true, job.slot, &self.lost);
                if generated_copy.is_some() {
                    self.note(true);
                }
                if let Some(last) = self.last_done {
                    let interval = ((done - last).as_secs_f32() * 1000.0).min(100.0);
                    self.interval_ms = if self.interval_ms == 0.0 {
                        interval
                    } else {
                        self.interval_ms * 0.9 + interval * 0.1
                    };
                }
                self.last_done = Some(done);
                let half = self.interval_ms * 0.5;
                let aim = done + Duration::from_secs_f32(half / 1000.0);
                // the copy started early by how late it has been: the
                // busy first queue delays it
                // (from the GPU's own completion time: a thread that
                // looked late does not push the aim later still)
                lead = self.late_ms.clamp(0.0, half * 0.8);
                let start = aim - Duration::from_secs_f32(lead / 1000.0);
                let t = Instant::now();
                while let Some(left) = start.checked_duration_since(Instant::now()) {
                    if !self.poll() {
                        break;
                    }
                    self.release();
                    if left > Duration::from_millis(1) {
                        std::thread::sleep(Duration::from_micros(500).min(left - Duration::from_millis(1)));
                    } else {
                        std::hint::spin_loop();
                    }
                }
                self.stats.sleep_ms += t.elapsed().as_secs_f32() * 1000.0;
            } else {
                self.last_done = None;
            }
            // (the presenter went, or the device was lost, meanwhile: no
            // second drawable asked for. The generated copy, submitted, is
            // kept for the retirement, which waits for it)
            if self.stopped() {
                if generated_copy.is_some() {
                    self.in_flight.push_back((job.frame, generated_copy));
                }
                break;
            }
            let Some(raw) = self.raw.as_mut() else { break };
            // how long the copy takes behind the first queue, learnt from a
            // copy now and then (every one in the test modes)
            let timed = job.generated && !fifo && (stats || job.frame.is_multiple_of(16));
            // (Metal says itself when a copy ended, asked before it is
            // committed: its time is taken once it has come, below)
            #[cfg(target_os = "macos")]
            if timed {
                raw.time_next(lead);
            }
            #[cfg(not(target_os = "macos"))]
            let started = Instant::now();
            let copy = raw.show(false, job.slot, &self.lost);
            if copy.is_some() {
                self.note(false);
                self.real_presented(job.sent);
            }
            #[cfg(not(target_os = "macos"))]
            if let (true, Some(copy)) = (timed, copy) {
                let Some(raw) = self.raw.as_mut() else { break };
                let through = raw.wait(&copy);
                let delay = started.elapsed().as_secs_f32() * 1000.0;
                self.late_ms = late_learnt(self.late_ms, delay, through);
                if stats && through {
                    self.stats.late(late_by(delay, lead), stats_logged());
                }
            }
            // (nothing waited for: the times of the copies that ended since
            // the last frame, a copy that never ends teaching nothing)
            #[cfg(target_os = "macos")]
            for (delay, lead) in self.raw.as_mut().map(|raw| raw.take_times()).unwrap_or_default() {
                self.late_ms = late_learnt(self.late_ms, delay, true);
                if stats {
                    self.stats.late(late_by(delay, lead), stats_logged());
                }
            }
            // (the second queue runs its copies in order: the real one
            // through means the generated one is; without it, the
            // generated one holds the images)
            self.in_flight.push_back((job.frame, copy.or(generated_copy)));
            self.release();
            self.log();
            // A failed Metal copy or an interrupted Vulkan presentation:
            // let the render thread take the window back.
            if self.raw.as_mut().is_some_and(|raw| raw.failed()) {
                break;
            }
        }
        if self.lost.get() {
            log::info!("frame gen: the device is lost, the pacing thread ends");
        }
        // ended: the second queue's objects go once it is idle, waited for
        // on a thread of its own where a copy is still queued
        // (`RawPresent::retire`), not here: the render thread joins this one
        #[cfg(not(target_os = "macos"))]
        if let Some(raw) = self.raw.take() {
            raw.retire(self.in_flight.iter().rev().find_map(|&(_, copy)| copy));
        }
    }

    fn run(mut self, jobs: Receiver<Job>) {
        if self.raw.is_some() {
            return self.run_raw(jobs);
        }
        loop {
            let job = match next_frame(&jobs, &self.ending, self.lost.get()) {
                Next::Job(job) => job,
                Next::Idle => {
                    self.poll();
                    continue;
                }
                Next::End => break,
            };
            if job.generated {
                self.show(true, job.slot);
                // the generated frame shows once the GPU is through the
                // frame; the real one half a frame interval after (one
                // queue keeps the copies behind the drawing: the wait
                // only times them)
                let done = self.wait(&job.submitted).unwrap_or_else(Instant::now);
                if let Some(last) = self.last_done {
                    let interval = ((done - last).as_secs_f32() * 1000.0).min(100.0);
                    self.interval_ms = if self.interval_ms == 0.0 {
                        interval
                    } else {
                        self.interval_ms * 0.9 + interval * 0.1
                    };
                }
                self.last_done = Some(done);
                let aim = done + Duration::from_secs_f32(self.interval_ms * 0.5 / 1000.0);
                let t = Instant::now();
                while let Some(left) = aim.checked_duration_since(Instant::now()) {
                    if !self.poll() {
                        break;
                    }
                    if left > Duration::from_millis(1) {
                        std::thread::sleep(Duration::from_micros(500).min(left - Duration::from_millis(1)));
                    } else {
                        std::hint::spin_loop();
                    }
                }
                self.stats.sleep_ms += t.elapsed().as_secs_f32() * 1000.0;
                // (the presenter went, or the device was lost, meanwhile: no
                // second drawable asked for, as on the second queue)
                if self.stopped() {
                    break;
                }
                if let Some(index) = self.show(false, job.slot)
                    && crate::frame_gen::mode().is_some()
                {
                    // when the real frame's copy was through: behind the
                    // next frame's work if the render thread submitted
                    // it (the test modes' statistics; one queue keeps the
                    // copies in order without a wait)
                    if let Some(shown) = self.wait(&index) {
                        self.stats.late((shown - aim).as_secs_f32() * 1000.0, stats_logged());
                    }
                }
            } else {
                self.last_done = None;
                self.show(false, job.slot);
            }
            // (the real image is presented by now)
            self.real_presented(job.sent);
            {
                let (lock, cv) = &*self.done;
                *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(job.frame);
                cv.notify_all();
            }
            self.log();
        }
        if self.lost.get() {
            log::info!("frame gen: the device is lost, the pacing thread ends");
        }
    }

    fn log(&mut self) {
        if !stats_logged() {
            return;
        }
        let s = &mut self.stats;
        let since = *s.since.get_or_insert_with(Instant::now);
        let secs = since.elapsed().as_secs_f32();
        if secs < 2.0 {
            return;
        }
        let (rg, rg_sd) = mean_sd(&s.real_to_gen);
        let (gr, gr_sd) = mean_sd(&s.gen_to_real);
        let (late, late_sd) = mean_sd(&s.late);
        let late_max = s.late.iter().copied().fold(0.0f32, f32::max);
        let frames = s.real.max(1) as f32;
        let waited = std::mem::take(&mut *self.waited_ms.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(raw) = self.raw.as_mut() {
            #[cfg(not(target_os = "macos"))]
            log::info!(
                "frame gen present (second queue): a frame, swapchain image {:.2} ms, copy wait {:.2} ms",
                std::mem::take(&mut raw.acquire_ms) / frames,
                std::mem::take(&mut raw.copy_wait_ms) / frames
            );
            // (no copy is waited for on Metal)
            #[cfg(target_os = "macos")]
            log::info!(
                "frame gen present (second queue): a frame, swapchain image {:.2} ms",
                std::mem::take(&mut raw.acquire_ms) / frames
            );
            // (Metal tells when the display showed each frame: the gaps
            // above are between the presents asked)
            #[cfg(target_os = "macos")]
            {
                let (real_to_gen, gen_to_real, dropped) = screen_gaps(raw.take_shown());
                let (rg, rg_sd) = mean_sd(&real_to_gen);
                let (gr, gr_sd) = mean_sd(&gen_to_real);
                log::info!(
                    "frame gen present (on screen): real to generated {rg:.2} ms (sd {rg_sd:.2}), generated to real {gr:.2} ms (sd {gr_sd:.2}), {dropped} never shown"
                );
            }
        }
        log::info!(
            "frame gen present ({}): {:.1} real + {:.1} generated a second; presents real to generated {rg:.2} ms (sd {rg_sd:.2}), generated to real {gr:.2} ms (sd {gr_sd:.2}); real copy done after its aim {late:.2} ms (sd {late_sd:.2}, max {late_max:.2}); a frame: pacing GPU wait {:.2} ms, sleep {:.2} ms, render thread waited {:.2} ms",
            crate::present::name(self.config.present_mode),
            s.real as f32 / secs,
            s.generated as f32 / secs,
            s.gpu_wait_ms / frames,
            s.sleep_ms / frames,
            waited / frames,
        );
        *s = Stats {
            since: Some(Instant::now()),
            last: s.last,
            ..Default::default()
        };
    }
}

/// The copies and presents on the second queue, raw Vulkan through
/// wgpu-hal's handles: wgpu's swapchain images, the frames' images wgpu
/// left in TRANSFER_SRC_OPTIMAL.
#[cfg(not(target_os = "macos"))]
mod raw {
    use ash::vk;
    use std::sync::Arc;
    use wgpu::hal;

    /// One swapchain image's command buffer, the fence of its copy and the
    /// semaphore its present waits on.
    struct PerImage {
        image: vk::Image,
        command: vk::CommandBuffer,
        fence: vk::Fence,
        rendered: vk::Semaphore,
        /// Copies into this image so far: a copy whose image has had
        /// another since is through (its fence was waited before reuse).
        uses: u64,
    }

    /// A copy submitted on the second queue, to check later without
    /// blocking.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct Copy {
        image: usize,
        uses: u64,
        generation: u64,
    }

    /// One successful acquire owes one present or a swapchain retirement.
    /// A failed step leaves its obligations here, including the independent
    /// WSI fence signal or a copy already reading the offscreen texture.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    enum Acquisition {
        #[default]
        Idle,
        Waiting(u32),
        Available(u32),
        Submitted(Copy),
    }

    /// Whether a present that failed with `error` was enqueued all the same,
    /// and only refused by the presentation engine: its semaphore wait runs
    /// and its image is given back, as after any present (Vulkan
    /// specification, `vkQueuePresentKHR`). A window resized or moved to
    /// another screen gives these. Short of memory nothing was enqueued.
    fn rejected(error: vk::Result) -> bool {
        matches!(
            error,
            vk::Result::ERROR_OUT_OF_DATE_KHR | vk::Result::ERROR_SURFACE_LOST_KHR | vk::Result::ERROR_FULL_SCREEN_EXCLUSIVE_MODE_LOST_EXT
        )
    }

    impl Acquisition {
        /// The copy submitted, and whether its present was `rejected`: the
        /// swapchain is then to be made again, with nothing owed.
        fn present(
            &mut self,
            acquire: impl FnOnce() -> Result<u32, vk::Result>,
            wait: impl FnOnce() -> Result<(), vk::Result>,
            submit: impl FnOnce(u32) -> Result<(Copy, vk::Semaphore), vk::Result>,
            present: impl FnOnce(u32, vk::Semaphore) -> Result<bool, vk::Result>,
        ) -> Result<(Copy, bool), vk::Result> {
            // A generated frame can fail just before its real frame.
            // Never reset a pending fence or acquire a second image.
            if *self != Self::Idle {
                return Err(vk::Result::ERROR_OUT_OF_DATE_KHR);
            }
            let index = acquire()?;
            *self = Self::Waiting(index);
            wait()?;
            *self = Self::Available(index);
            let (copy, signal) = submit(index)?;
            *self = Self::Submitted(copy);
            let outdated = match present(index, signal) {
                Ok(_) => false,
                Err(e) if rejected(e) => true,
                Err(e) => return Err(e),
            };
            *self = Self::Idle;
            Ok((copy, outdated))
        }

        fn reconfigure(self, error: vk::Result) -> bool {
            error != vk::Result::ERROR_DEVICE_LOST && (self != Self::Idle || rejected(error))
        }

        // An acquire signal is not submitted on our queue. Queue idle
        // alone cannot make this fence safe to destroy.
        fn signal_settled(self, wait: impl FnOnce() -> Result<(), vk::Result>) -> bool {
            !matches!(self, Self::Waiting(_)) || matches!(wait(), Ok(()) | Err(vk::Result::ERROR_DEVICE_LOST))
        }

        fn submitted(self) -> Option<Copy> {
            match self {
                Self::Submitted(copy) => Some(copy),
                _ => None,
            }
        }
    }

    pub(super) struct RawPresent {
        device: ash::Device,
        swapchain_fn: ash::khr::swapchain::Device,
        queue: vk::Queue,
        pool: vk::CommandPool,
        acquired: vk::Fence,
        acquisition: Acquisition,
        surface: Arc<wgpu::Surface<'static>>,
        size: (u32, u32),
        /// How long an image is waited for (`acquire_timeout`).
        acquire_timeout_ns: u64,
        swapchain: vk::SwapchainKHR,
        recreations: u64,
        images: Vec<PerImage>,
        /// The real frames' and the generated frames' images, by parity.
        reals: [vk::Image; super::SLOTS],
        composed: [vk::Image; super::SLOTS],
        /// (the textures alive as long as their handles are used)
        _textures: Vec<wgpu::Texture>,
        logged: bool,
        /// Swapchain fetches so far (a copy of an older one is through: the
        /// queue was idle before the fetch).
        generation: u64,
        /// Time spent getting swapchain images (ms), for the statistics.
        pub(super) acquire_ms: f32,
        /// Time spent waiting for the copies (ms).
        pub(super) copy_wait_ms: f32,
        /// (the device alive as long as its handles are used: an end waited
        /// for apart can outlast the renderer, `retire`)
        _device: wgpu::Device,
    }

    // SAFETY: the Vulkan handles are used by one thread at a time, the
    // queue included (wgpu has the first one): the pacing thread, then the
    // one that waits for its end (`retire`); the device's functions are
    // free-threaded.
    unsafe impl Send for RawPresent {}

    /// Ends waited for apart (`RawPresent::retire`): the second queue is
    /// theirs until it is idle, and a presenter made meanwhile goes
    /// without it (wgpu's queue).
    static ENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// What `AURORA_FG_PRESENT_FAULT` makes of a present on the second queue.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Fault {
        /// Presented, then said out of date.
        Outdated,
        /// Its image acquired, then not free in time.
        Timeout,
    }

    /// `AURORA_FG_PRESENT_FAULT=outdated:300,timeout:900`: what the 300th
    /// and the 900th presents on the second queue since the start meet
    /// (testing: a driver gives neither on demand).
    fn faults(text: &str) -> Vec<(u64, Fault)> {
        text.split(',')
            .filter_map(|part| {
                let (kind, at) = part.trim().split_once(':')?;
                let fault = match kind {
                    "outdated" => Fault::Outdated,
                    "timeout" => Fault::Timeout,
                    _ => return None,
                };
                Some((at.parse().ok()?, fault))
            })
            .collect()
    }

    /// The fault of the present about to be made, which it counts.
    fn next_fault() -> Option<Fault> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static FAULTS: std::sync::OnceLock<Vec<(u64, Fault)>> = std::sync::OnceLock::new();
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let faults = FAULTS.get_or_init(|| faults(&std::env::var("AURORA_FG_PRESENT_FAULT").unwrap_or_default()));
        if faults.is_empty() {
            return None;
        }
        let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        let fault = faults.iter().find(|&&(at, _)| at == n).map(|&(_, fault)| fault)?;
        log::warn!("AURORA_FG_PRESENT_FAULT: present {n} on the second queue made to fail ({fault:?})");
        Some(fault)
    }

    /// `AURORA_FG_END_APART=1`: every end is waited for apart (testing).
    fn end_apart() -> bool {
        static APART: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *APART.get_or_init(|| std::env::var("AURORA_FG_END_APART").is_ok_and(|v| v == "1"))
    }

    fn raw_image(texture: &wgpu::Texture) -> Option<vk::Image> {
        // SAFETY: the texture is kept alive by `_textures`.
        unsafe { texture.as_hal::<hal::api::Vulkan>().map(|t| t.raw_handle()) }
    }

    impl RawPresent {
        pub(super) fn new(
            device: &wgpu::Device,
            surface: Arc<wgpu::Surface<'static>>,
            size: (u32, u32),
            present_mode: wgpu::PresentMode,
            reals: [wgpu::Texture; super::SLOTS],
            composed: [wgpu::Texture; super::SLOTS],
        ) -> Option<RawPresent> {
            if ENDING.load(std::sync::atomic::Ordering::Acquire) != 0 {
                log::info!("frame gen: the second queue is not through its last presents yet, not used");
                return None;
            }
            // SAFETY: the device outlives the presenter (kept by
            // `_device`); the second queue was asked at its creation.
            let (raw_device, instance, family) = unsafe {
                let d = device.as_hal::<hal::api::Vulkan>()?;
                (
                    d.raw_device().clone(),
                    d.shared_instance().raw_instance().clone(),
                    d.queue_family_index(),
                )
            };
            // SAFETY: the family was opened with two queues.
            let queue = unsafe { raw_device.get_device_queue(family, 1) };
            let swapchain_fn = ash::khr::swapchain::Device::new(&instance, &raw_device);
            // SAFETY: plain object creation on a live device.
            let (pool, acquired) = unsafe {
                let pool = raw_device
                    .create_command_pool(
                        &vk::CommandPoolCreateInfo::default()
                            .queue_family_index(family)
                            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                        None,
                    )
                    .ok()?;
                let acquired = raw_device.create_fence(&vk::FenceCreateInfo::default(), None).ok()?;
                (pool, acquired)
            };
            let mut images = [vk::Image::null(); super::SLOTS];
            let mut composed_images = [vk::Image::null(); super::SLOTS];
            for i in 0..super::SLOTS {
                images[i] = raw_image(&reals[i])?;
                composed_images[i] = raw_image(&composed[i])?;
            }
            let mut textures: Vec<wgpu::Texture> = reals.into_iter().collect();
            textures.extend(composed);
            let mut this = RawPresent {
                device: raw_device,
                swapchain_fn,
                queue,
                pool,
                acquired,
                acquisition: Acquisition::Idle,
                surface,
                size,
                acquire_timeout_ns: super::acquire_timeout(present_mode).as_nanos() as u64,
                swapchain: vk::SwapchainKHR::null(),
                recreations: u64::MAX,
                images: Vec::new(),
                reals: images,
                composed: composed_images,
                _textures: textures,
                logged: false,
                generation: 0,
                acquire_ms: 0.0,
                copy_wait_ms: 0.0,
                _device: device.clone(),
            };
            let _swapchain = crate::present::SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
            this.fetch_swapchain().then_some(this)
        }

        /// wgpu's current swapchain and its images (after a
        /// reconfiguration: `present::SWAPCHAIN` held).
        fn fetch_swapchain(&mut self) -> bool {
            // SAFETY: the surface outlives this; read under the lock that
            // `present::configure` takes.
            let swapchain = unsafe { self.surface.as_hal::<hal::api::Vulkan>().and_then(|s| s.raw_native_swapchain()) };
            let Some(swapchain) = swapchain else {
                return false;
            };
            // SAFETY: no copy of ours is in flight once the queue is idle;
            // the handles were made from this device.
            unsafe {
                let _ = self.device.queue_wait_idle(self.queue);
                self.drop_images();
                let Ok(images) = self.swapchain_fn.get_swapchain_images(swapchain) else {
                    return false;
                };
                let Ok(commands) = self.device.allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(self.pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(images.len() as u32),
                ) else {
                    return false;
                };
                for (image, command) in images.into_iter().zip(commands) {
                    let fence = self
                        .device
                        .create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None);
                    let rendered = self.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None);
                    let (Ok(fence), Ok(rendered)) = (fence, rendered) else {
                        return false;
                    };
                    self.images.push(PerImage {
                        image,
                        command,
                        fence,
                        rendered,
                        uses: 0,
                    });
                }
            }
            self.swapchain = swapchain;
            self.recreations = crate::present::main_recreations();
            self.generation += 1;
            true
        }

        /// SAFETY: the queue is idle.
        unsafe fn drop_images(&mut self) {
            for p in self.images.drain(..) {
                unsafe {
                    self.device.destroy_fence(p.fence, None);
                    self.device.destroy_semaphore(p.rendered, None);
                    self.device.free_command_buffers(self.pool, &[p.command]);
                }
            }
        }

        /// One frame copied to a swapchain image and presented on the second
        /// queue; the fence of its copy. Nothing once the device is `lost`
        /// (#6718: AMD's driver faulted in the copy barrier, recorded after
        /// a loss).
        pub(super) fn show(&mut self, generated: bool, slot: usize, lost: &crate::device_lost::DeviceLost) -> Option<Copy> {
            let _swapchain = crate::present::SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
            if self.failed() || lost.get() || crate::present::main_size() != self.size {
                return None;
            }
            if crate::present::main_recreations() != self.recreations && !self.fetch_swapchain() {
                return None;
            }
            let src = if generated { self.composed[slot] } else { self.reals[slot] };
            let d = &self.device;
            let t = std::time::Instant::now();
            let fault = next_fault();
            // SAFETY: the swapchain lock excludes reconfiguration throughout.
            // Only an idle acquisition may reset the fence. An interrupted
            // one retires the presenter with its synchronization objects.
            let result = unsafe {
                self.acquisition.present(
                    || {
                        d.reset_fences(&[self.acquired])?;
                        self.swapchain_fn
                            .acquire_next_image(self.swapchain, self.acquire_timeout_ns, vk::Semaphore::null(), self.acquired)
                            .map(|(index, _)| index)
                    },
                    || match fault {
                        Some(Fault::Timeout) => Err(vk::Result::TIMEOUT),
                        _ => d.wait_for_fences(&[self.acquired], true, 1_000_000_000),
                    },
                    |index| {
                        let p = self.images.get_mut(index as usize).ok_or(vk::Result::ERROR_OUT_OF_DATE_KHR)?;
                        d.wait_for_fences(&[p.fence], true, 1_000_000_000)?;
                        self.acquire_ms += t.elapsed().as_secs_f32() * 1000.0;
                        // Both fences can signal even after a loss (#6718).
                        if lost.get() {
                            return Err(vk::Result::ERROR_DEVICE_LOST);
                        }
                        // Advance only once the previous copy is through.
                        // Its token remains complete even if submission fails.
                        p.uses += 1;
                        p.record(d, src, self.size)?;
                        let commands = [p.command];
                        let signal = [p.rendered];
                        d.reset_fences(&[p.fence])?;
                        d.queue_submit(
                            self.queue,
                            &[vk::SubmitInfo::default().command_buffers(&commands).signal_semaphores(&signal)],
                            p.fence,
                        )?;
                        Ok((
                            Copy {
                                image: index as usize,
                                uses: p.uses,
                                generation: self.generation,
                            },
                            p.rendered,
                        ))
                    },
                    |index, rendered| {
                        let _apart = crate::present_apart::showing();
                        let presented = self.swapchain_fn.queue_present(
                            self.queue,
                            &vk::PresentInfoKHR::default()
                                .wait_semaphores(&[rendered])
                                .swapchains(&[self.swapchain])
                                .image_indices(&[index]),
                        );
                        match fault {
                            Some(Fault::Outdated) => presented.and(Err(vk::Result::ERROR_OUT_OF_DATE_KHR)),
                            _ => presented,
                        }
                    },
                )
            };
            match result {
                Ok((copy, outdated)) => {
                    if outdated {
                        crate::present::main_outdated();
                    }
                    Some(copy)
                }
                Err(e) => {
                    if e == vk::Result::ERROR_DEVICE_LOST && !lost.get() {
                        lost.set_by("wait");
                    }
                    if self.acquisition.reconfigure(e) {
                        // The renderer owns the swapchain. Retire it there,
                        // including when we cannot submit or present an image.
                        crate::present::main_outdated();
                    }
                    if self.failed() || !self.logged {
                        log::warn!("frame gen: Vulkan presentation interrupted at {:?} ({e:?})", self.acquisition);
                        self.logged = true;
                    }
                    self.acquisition.submitted()
                }
            }
        }

        pub(super) fn failed(&self) -> bool {
            self.acquisition != Acquisition::Idle
        }
    }

    impl PerImage {
        /// SAFETY: the image is available and its previous copy is through.
        /// wgpu finished writing `src` and left it in TRANSFER_SRC_OPTIMAL.
        unsafe fn record(&self, d: &ash::Device, src: vk::Image, size: (u32, u32)) -> Result<(), vk::Result> {
            // SAFETY: the command buffer and images meet the contract above.
            unsafe {
                d.reset_command_buffer(self.command, vk::CommandBufferResetFlags::empty())?;
                d.begin_command_buffer(
                    self.command,
                    &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )?;
                let range = vk::ImageSubresourceRange::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .level_count(1)
                    .layer_count(1);
                let before = [
                    vk::ImageMemoryBarrier::default()
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .old_layout(vk::ImageLayout::UNDEFINED)
                        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(self.image)
                        .subresource_range(range),
                    // wgpu's writes, seen by this queue's copy
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                        .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                        .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(src)
                        .subresource_range(range),
                ];
                d.cmd_pipeline_barrier(
                    self.command,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &before,
                );
                let layers = vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .layer_count(1);
                d.cmd_copy_image(
                    self.command,
                    src,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[vk::ImageCopy::default()
                        .src_subresource(layers)
                        .dst_subresource(layers)
                        .extent(vk::Extent3D {
                            width: size.0,
                            height: size.1,
                            depth: 1,
                        })],
                );
                let after = [vk::ImageMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(self.image)
                    .subresource_range(range)];
                d.cmd_pipeline_barrier(
                    self.command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &after,
                );
                d.end_command_buffer(self.command)
            }
        }
    }

    impl RawPresent {
        /// Whether the copy is through, without blocking.
        pub(super) fn finished(&self, copy: &Copy) -> bool {
            if copy.generation != self.generation {
                return true;
            }
            let Some(p) = self.images.get(copy.image) else {
                return true;
            };
            // A failed status query is not proof of completion.
            p.uses != copy.uses
                || matches!(
                    // SAFETY: the fence belongs to this live device.
                    unsafe { self.device.get_fence_status(p.fence) },
                    Ok(true) | Err(vk::Result::ERROR_DEVICE_LOST)
                )
        }

        /// Whether the copy is through, waited for up to a second.
        pub(super) fn wait(&mut self, copy: &Copy) -> bool {
            if self.finished(copy) {
                return true;
            }
            let t = std::time::Instant::now();
            let through = self.images.get(copy.image).is_none_or(|p| {
                // SAFETY: the fence is this device's.
                unsafe { self.device.wait_for_fences(&[p.fence], true, 1_000_000_000) }.is_ok()
            });
            self.copy_wait_ms += t.elapsed().as_secs_f32() * 1000.0;
            through
        }

        /// On the retirement worker only. A copy token is issued only
        /// after a successful submit. A reset fence with no submission
        /// must never be waited for here.
        fn ready_to_destroy(&self, last: Option<Copy>) -> bool {
            // SAFETY: this worker alone uses the fences, keeping both
            // the device and the outstanding copies' resources alive.
            let wait = |fence| unsafe { self.device.wait_for_fences(&[fence], true, u64::MAX) };
            self.acquisition.signal_settled(|| wait(self.acquired))
                && last.is_none_or(|copy| {
                    self.finished(&copy) || matches!(wait(self.images[copy.image].fence), Ok(()) | Err(vk::Result::ERROR_DEVICE_LOST))
                })
        }

        /// The presenter ended: its objects go once the second queue is
        /// idle (`drop`), at once as a rule. Where the last copy is still
        /// queued after a second (`wait`: the GPU hung short of a loss), a
        /// thread of its own waits for the queue, with what the queued
        /// copies use, which `self` keeps: the frames' textures, the
        /// surface and the device. The pacing thread ends meanwhile, and
        /// the render thread, which joins it (`Presenter::drop`), is not
        /// held until the GPU answers: frame generation goes off with the
        /// setting, a minimised window or video memory refused, and the
        /// window is then to show the frames as they are drawn. Where no
        /// thread can be made for it, the objects are kept for good
        /// rather than waited for here, and the second queue stays theirs
        /// (`ENDING`).
        pub(super) fn retire(mut self, last: Option<Copy>) {
            use std::sync::atomic::Ordering;
            // After an interrupted presentation even the acquire signal
            // can be pending. Move all remaining waits off the join path.
            if !self.failed() {
                let through = last.is_none_or(|copy| {
                    self.wait(&copy);
                    self.finished(&copy)
                });
                if through && !end_apart() {
                    return;
                }
                if !through {
                    log::warn!("frame gen: a copy is still queued on the second queue, its end is waited for apart");
                }
            }
            ENDING.fetch_add(1, Ordering::AcqRel);
            // handed over once the thread runs: moved into its closure, a
            // thread that cannot be made would drop it here, and wait for
            // the queue on this thread after all
            let (hand, taken) = std::sync::mpsc::sync_channel::<RawPresent>(1);
            let ended = std::thread::Builder::new().name("frame gen end".into()).spawn(move || {
                if let Ok(raw) = taken.recv() {
                    if !raw.ready_to_destroy(last) {
                        log::warn!("frame gen: fence completion still uncertain, keeping the presenter");
                        std::mem::forget(raw);
                        return;
                    }
                    // wgpu-hal waits on the entire device during a surface
                    // reconfiguration. Serialize that with the final queue
                    // drain, never holding the lock across the fence waits.
                    let _swapchain = crate::present::SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
                    drop(raw);
                }
                ENDING.fetch_sub(1, Ordering::AcqRel);
            });
            match ended {
                Ok(_) => {
                    if let Err(e) = hand.send(self) {
                        std::mem::forget(e.0);
                    }
                }
                // (kept even with the last copy through: its fence says
                // nothing of the present queued after it)
                Err(e) => {
                    log::warn!("frame gen: no thread to wait for the second queue ({e}), its objects are kept");
                    std::mem::forget(self);
                }
            }
        }
    }

    impl Drop for RawPresent {
        fn drop(&mut self) {
            // SAFETY: once the queue is idle nothing of ours is in use.
            unsafe {
                let _ = self.device.queue_wait_idle(self.queue);
                self.drop_images();
                self.device.destroy_fence(self.acquired, None);
                self.device.destroy_command_pool(self.pool, None);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const COPY: Copy = Copy {
            image: 2,
            uses: 7,
            generation: 1,
        };

        fn retry(state: &mut Acquisition) -> Result<(Copy, bool), vk::Result> {
            state.present(
                || Ok(2),
                || Ok(()),
                |index| {
                    assert_eq!(index, 2);
                    Ok((COPY, vk::Semaphore::null()))
                },
                |index, _| {
                    assert_eq!(index, 2);
                    Ok(true) // SUBOPTIMAL still presented
                },
            )
        }

        fn cannot_reacquire(state: &mut Acquisition) {
            let before = *state;
            let result = state.present(
                || panic!("reset of the acquire fence"),
                || unreachable!(),
                |_| unreachable!(),
                |_, _| unreachable!(),
            );
            assert_eq!(result, Err(vk::Result::ERROR_OUT_OF_DATE_KHR));
            assert_eq!(*state, before);
        }

        #[test]
        fn timeout_before_an_image_needs_no_retirement() {
            let mut state = Acquisition::Idle;
            let result = state.present(
                || Err(vk::Result::TIMEOUT),
                || unreachable!(),
                |_| unreachable!(),
                |_, _| unreachable!(),
            );
            assert_eq!(result, Err(vk::Result::TIMEOUT));
            assert!(!state.reconfigure(vk::Result::TIMEOUT));
            assert!(state.reconfigure(vk::Result::ERROR_OUT_OF_DATE_KHR));
            assert_eq!(retry(&mut state), Ok((COPY, false)));
            assert_eq!(state, Acquisition::Idle);
        }

        #[test]
        fn late_acquire_signal_is_waited_before_destroying_the_fence() {
            let mut state = Acquisition::Idle;
            let result = state.present(|| Ok(2), || Err(vk::Result::TIMEOUT), |_| unreachable!(), |_, _| unreachable!());
            assert_eq!(result, Err(vk::Result::TIMEOUT));
            assert_eq!(state, Acquisition::Waiting(2));
            assert!(state.reconfigure(vk::Result::TIMEOUT));
            cannot_reacquire(&mut state);
            assert!(!state.signal_settled(|| Err(vk::Result::TIMEOUT)));
            assert!(!state.signal_settled(|| Err(vk::Result::ERROR_OUT_OF_HOST_MEMORY)));
            assert!(state.signal_settled(|| Ok(())));
            assert!(state.signal_settled(|| Err(vk::Result::ERROR_DEVICE_LOST)));
            // Resize/recovery starts with a fresh swapchain and fence.
            let mut next = Acquisition::Idle;
            assert_eq!(retry(&mut next), Ok((COPY, false)));
            cannot_reacquire(&mut state);
        }

        #[test]
        fn prior_copy_timeout_or_refused_submission_retires_the_image_without_a_new_copy() {
            for error in [
                vk::Result::TIMEOUT,
                vk::Result::ERROR_OUT_OF_DEVICE_MEMORY,
                vk::Result::ERROR_DEVICE_LOST,
            ] {
                let mut state = Acquisition::Idle;
                let result = state.present(|| Ok(2), || Ok(()), |_| Err(error), |_, _| unreachable!());
                assert_eq!(result, Err(error));
                assert_eq!(state, Acquisition::Available(2));
                assert!(state.signal_settled(|| panic!("the acquire fence was already signalled")));
                assert_eq!(state.submitted(), None);
                assert_eq!(state.reconfigure(error), error != vk::Result::ERROR_DEVICE_LOST);
                cannot_reacquire(&mut state);
            }
        }

        #[test]
        fn a_present_never_enqueued_keeps_the_submitted_copy_until_retirement() {
            let mut state = Acquisition::Idle;
            let result = state.present(
                || Ok(2),
                || Ok(()),
                |_| Ok((COPY, vk::Semaphore::null())),
                |_, _| Err(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY),
            );
            assert_eq!(result, Err(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY));
            assert_eq!(state.submitted(), Some(COPY));
            assert!(state.reconfigure(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY));
            cannot_reacquire(&mut state);
        }

        #[test]
        fn a_rejected_present_gave_its_image_back() {
            for error in [
                vk::Result::ERROR_OUT_OF_DATE_KHR,
                vk::Result::ERROR_SURFACE_LOST_KHR,
                vk::Result::ERROR_FULL_SCREEN_EXCLUSIVE_MODE_LOST_EXT,
            ] {
                let mut state = Acquisition::Idle;
                let result = state.present(|| Ok(2), || Ok(()), |_| Ok((COPY, vk::Semaphore::null())), |_, _| Err(error));
                assert_eq!(result, Ok((COPY, true)), "{error:?}: shown by nobody, but through");
                assert_eq!(state, Acquisition::Idle, "{error:?}");
                assert!(state.reconfigure(error), "the same from the acquire");
                assert_eq!(retry(&mut state), Ok((COPY, false)));
            }
        }

        #[test]
        fn the_faults_asked_for_are_read() {
            assert_eq!(faults("outdated:300, timeout:900"), [(300, Fault::Outdated), (900, Fault::Timeout)]);
            assert_eq!(faults("lost:3,outdated,timeout:x,timeout:7"), [(7, Fault::Timeout)]);
            assert_eq!(faults(""), []);
        }
    }
}

/// The copies and presents on a second command queue, raw Metal through
/// wgpu-hal's handles: the layer's own drawables, which wgpu takes none of
/// while the pacing thread presents, and the frames' images, read once
/// wgpu's queue is through them.
#[cfg(target_os = "macos")]
mod raw {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::ProtocolObject;
    use objc2_foundation::NSString;
    use objc2_metal::{
        MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue, MTLDevice, MTLDrawable, MTLLibrary, MTLLoadAction,
        MTLPixelFormat, MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
        MTLRenderPipelineState, MTLStoreAction, MTLTexture,
    };
    use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use wgpu::hal::api::Metal;

    /// The frame's image drawn over the whole drawable, pixel for pixel
    /// (the layer's drawables are framebuffer-only: a blit cannot write
    /// them).
    const COPY: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct Corner { float4 position [[position]]; };
vertex Corner copy_vertex(uint index [[vertex_id]]) {
    float2 p = float2((index << 1) & 2, index & 2);
    Corner corner;
    corner.position = float4(p * 2.0 - 1.0, 0.0, 1.0);
    return corner;
}
fragment float4 copy_fragment(Corner in [[stage_in]], texture2d<float> image [[texture(0)]]) {
    return image.read(uint2(in.position.xy));
}
"#;

    /// How long copies took from their start to their end on the GPU
    /// (ms), each with the lead it was started with: Metal says so itself
    /// as each ends, on a thread of its own ([`time_end`]), and the pacing
    /// thread takes what has come.
    pub(super) type Times = Arc<Mutex<Vec<(f32, f32)>>>;

    /// The host time (s): the clock of Metal's `GPUEndTime`.
    /// 0 if the clock cannot be read: the handler's own time stands then
    /// (`copy_delay`).
    fn host_now() -> f64 {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: reads a clock into a local value.
        if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut t) } != 0 {
            return 0.0;
        }
        t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
    }

    /// A copy committed on the second queue, to check later without
    /// blocking: its number.
    #[derive(Clone, Copy)]
    pub(super) struct Copy(u64);

    type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
    type Commands = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

    pub(super) struct RawPresent {
        layer: Retained<CAMetalLayer>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
        pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
        format: MTLPixelFormat,
        size: (u32, u32),
        /// The real frames' and the generated frames' images, by slot.
        reals: [Texture; super::SLOTS],
        composed: [Texture; super::SLOTS],
        /// (the textures and the layer's surface alive as long as their
        /// handles are used)
        _textures: Vec<wgpu::Texture>,
        _surface: Arc<wgpu::Surface<'static>>,
        /// The copies not seen through yet, oldest first.
        copies: VecDeque<(u64, Commands)>,
        count: u64,
        logged: bool,
        /// When the display showed each frame (`generated`, the host time
        /// in seconds, 0 for one it never showed), for the statistics.
        shown: Option<Arc<Mutex<Vec<(bool, f64)>>>>,
        /// Time spent getting drawables (ms), for the statistics.
        pub(super) acquire_ms: f32,
        /// A copy ended with an error (`failed`).
        failed: bool,
        /// The next copy is timed (`time_next`, with its lead), and the
        /// timed copies' times not taken yet.
        timed: Option<f32>,
        times: Times,
    }

    // SAFETY: the Metal objects are used by the pacing thread alone once
    // made, the queue included (wgpu has its own); Metal's devices, queues
    // and layers may be used from any thread.
    unsafe impl Send for RawPresent {}

    fn through(commands: &Commands) -> bool {
        let status = commands.status();
        status == MTLCommandBufferStatus::Completed || status == MTLCommandBufferStatus::Error
    }

    /// Of the copies' states, oldest first: how many at the front are
    /// through, and whether one of those failed.
    pub(super) fn retired(copies: impl IntoIterator<Item = MTLCommandBufferStatus>) -> (usize, bool) {
        let (mut through, mut failed) = (0, false);
        for status in copies {
            match status {
                MTLCommandBufferStatus::Completed => {}
                MTLCommandBufferStatus::Error => failed = true,
                _ => break,
            }
            through += 1;
        }
        (through, failed)
    }

    /// `commands`, not committed yet, say into `times` how long after
    /// `started` the GPU ended them: nobody waits for them (Metal's own
    /// wait, `waitUntilCompleted`, has no limit, and a copy the GPU never
    /// finishes held the pacing thread there for good; a wait with a limit
    /// still held it for that long). Commands that fail, or never end,
    /// give no time.
    pub(super) fn time_end(commands: &Commands, started: std::time::Instant, lead: f32, times: &Times) {
        let times = times.clone();
        let handler = block2::RcBlock::new(move |commands: std::ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
            // SAFETY: Metal calls the handler with its command buffer.
            let commands = unsafe { commands.as_ref() };
            let completed = commands.status() == MTLCommandBufferStatus::Completed;
            if completed && let Ok(mut times) = times.lock() {
                // (to the GPU's own end, not to this call)
                let elapsed = started.elapsed().as_secs_f32() * 1000.0;
                times.push((super::copy_delay(elapsed, host_now(), commands.GPUEndTime()), lead));
            }
        });
        // SAFETY: the command buffer copies the block, and is not committed
        // yet (a handler cannot be added after).
        unsafe { commands.addCompletedHandler(block2::RcBlock::as_ptr(&handler)) };
    }

    /// The pipeline that draws a frame's image into a drawable of `format`.
    pub(super) fn copy_pipeline(
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, String> {
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(COPY), None)
            .map_err(|e| e.localizedDescription().to_string())?;
        let function = |name: &str| {
            library
                .newFunctionWithName(&NSString::from_str(name))
                .ok_or_else(|| format!("no {name} in the shader"))
        };
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setVertexFunction(Some(&*function("copy_vertex")?));
        descriptor.setFragmentFunction(Some(&*function("copy_fragment")?));
        // SAFETY: the first colour attachment always exists.
        unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(format);
        device
            .newRenderPipelineStateWithDescriptor_error(&descriptor)
            .map_err(|e| e.localizedDescription().to_string())
    }

    impl RawPresent {
        pub(super) fn new(
            device: &wgpu::Device,
            surface: Arc<wgpu::Surface<'static>>,
            size: (u32, u32),
            reals: [wgpu::Texture; super::SLOTS],
            composed: [wgpu::Texture; super::SLOTS],
        ) -> Option<RawPresent> {
            // SAFETY: the handles are retained here; the device and the
            // surface outlive the presenter (the renderer drops it first).
            let (raw_device, layer): (Retained<ProtocolObject<dyn MTLDevice>>, _) = unsafe {
                let device = device.as_hal::<Metal>()?;
                let surface = surface.as_hal::<Metal>()?;
                let layer = surface.render_layer().lock().clone();
                (device.raw_device().clone(), layer)
            };
            let refused = |what: &str, why: String| {
                log::warn!("frame gen: no second queue for the presents ({what}: {why})");
            };
            let format = layer.pixelFormat();
            let queue = raw_device.newCommandQueue()?;
            queue.setLabel(Some(&NSString::from_str("frame gen present")));
            let pipeline = copy_pipeline(&raw_device, format).map_err(|e| refused("its pipeline", e)).ok()?;
            // SAFETY: the textures are kept alive by `_textures`.
            let raw = |t: &wgpu::Texture| -> Option<Texture> { unsafe { t.as_hal::<Metal>().map(|h| Retained::from(h.raw_handle())) } };
            let mut images = Vec::with_capacity(super::SLOTS * 2);
            for texture in reals.iter().chain(&composed) {
                let image = raw(texture)?;
                // (drawn as it is: the same encoding on both sides)
                if image.pixelFormat() != format {
                    refused("its images", format!("{:?} for a layer of {format:?}", image.pixelFormat()));
                    return None;
                }
                images.push(image);
            }
            let composed_images: [Texture; super::SLOTS] = std::array::from_fn(|i| images[super::SLOTS + i].clone());
            let real_images: [Texture; super::SLOTS] = std::array::from_fn(|i| images[i].clone());
            let mut textures: Vec<wgpu::Texture> = reals.into_iter().collect();
            textures.extend(composed);
            Some(RawPresent {
                layer,
                queue,
                pipeline,
                format,
                size,
                reals: real_images,
                composed: composed_images,
                _textures: textures,
                _surface: surface,
                copies: VecDeque::new(),
                count: 0,
                logged: false,
                shown: super::stats_logged().then(Default::default),
                acquire_ms: 0.0,
                failed: false,
                timed: None,
                times: Times::default(),
            })
        }

        /// The next copy (`show`), started `lead` ms before its aim, is
        /// timed from its start to its end on the GPU; its time comes with
        /// `take_times` once it has ended.
        pub(super) fn time_next(&mut self, lead: f32) {
            self.timed = Some(lead);
        }

        /// The times of the timed copies that ended since the last call
        /// (ms), each with its lead.
        pub(super) fn take_times(&mut self) -> Vec<(f32, f32)> {
            self.times.lock().map(|mut times| std::mem::take(&mut *times)).unwrap_or_default()
        }

        /// One frame drawn into a drawable of the layer and presented on
        /// the second queue; its copy's number.
        pub(super) fn show(&mut self, generated: bool, slot: usize, lost: &crate::device_lost::DeviceLost) -> Option<Copy> {
            // (asked for this copy alone, shown or not)
            let timed = self.timed.take().map(|lead| (std::time::Instant::now(), lead));
            let _swapchain = crate::present::SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
            // (nothing on a lost device, as on Vulkan)
            if lost.get() || crate::present::main_size() != self.size {
                return None;
            }
            self.pop_through();
            // (covered or on no screen, the layer gives no drawable back and
            // the next one would be waited for; the window's thread says so,
            // AppKit's state being its to read)
            if crate::present::main_covered() {
                return None;
            }
            // (wgpu leaves the wait for a drawable without an end: a second
            // at most here, the swapchain's lock being held)
            self.layer.setAllowsNextDrawableTimeout(true);
            let t = std::time::Instant::now();
            autoreleasepool(|_| {
                let Some(drawable) = self.layer.nextDrawable() else {
                    if !self.logged {
                        log::warn!("frame gen: no drawable for the present");
                        self.logged = true;
                    }
                    return None;
                };
                self.acquire_ms += t.elapsed().as_secs_f32() * 1000.0;
                // (read again: the wait for a drawable can last a second)
                if lost.get() {
                    return None;
                }
                let target = drawable.texture();
                // (a layer configured again since: the render thread makes
                // another presenter for it)
                if (target.width(), target.height()) != (self.size.0 as usize, self.size.1 as usize) || target.pixelFormat() != self.format
                {
                    return None;
                }
                let source = if generated { &self.composed[slot] } else { &self.reals[slot] };
                let pass = MTLRenderPassDescriptor::renderPassDescriptor();
                // SAFETY: the first colour attachment always exists.
                let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
                color.setTexture(Some(&target));
                color.setLoadAction(MTLLoadAction::DontCare);
                color.setStoreAction(MTLStoreAction::Store);
                let commands = self.queue.commandBuffer()?;
                let encoder = commands.renderCommandEncoderWithDescriptor(&pass)?;
                encoder.setRenderPipelineState(&self.pipeline);
                // SAFETY: the pipeline's fragment reads one texture, at
                // index 0, and its vertex makes the three corners itself;
                // wgpu's queue is through the image (the pacing thread
                // waited), and the command buffer retains what it uses.
                unsafe {
                    encoder.setFragmentTexture_atIndex(Some(source), 0);
                    encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
                }
                encoder.endEncoding();
                let drawable: Retained<ProtocolObject<dyn MTLDrawable>> = ProtocolObject::from_retained(drawable);
                if let Some(shown) = &self.shown {
                    let shown = shown.clone();
                    let handler = block2::RcBlock::new(move |drawable: std::ptr::NonNull<ProtocolObject<dyn MTLDrawable>>| {
                        // SAFETY: Metal calls the handler with its drawable.
                        let at = unsafe { drawable.as_ref() }.presentedTime();
                        if let Ok(mut shown) = shown.lock() {
                            shown.push((generated, at));
                        }
                    });
                    // SAFETY: the drawable copies the block.
                    unsafe { drawable.addPresentedHandler(block2::RcBlock::as_ptr(&handler)) };
                }
                commands.presentDrawable(&drawable);
                if let Some((started, lead)) = timed {
                    time_end(&commands, started, lead, &self.times);
                }
                commands.commit();
                self.count += 1;
                self.copies.push_back((self.count, commands));
                Some(Copy(self.count))
            })
        }

        /// The copies that are through leave the list; one that ended
        /// with an error is said once (`failed`).
        fn pop_through(&mut self) {
            let (through, failed) = retired(self.copies.iter().map(|(_, commands)| commands.status()));
            if failed && !self.failed {
                let why = self
                    .copies
                    .iter()
                    .take(through)
                    .find_map(|(_, commands)| commands.error())
                    .map_or_else(|| "no reason given".to_string(), |e| e.localizedDescription().to_string());
                log::warn!("frame gen: a copy failed on the second queue ({why})");
                self.failed = true;
            }
            self.copies.drain(..through);
        }

        /// A copy ended with an error since this queue was made: Metal
        /// shows nothing of such a frame, and the pacing thread ends
        /// (`Presenter::ended`).
        pub(super) fn failed(&mut self) -> bool {
            self.pop_through();
            self.failed
        }

        /// Whether the copy is through, without blocking.
        pub(super) fn finished(&self, copy: &Copy) -> bool {
            self.copies
                .iter()
                .find(|(count, _)| *count == copy.0)
                .is_none_or(|(_, commands)| through(commands))
        }

        /// The times the display showed the frames presented since the
        /// last call (`super::screen_gaps`).
        pub(super) fn take_shown(&mut self) -> Vec<(bool, f64)> {
            self.shown
                .as_ref()
                .and_then(|shown| shown.lock().ok().map(|mut shown| std::mem::take(&mut *shown)))
                .unwrap_or_default()
        }
    }

    impl Drop for RawPresent {
        fn drop(&mut self) {
            // (as wgpu configured it)
            self.layer.setAllowsNextDrawableTimeout(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_the_wait_gave_up_on_teaches_no_delay() {
        // a copy through after 3 ms moves the mean towards it
        let late = late_learnt(1.0, 3.0, true);
        assert!((late - 1.4).abs() < 1e-6, "{late}");
        // the wait's limit is no copy's time: a stalled GPU would start
        // the next copies as early as they can be
        assert_eq!(late_learnt(1.0, 1000.0, false), 1.0);
    }

    /// The pacing thread gone before it released an image (a copy failed
    /// on its queue and ended it, `RawPresent::failed`): a copy still
    /// queued behind the failed one can read that image, so the frame is
    /// given none, and the caller ends the presenter.
    #[test]
    fn a_frame_is_given_no_image_the_ended_pacing_thread_never_released() {
        // released: drawn into
        assert_eq!(image_after_wait(Some(4), 4, 0), ImageFor::Frame);
        assert_eq!(image_after_wait(Some(7), 4, 0), ImageFor::Frame);
        // still held past the wait's limit: drawn aside
        assert_eq!(image_after_wait(Some(3), 4, 1), ImageFor::Aside);
        assert_eq!(image_after_wait(None, 4, 1), ImageFor::Aside);
        // the thread ended first
        assert_eq!(image_after_wait(Some(3), 4, 0), ImageFor::None);
        assert_eq!(image_after_wait(None, 0, 0), ImageFor::None);
    }

    /// A copy the GPU never ends (hung short of a loss) releases no image:
    /// every frame would wait `TARGET_WAIT_LIMIT` and be drawn aside, shown
    /// by nobody, for good. After a second wait in a row the frame is given
    /// no image and the presenter counts as ended: the window presents its
    /// own frames.
    #[test]
    fn a_pacing_queue_that_releases_nothing_ends_after_two_waits() {
        // the first wait to its limit: drawn aside, the queue may recover
        assert_eq!(image_after_wait(Some(3), 4, 1), ImageFor::Aside);
        assert!(!stalled(1));
        // the next frame's too: no image, and the presenter has ended
        assert_eq!(image_after_wait(Some(3), 5, 2), ImageFor::None);
        assert_eq!(image_after_wait(None, 5, 3), ImageFor::None);
        assert!(stalled(2) && stalled(3));
        // released in between (a wait that did not reach its limit counts
        // none): drawn into as ever
        assert_eq!(image_after_wait(Some(5), 5, 0), ImageFor::Frame);
        assert!(!stalled(0));
    }

    /// The frame the pacing thread is on when the presenter goes: its wait
    /// for the GPU, up to `GPU_WAIT_LIMIT`, ends at once, since the render
    /// thread waits for this one.
    #[test]
    fn a_wait_for_the_gpu_ends_when_the_presenter_goes() {
        assert!(wait_goes_on(Duration::ZERO, false));
        assert!(wait_goes_on(GPU_WAIT_LIMIT, false));
        assert!(!wait_goes_on(GPU_WAIT_LIMIT + Duration::from_millis(1), false));
        assert!(!wait_goes_on(Duration::ZERO, true));
        assert!(!wait_goes_on(Duration::from_millis(500), true));
    }

    /// A frame handed over while the presenter went, after the pacing
    /// thread had begun to wait for one, is not shown either: it would ask
    /// for its drawable while the render thread joins this one.
    #[test]
    fn a_frame_handed_over_as_the_presenter_goes_is_not_shown() {
        use std::sync::mpsc::RecvTimeoutError;
        assert!(matches!(received(Ok(7), false), Next::Job(7)));
        assert!(matches!(received(Ok(7), true), Next::End));
        assert!(matches!(received::<u32>(Err(RecvTimeoutError::Timeout), false), Next::Idle));
        assert!(matches!(received::<u32>(Err(RecvTimeoutError::Disconnected), false), Next::End));
    }

    /// The render thread joins the pacing thread when the presenter goes:
    /// each frame still queued then asked for its drawables, a second's
    /// wait each where the layer had none to give.
    #[test]
    fn a_presenter_that_ends_shows_none_of_the_frames_still_queued() {
        let (tx, rx) = std::sync::mpsc::sync_channel(SLOTS);
        let ending = std::sync::atomic::AtomicBool::new(false);
        for frame in 1..=3 {
            tx.send(frame).expect("room for a frame");
        }
        assert!(matches!(next_job(&rx, &ending), Next::Job(1)));
        ending.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(next_job(&rx, &ending), Next::End), "frames 2 and 3 are not taken");
        // (while it runs, a quiet moment is no end, and the frames sent
        // before the sender went are still shown: `ending` is set where
        // they must not be)
        let (tx, rx) = std::sync::mpsc::sync_channel(SLOTS);
        let ending = std::sync::atomic::AtomicBool::new(false);
        assert!(matches!(next_job(&rx, &ending), Next::Idle));
        tx.send(7).expect("room for a frame");
        drop(tx);
        assert!(matches!(next_job(&rx, &ending), Next::Job(7)));
        assert!(matches!(next_job(&rx, &ending), Next::End));
    }

    /// After a GPU loss the pacing thread records nothing more: outside a
    /// Mac the presenter's drop leaves `ending` unset, and the frames still
    /// queued were copied on the lost device, where the drivers faulted
    /// (#6718, #6078).
    #[test]
    fn a_lost_device_shows_none_of_the_frames_still_queued() {
        let (tx, rx) = std::sync::mpsc::sync_channel(SLOTS);
        let ending = std::sync::atomic::AtomicBool::new(false);
        for frame in 1..=3 {
            tx.send(frame).expect("room for a frame");
        }
        assert!(matches!(next_frame(&rx, &ending, false), Next::Job(1)));
        assert!(matches!(next_frame(&rx, &ending, true), Next::End), "frames 2 and 3 are not taken");
        assert!(
            matches!(next_frame(&rx, &ending, true), Next::End),
            "nor later, the sender still there"
        );
        drop(tx);
    }

    #[test]
    fn a_copys_lateness_is_counted_from_the_lead_it_was_started_with() {
        // started 3 ms before its aim, through after 5: 2 ms late, whatever
        // the mean has become since (it gave 80 % of that, and nothing for
        // a copy later than the mean alone)
        assert!((late_by(5.0, 3.0) - 2.0).abs() < 1e-6);
        // through before its aim: not late
        assert_eq!(late_by(2.0, 3.0), 0.0);
        assert_eq!(late_by(4.0, 0.0), 4.0);
    }

    #[test]
    fn a_copys_time_ends_when_the_gpu_ended_it_not_when_its_handler_ran() {
        // the handler ran 6 ms after the copy's start, 1.5 ms after the GPU
        // said it ended (host times in seconds)
        assert!((copy_delay(6.0, 100.0105, 100.009) - 4.5).abs() < 1e-3);
        // no end time from Metal, or one after the handler's own: the
        // handler's time stands
        assert_eq!(copy_delay(6.0, 100.0105, 0.0), 6.0);
        assert_eq!(copy_delay(6.0, 100.0105, 100.02), 6.0);
        // never before its start
        assert_eq!(copy_delay(6.0, 100.5, 100.0), 0.0);
    }

    /// A frame whose image the pacing thread still held past the wait's
    /// limit is drawn aside: it is not handed over, and its image keeps
    /// waiting for the frame the pacing thread holds (drawn into, a copy
    /// still queued on the second queue read the new frame, half drawn).
    #[test]
    fn a_frame_drawn_aside_is_not_handed_over_and_takes_no_image() {
        let mut held = Held::default();
        for frame in 0..SLOTS as u64 {
            assert_eq!(held.before(frame), None);
            assert!(held.handed(frame));
        }
        // frame 3 is drawn into frame 0's image, once the pacing thread is
        // through frame 0
        assert_eq!(held.before(3), Some(0));
        held.aside(3);
        assert!(!held.handed(3), "a frame drawn aside is not presented");
        assert_eq!(held.before(6), Some(0), "its image still waits for the frame held");
        // the frames after it are handed over as before
        assert_eq!(held.before(4), Some(1));
        assert!(held.handed(4));
        assert_eq!(held.before(7), Some(4));
        // (aside for its own frame only)
        held.aside(5);
        assert!(held.handed(8));
    }

    #[test]
    fn the_gaps_on_the_screen_are_between_a_real_frame_and_a_generated_one() {
        // generated, real, generated, real, 4 and 6 ms apart; one never shown
        let shown = vec![(false, 10.010), (true, 10.004), (true, 10.014), (false, 10.020), (true, 0.0)];
        let (real_to_gen, gen_to_real, dropped) = screen_gaps(shown);
        assert_eq!(dropped, 1);
        assert_eq!(real_to_gen.len(), 1);
        assert!((real_to_gen[0] - 4.0).abs() < 1e-2, "{real_to_gen:?}");
        assert_eq!(gen_to_real.len(), 2);
        assert!(gen_to_real.iter().all(|gap| (gap - 6.0).abs() < 1e-2), "{gen_to_real:?}");
        assert_eq!(screen_gaps(Vec::new()), (Vec::new(), Vec::new(), 0));
    }

    /// The second queue's copy shader, written in Metal's own language,
    /// compiles and makes its pipeline for the window's formats (an Apple
    /// GPU: nothing else builds it).
    #[cfg(target_os = "macos")]
    #[test]
    fn the_second_queues_copy_pipeline_is_made_gpu() {
        use objc2_metal::MTLPixelFormat;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        // SAFETY: the device lives to the end of the test.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }.expect("a Metal device");
        for format in [
            MTLPixelFormat::BGRA8Unorm,
            MTLPixelFormat::BGRA8Unorm_sRGB,
            MTLPixelFormat::RGBA8Unorm,
        ] {
            if let Err(e) = raw::copy_pipeline(hal.raw_device(), format) {
                panic!("{format:?}: {e}");
            }
        }
    }

    /// A copy Metal ended with an error is through, like one it completed
    /// (its images go back), and says that the second queue failed: the
    /// pacing thread ends then, and the window presents its own frames. It
    /// was retired like the others, and a queue that kept failing left the
    /// last image shown on the window.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_copy_that_failed_is_through_and_says_so() {
        use objc2_metal::MTLCommandBufferStatus as S;
        assert_eq!(raw::retired([S::Completed, S::Error, S::Committed, S::Error]), (2, true));
        assert_eq!(raw::retired([S::Completed, S::Completed, S::Scheduled]), (2, false));
        // (a copy behind one still running is not looked at yet)
        assert_eq!(raw::retired([S::Committed, S::Error]), (0, false));
        assert_eq!(raw::retired([]), (0, false));
    }

    /// Metal says itself when a copy ended, and how long after its start:
    /// the pacing thread waits for none (its wait for one in sixteen held
    /// it for up to a second behind a stalled GPU). A copy the GPU never
    /// ends (a command buffer never committed) gives no time and holds
    /// nobody.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_copys_end_is_timed_without_waiting_for_it_gpu() {
        use objc2_metal::{MTLCommandBuffer as _, MTLCommandQueue as _, MTLDevice as _};
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        // SAFETY: the device lives to the end of the test.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }.expect("a Metal device");
        let queue = hal.raw_device().newCommandQueue().expect("a command queue");
        let times = raw::Times::default();
        let never = queue.commandBuffer().expect("a command buffer");
        raw::time_end(&never, Instant::now(), 0.0, &times);
        let committed = queue.commandBuffer().expect("a command buffer");
        let started = Instant::now();
        raw::time_end(&committed, started, 2.5, &times);
        committed.commit();
        // (the test waits for the time to come; the pacing thread reads
        // what has come by its next frame)
        while times.lock().expect("the times").is_empty() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let waited = started.elapsed().as_secs_f32() * 1000.0;
        let times = std::mem::take(&mut *times.lock().expect("the times"));
        assert_eq!(times.len(), 1, "one time, the ended copy's: {times:?}");
        assert!((0.0..=waited).contains(&times[0].0), "{times:?} within {waited} ms");
        assert_eq!(times[0].1, 2.5, "with the lead it was started with");
    }

    #[test]
    fn the_statistics_keep_no_sample_the_log_will_not_take() {
        let start = Instant::now();
        let frames = |logged: bool| {
            let mut stats = Stats::default();
            for i in 0..1000u32 {
                stats.presented(start + Duration::from_millis(u64::from(i) * 8), i % 2 == 1, logged);
                stats.late(0.5, logged);
            }
            stats
        };
        // (nothing empties them then: `log` writes nothing)
        let unlogged = frames(false);
        assert!(unlogged.real_to_gen.is_empty() && unlogged.gen_to_real.is_empty() && unlogged.late.is_empty());
        assert_eq!((unlogged.real, unlogged.generated), (0, 0));
        let logged = frames(true);
        assert_eq!(
            (logged.real_to_gen.len(), logged.gen_to_real.len(), logged.late.len()),
            (500, 499, 1000)
        );
        assert_eq!((logged.real, logged.generated), (500, 500));
        assert!(
            logged
                .real_to_gen
                .iter()
                .chain(&logged.gen_to_real)
                .all(|gap| (gap - 8.0).abs() < 0.01)
        );
    }

    #[test]
    fn only_vsync_waits_long_for_an_image() {
        for mode in [wgpu::PresentMode::Fifo, wgpu::PresentMode::FifoRelaxed] {
            assert_eq!(acquire_timeout(mode), Duration::from_millis(100));
        }
        for mode in [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate] {
            assert!(acquire_timeout(mode) <= Duration::from_millis(20));
        }
    }
}
