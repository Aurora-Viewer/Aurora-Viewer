//! Apple MetalFX's frame interpolation, on macOS: the generated frame of
//! frame generation (frame_gen.rs), in the place of AMD's interpolation.
//!
//! MetalFX is a framework of macOS itself (`MTLFXFrameInterpolator`, macOS
//! 26 and later on an Apple GPU): nothing of Apple's is shipped with the
//! viewer. The interpolator takes the window's last two scenes before the
//! interface (the same 8-bit images AMD's takes), the depth and the motion
//! of the newer one, and writes the frame half way between them. Frame
//! generation composes the interface over it and its pacing thread shows it
//! before the real frame (frame_gen_present.rs), as on Vulkan.
//!
//! It runs with any anti-aliasing: it needs no temporal scaler (the
//! descriptor's `scaler` is left empty), only the prepass's motion vectors,
//! which the renderer writes while it is on, and the blended faces' own
//! depth and motion, which it draws for it where neither TAA nor FSR asks
//! for them (renderer.rs `BlendMotionReader::FrameGen`).
//!
//! Its inputs are its own copies, drawn in the frame's encoder at the point
//! frame generation takes the scene (`fs_depth_motion`, dlss_motion.wgsl:
//! the depth as it is, the motion in uv without the jitter, the camera's
//! where the prepass drew none). Its work goes into a command buffer of its
//! own (a wgpu encoder opened through wgpu-hal's Metal backend), submitted
//! after the frame's encoders: whatever the frame draws after the scene
//! (the interface, the HUD attachments) cannot change what it reads.
//! wgpu's Metal textures are hazard-tracked, so Metal orders its reads
//! after the passes that wrote them, and the pass that composes the
//! interface after its write.
//!
//! After a cut MetalFX gives the newer scene as it is for a few frames
//! ([`WARM_UP`]): frame generation shows none of them.
//!
//! The depth it is given ends at the far plane it is told: the renderer's
//! has none (an infinite reverse-Z projection), so the inputs' pass brings
//! it to the one of the draw distance ([`near_over_far`]).
//!
//! Why Apple's and not AMD's on a Mac: AMD's interpolation in WGSL runs on
//! Metal, but on an Apple M5 Pro it took 8.8 ms a frame at 3840x1884, as
//! much as the frame itself (94 frames a second drawn without it, 48 drawn
//! and 48 generated with it).
//!
//! Aurora's own feature: Firestorm and the Second Life viewer have no frame
//! generation.

/// Frame generation by MetalFX is wanted: the setting
/// (`RenderSettings::metalfx_fg`), unless `AURORA_METALFX_FG` says otherwise
/// for this run (`1` or `0`); on macOS only.
pub(crate) fn wanted(setting: bool) -> bool {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *ON.get_or_init(|| crate::metalfx::forced_by(std::env::var("AURORA_METALFX_FG").ok().as_deref()));
    cfg!(target_os = "macos") && forced.unwrap_or(setting)
}

/// Whether MetalFX can interpolate frames on this device: what Preferences
/// shows.
pub(crate) fn support_on(device: &wgpu::Device) -> crate::MetalFxSupport {
    imp::support_on(device)
}

/// [`support_on`] with what the renderers met since: an interpolator
/// MetalFX would not make leaves the frames as they are drawn, and
/// Preferences says so.
pub(crate) fn support() -> crate::MetalFxSupport {
    imp::support()
}

/// The frames MetalFX takes after its history is reset, or after it is
/// made, before it interpolates: until then its output is the newer scene
/// as it is. Seen on macOS 27.2 (an Apple M5 Pro): the frame of the reset
/// and the two after it, one less for an interpolator just made.
pub(crate) const WARM_UP: u32 = 3;

/// The near plane over the far one, for the depth MetalFX is given
/// (`fs_depth_motion`, dlss_motion.wgsl): a reverse-Z depth `near / z` less
/// this, over one less this, is the depth of a projection that ends at the
/// far plane. 0, the depth as it is, without two planes in order.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
fn near_over_far(near: f32, far: f32) -> f32 {
    if near > 0.0 && far > near { near / far } else { 0.0 }
}

/// The vertical field of view MetalFX takes, in degrees.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
fn fov_degrees(fov_y: f32) -> f32 {
    fov_y.to_degrees()
}

/// The time between the two frames MetalFX takes, in seconds: the frame's
/// own, held within what a drawn frame lasts (a first frame, a frame after
/// a pause or a clock that went back have none: a sixtieth).
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
fn delta_seconds(delta: f32) -> f32 {
    if delta.is_finite() && delta > 0.0 {
        delta.clamp(1.0 / 1000.0, 1.0)
    } else {
        1.0 / 60.0
    }
}

/// The 8-bit formats of the window's image MetalFX is made for (the scene
/// without its sRGB suffix, frame_gen.rs): `MTLPixelFormat`'s value.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
fn metal_format(format: wgpu::TextureFormat) -> Option<usize> {
    // MTLPixelFormatRGBA8Unorm, MTLPixelFormatBGRA8Unorm
    match format {
        wgpu::TextureFormat::Rgba8Unorm => Some(70),
        wgpu::TextureFormat::Bgra8Unorm => Some(80),
        _ => None,
    }
}

/// The frame's values.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub(crate) struct Frame<'a> {
    /// This frame's scene before the interface, and the frame before's, at
    /// the display size.
    pub color: &'a wgpu::Texture,
    pub prev_color: &'a wgpu::Texture,
    /// Where the frame between them is written.
    pub output: &'a wgpu::Texture,
    /// Reverse-Z depth, at the render size.
    pub depth: &'a wgpu::TextureView,
    /// The prepass's motion (zw), when it wrote it this frame.
    pub motion: Option<&'a wgpu::TextureView>,
    /// This frame's unjittered clip space to the last frame's.
    pub reproj: glam::Mat4,
    /// Where the jitter moved the image, in render pixels (y down).
    pub jitter: glam::Vec2,
    pub near: f32,
    pub far: f32,
    /// The vertical field of view, in radians.
    pub fov_y: f32,
    /// Seconds since the frame before.
    pub delta: f32,
    /// Nothing of the frames before is kept (a camera cut).
    pub reset: bool,
}

pub(crate) use imp::{Interpolation, Maker};

#[cfg(target_vendor = "apple")]
mod imp {
    use super::Frame;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, ProtocolObject};
    use objc2_metal_fx::{MTLFXFrameInterpolator, MTLFXFrameInterpolatorBase, MTLFXFrameInterpolatorDescriptor};
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use wgpu::hal::api::Metal;

    const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
    const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

    /// What the device that opened last allows ([`support_on`]): 0 unknown,
    /// 1 ready, 2 not on this GPU or macOS.
    static DEVICE: AtomicU8 = AtomicU8::new(0);
    /// The last interpolator asked for could not be made. Cleared when
    /// MetalFX is asked for another (`Maker::interpolator`) and by the next
    /// interpolation made.
    static FAILED: AtomicBool = AtomicBool::new(false);

    pub(crate) fn support_on(device: &wgpu::Device) -> crate::MetalFxSupport {
        // the class is in MetalFX from macOS 26 on: asked for by name, since
        // a message to a class the system lacks ends the viewer
        let class = AnyClass::get(c"MTLFXFrameInterpolatorDescriptor").is_some();
        // SAFETY: the hal device is only borrowed for this call; the class
        // method reads the device's capabilities and changes nothing.
        let supported = class
            && unsafe { device.as_hal::<Metal>() }
                .is_some_and(|hal| unsafe { MTLFXFrameInterpolatorDescriptor::supportsDevice(hal.raw_device()) });
        DEVICE.store(if supported { 1 } else { 2 }, Ordering::Relaxed);
        FAILED.store(false, Ordering::Relaxed);
        support()
    }

    pub(crate) fn support() -> crate::MetalFxSupport {
        match DEVICE.load(Ordering::Relaxed) {
            1 if FAILED.load(Ordering::Relaxed) => crate::MetalFxSupport::Failed,
            1 => crate::MetalFxSupport::Ready,
            _ => crate::MetalFxSupport::NoDevice,
        }
    }

    /// Said by the renderer's thread alone. A worker only warns: one that
    /// ends after its renderer went (a GPU lost) would mark the device that
    /// replaced it, whose [`support_on`] has cleared the mark since.
    fn failed(why: &str) {
        warn(why);
        FAILED.store(true, Ordering::Relaxed);
    }

    fn warn(why: &str) {
        log::warn!("MetalFX frame interpolation: {why}: no frame generated");
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct MotionU {
        reproj: [[f32; 4]; 4],
        jitter_uv: [f32; 2],
        motion_on: f32,
        near_over_far: f32,
    }

    /// The MetalFX object, reached only through `&mut` or by value: its
    /// setters are not thread-safe. Made on the [`Maker`]'s worker thread,
    /// then used by the renderer's thread. With it, the pipeline of the
    /// inputs' pass, made by the same worker ([`inputs_pipeline`]).
    pub(crate) struct Interpolator(Retained<ProtocolObject<dyn MTLFXFrameInterpolator>>, wgpu::RenderPipeline);

    // SAFETY: a Metal object may be used from any thread, one at a time;
    // `Interpolator` gives the object out only through `&mut self`, so a
    // shared reference on another thread can do nothing with it.
    unsafe impl Send for Interpolator {}
    // SAFETY: as above; `&Interpolator` only retains the object again
    // (`share`), and Objective-C's retain count is atomic.
    unsafe impl Sync for Interpolator {}

    impl Interpolator {
        fn share(&self) -> Interpolator {
            Interpolator(self.0.clone(), self.1.clone())
        }
    }

    /// The pipeline of the inputs' pass (dlss_motion.wgsl), its fragment
    /// entry named, or why the device refused it. The driver compiles it:
    /// 105 to 152 ms on an Apple M5 Pro the first time Metal sees the
    /// shader, under a millisecond once it is in Metal's cache, so the
    /// [`Maker`]'s worker makes it, not a frame. The device's refusals of
    /// the shader and the pipeline count (Metal's compiler among them): a
    /// pipeline it refused, set in the frame's encoder, has the whole frame
    /// rejected, a black window, where only the generated frames are to be
    /// left out.
    fn inputs_pipeline(device: &wgpu::Device, entry: &str) -> Result<wgpu::RenderPipeline, String> {
        let (pipeline, refused) = crate::gpu_alloc::scoped_error(device, || {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("MetalFX frame interpolation inputs"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_motion.wgsl").into()),
            });
            use crate::pipeline_cache::CachedPipelines as _;
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some("MetalFX frame interpolation inputs"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(MOTION_FORMAT.into())],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        match refused {
            Some(why) => Err(why),
            None => Ok(pipeline),
        }
    }

    /// The render and display sizes an interpolator is made for, and the
    /// format of the images it reads and writes.
    type Sizes = ((u32, u32), (u32, u32), wgpu::TextureFormat);

    /// Makes the interpolators on a worker thread: MetalFX takes 100 to
    /// 430 ms for each new size or format on an Apple M5 Pro (the first
    /// time, while it compiles its kernels; a few ms after), which on the
    /// render thread would hold a frame at every step of a window's resize.
    /// The pipeline of the inputs' pass is made there with it.
    /// No frame is generated until it is there. One is made at a time; the
    /// last one made is kept, and serves again when the targets are made
    /// anew at its sizes.
    #[derive(Default)]
    pub(crate) struct Maker {
        /// the sizes the worker is at, its answer to come, and whether
        /// its request is left since it started: other sizes asked, or
        /// frame generation off
        working: Option<(Sizes, std::sync::mpsc::Receiver<Option<Interpolator>>, bool)>,
        /// the fragment entry of the inputs' pass, when it is not the
        /// shader's own (tests)
        inputs: Option<&'static str>,
        made: Option<(Sizes, Interpolator)>,
        /// sizes MetalFX or the viewer refused: not asked again until
        /// other sizes are
        refused: Option<Sizes>,
    }

    impl Maker {
        /// The interpolator for `render` shown at `display` in `format`
        /// once it is made; until then None, its making started (or the one
        /// in progress let finish first).
        pub(crate) fn interpolator(
            &mut self,
            device: &wgpu::Device,
            render: (u32, u32),
            display: (u32, u32),
            format: wgpu::TextureFormat,
        ) -> Option<Interpolator> {
            let sizes = (render, display, format);
            let mut stopped = false;
            if let Some((at, rx, left)) = &mut self.working {
                *left |= *at != sizes;
                let (at, left) = (*at, *left);
                match rx.try_recv() {
                    Ok(Some(made)) => self.made = Some((at, made)),
                    // refused for a request left while it was made
                    // (other sizes asked, frame generation off): not kept,
                    // were the sizes come back to since, so that they are
                    // asked again
                    Ok(None) if left => {}
                    Ok(None) => {
                        // (the worker has warned of it)
                        FAILED.store(true, Ordering::Relaxed);
                        self.refused = Some(at);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        failed("its worker thread stopped");
                        stopped = true;
                    }
                }
                self.working = None;
            }
            // a refusal lasts while its sizes are the ones asked: others
            // end it, so that coming back to them asks again; what refused
            // them, the video memory or a thread, can be gone
            if self.refused.is_some_and(|refused| refused != sizes) {
                self.refused = None;
            }
            // (before the one kept: the viewer refuses sizes MetalFX made an
            // interpolator for, which is still the one kept)
            if self.refused.is_some() {
                return None;
            }
            if let Some((at, made)) = &self.made
                && *at == sizes
            {
                return Some(made.share());
            }
            if super::support() != crate::MetalFxSupport::NoDevice {
                // MetalFX is asked anew (other sizes, or the same once
                // frame generation was off): this request has not failed,
                // and Preferences said it had while it was made. Not the
                // retry after a worker that stopped, said to have failed
                // until an interpolation is made.
                if !stopped {
                    FAILED.store(false, Ordering::Relaxed);
                }
                self.start(device, sizes);
            }
            None
        }

        /// The sizes given refused by the viewer ([`Interpolation::new`]):
        /// no frame is generated until they change.
        pub(crate) fn refuse(&mut self, render: (u32, u32), display: (u32, u32), format: wgpu::TextureFormat) {
            self.refused = Some((render, display, format));
        }

        /// Frame generation went off: a refusal ends with it, and its
        /// sizes are asked again once it is on. It goes off a while when
        /// the video memory refused something (frame_gen.rs
        /// `memory_settled`), this interpolation's textures among them,
        /// and the memory can be free by then.
        pub(crate) fn ask_again(&mut self) {
            self.refused = None;
            // (nor the refusal of a worker still at it: an interpolator it
            // makes is kept all the same)
            if let Some((_, _, left)) = &mut self.working {
                *left = true;
            }
        }

        /// A maker whose inputs' pass has the fragment entry named: one
        /// the shader lacks stands for a pipeline the device refuses.
        #[cfg(test)]
        pub(crate) fn with_inputs(entry: &'static str) -> Self {
            Self {
                inputs: Some(entry),
                ..Self::default()
            }
        }

        /// A maker whose worker is at the sizes given, and the worker's
        /// end: what MetalFX answers is sent by hand (tests).
        #[cfg(test)]
        pub(crate) fn making(
            render: (u32, u32),
            display: (u32, u32),
            format: wgpu::TextureFormat,
        ) -> (Self, std::sync::mpsc::Sender<Option<Interpolator>>) {
            let (tx, rx) = std::sync::mpsc::channel();
            let maker = Self {
                working: Some(((render, display, format), rx, false)),
                ..Self::default()
            };
            (maker, tx)
        }

        fn start(&mut self, device: &wgpu::Device, sizes: Sizes) {
            let (render, display, format) = sizes;
            let Some(pixel) = super::metal_format(format) else {
                failed(&format!("the window's format {format:?} is not one it is made for"));
                self.refused = Some(sizes);
                return;
            };
            // SAFETY: the hal device is only borrowed to retain the
            // MTLDevice, which is thread-safe (MTLDevice: Send + Sync) and
            // outlives the worker through that retain.
            let Some(raw) = (unsafe { device.as_hal::<Metal>().map(|hal| Retained::from(hal.raw_device())) }) else {
                self.refused = Some(sizes);
                return;
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let (device, entry) = (device.clone(), self.inputs.unwrap_or("fs_depth_motion"));
            let spawned = std::thread::Builder::new().name("aurora-metalfx-fg".into()).spawn(move || {
                let started = std::time::Instant::now();
                // SAFETY: a descriptor of plain numbers and formats the
                // device accepts (checked on an Apple M5 Pro: BGRA8Unorm and
                // RGBA8Unorm colour and output, Depth32Float depth,
                // RG16Float motion, at one size and at a display twice the
                // render size), on a system that has the class
                // (`support_on`)
                let made = unsafe {
                    let d = MTLFXFrameInterpolatorDescriptor::new();
                    let pixel = objc2_metal::MTLPixelFormat(pixel);
                    d.setColorTextureFormat(pixel);
                    d.setOutputTextureFormat(pixel);
                    d.setDepthTextureFormat(objc2_metal::MTLPixelFormat::Depth32Float);
                    d.setMotionTextureFormat(objc2_metal::MTLPixelFormat::RG16Float);
                    d.setInputWidth(render.0 as usize);
                    d.setInputHeight(render.1 as usize);
                    d.setOutputWidth(display.0 as usize);
                    d.setOutputHeight(display.1 as usize);
                    d.newFrameInterpolatorWithDevice(&raw)
                };
                if made.is_none() {
                    warn(&format!("no interpolator for {render:?} to {display:?}"));
                }
                let made = made.and_then(|made| match inputs_pipeline(&device, entry) {
                    Ok(pipeline) => Some(Interpolator(made, pipeline)),
                    Err(why) => {
                        warn(&format!("the device refused its inputs' pass ({why})"));
                        None
                    }
                });
                if made.is_some() {
                    log::info!(
                        "MetalFX frame interpolation: interpolator {}x{} to {}x{} {format:?} and its inputs' pass made in {} ms",
                        render.0,
                        render.1,
                        display.0,
                        display.1,
                        started.elapsed().as_millis()
                    );
                }
                // (the renderer gone meanwhile: nobody to receive it)
                let _ = tx.send(made);
            });
            match spawned {
                Ok(_) => self.working = Some((sizes, rx, false)),
                Err(e) => {
                    failed(&format!("its worker thread did not start ({e})"));
                    self.refused = Some(sizes);
                }
            }
        }
    }

    /// The interpolator of one render and display size, with the depth and
    /// the motion it reads.
    pub(crate) struct Interpolation {
        raw: Interpolator,
        queue: wgpu::Queue,
        render: (u32, u32),
        display: (u32, u32),
        /// the inputs' pass writes these two (dlss_motion.wgsl
        /// `fs_depth_motion`)
        motion: (wgpu::Texture, wgpu::TextureView),
        depth: (wgpu::Texture, wgpu::TextureView),
        pipeline: wgpu::RenderPipeline,
        buffer: wgpu::Buffer,
        /// the prepass's motion while it writes none
        no_motion: wgpu::TextureView,
        /// `AURORA_METALFX_JITTER`, read once (metalfx.rs)
        flip: String,
    }

    impl Interpolation {
        /// MetalFX interpolating `render` shown at `display` with
        /// `interpolator`, made for those sizes ([`Maker::interpolator`]);
        /// None, and no frame is generated, when it asks for texture usages
        /// the viewer's lack, the video memory refused its textures or the
        /// device the pass that draws its inputs (the log says why).
        pub(crate) fn new(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            interpolator: Interpolator,
            render: (u32, u32),
            display: (u32, u32),
            usages: (wgpu::TextureUsages, wgpu::TextureUsages),
        ) -> Option<Self> {
            let (scene, output) = usages;
            let read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            // SAFETY: plain reads of the interpolator's properties
            let needs = unsafe {
                let i = &interpolator.0;
                [
                    (i.colorTextureUsage().0, scene),
                    (i.depthTextureUsage().0, read),
                    (i.motionTextureUsage().0, read),
                    (i.outputTextureUsage().0, output),
                ]
            };
            if let Some((need, _)) = needs.iter().find(|(need, given)| need & !crate::metalfx::metal_usage(*given) != 0) {
                failed(&format!("it asks for texture usages {need:#x} the viewer's textures lack"));
                return None;
            }
            let texture = |label, size: (u32, u32), format| {
                let t = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: read,
                    view_formats: &[],
                });
                let v = t.create_view(&Default::default());
                (t, v)
            };
            let ((motion, depth, no_motion), refused) = crate::gpu_alloc::scoped(device, || {
                (
                    texture("MetalFX frame interpolation motion", render, MOTION_FORMAT),
                    texture("MetalFX frame interpolation depth", render, DEPTH_FORMAT),
                    texture("MetalFX frame interpolation no motion", (1, 1), crate::gtao::NORMAL_FORMAT),
                )
            });
            if refused {
                failed("the video memory refused its textures");
                return None;
            }
            // (the device's refusal of the pass's buffer counts too: set
            // in the frame's encoder, it has the whole frame rejected)
            let (buffer, refused) = crate::gpu_alloc::scoped_error(device, || {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("MetalFX frame interpolation inputs"),
                    size: std::mem::size_of::<MotionU>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            });
            if let Some(why) = refused {
                failed(&format!("the device refused its inputs' buffer ({why})"));
                return None;
            }
            FAILED.store(false, Ordering::Relaxed);
            let pipeline = interpolator.1.clone();
            Some(Self {
                raw: interpolator,
                queue: queue.clone(),
                render,
                display,
                motion,
                depth,
                pipeline,
                buffer,
                no_motion: no_motion.1,
                flip: std::env::var("AURORA_METALFX_JITTER").unwrap_or_default(),
            })
        }

        /// The inputs' pass into `encoder`, then MetalFX's work in a command
        /// buffer of its own, to submit after `encoder`'s. None when the
        /// encoder is not a Metal one: no frame is generated.
        pub(crate) fn encode(
            &mut self,
            device: &wgpu::Device,
            encoder: &mut wgpu::CommandEncoder,
            f: &Frame,
        ) -> Option<wgpu::CommandBuffer> {
            let size = glam::Vec2::new(self.render.0 as f32, self.render.1 as f32);
            let u = MotionU {
                reproj: f.reproj.to_cols_array_2d(),
                jitter_uv: (f.jitter / size).to_array(),
                motion_on: if f.motion.is_some() { 1.0 } else { 0.0 },
                near_over_far: super::near_over_far(f.near, f.far),
            };
            self.queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("MetalFX frame interpolation inputs"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(f.depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(f.motion.unwrap_or(&self.no_motion)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.buffer.as_entire_binding(),
                    },
                ],
            });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("MetalFX frame interpolation inputs"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.motion.1,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth.1,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            let mut own = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("MetalFX frame interpolation"),
            });
            let [jx, jy] = crate::metalfx::jitter(f.jitter, &self.flip);
            let [mx, my] = crate::metalfx::motion_scale(self.render);
            // SAFETY: the scenes and the output are frame generation's, the
            // depth and the motion this Interpolation's: wgpu uses each of
            // them in its own passes of this frame or the next (the copy of
            // the scene, the inputs' pass, the pass that composes the
            // interface), and the interpolator keeps a reference of its own
            // to the ones set here until it is given others or let go, which
            // `Drop` holds back until the GPU is through. The hal textures
            // are borrowed only for the setters. The command buffer is
            // `own`'s, opened by `as_hal_mut` with no Metal encoder active,
            // and submitted after `encoder`'s.
            let encoded = unsafe {
                let raw = |t: &wgpu::Texture| t.as_hal::<Metal>().map(|h| Retained::from(h.raw_handle()));
                let (Some(color), Some(prev), Some(depth), Some(motion), Some(output)) = (
                    raw(f.color),
                    raw(f.prev_color),
                    raw(&self.depth.0),
                    raw(&self.motion.0),
                    raw(f.output),
                ) else {
                    return None;
                };
                let i = &self.raw.0;
                i.setColorTexture(Some(&color));
                i.setPrevColorTexture(Some(&prev));
                i.setDepthTexture(Some(&depth));
                i.setMotionTexture(Some(&motion));
                i.setOutputTexture(Some(&output));
                i.setMotionVectorScaleX(mx);
                i.setMotionVectorScaleY(my);
                i.setJitterOffsetX(jx);
                i.setJitterOffsetY(jy);
                i.setDeltaTime(super::delta_seconds(f.delta));
                i.setNearPlane(f.near);
                i.setFarPlane(f.far);
                i.setFieldOfView(super::fov_degrees(f.fov_y));
                i.setAspectRatio(self.display.0 as f32 / self.display.1.max(1) as f32);
                i.setDepthReversed(true);
                i.setShouldResetHistory(f.reset);
                own.as_hal_mut::<Metal, _, _>(|e| {
                    let cmd = e?.raw_command_buffer()?;
                    i.encodeToCommandBuffer(cmd);
                    Some(())
                })
            };
            if encoded.is_none() {
                failed("not a Metal command encoder");
                return None;
            }
            Some(own.finish())
        }
    }

    impl Drop for Interpolation {
        /// The interpolator, and with it the textures it was last given,
        /// kept until the GPU is through what was submitted: wgpu's Metal
        /// command buffers do not retain what they read, and wgpu does not
        /// know of MetalFX's reads (the scene of the frame before).
        fn drop(&mut self) {
            let kept = self.raw.share();
            self.queue.on_submitted_work_done(move || drop(kept));
        }
    }
}

#[cfg(not(target_vendor = "apple"))]
mod imp {
    use super::Frame;

    pub(crate) fn support_on(_: &wgpu::Device) -> crate::MetalFxSupport {
        crate::MetalFxSupport::NotApple
    }

    pub(crate) fn support() -> crate::MetalFxSupport {
        crate::MetalFxSupport::NotApple
    }

    /// No MetalFX outside macOS: never made.
    pub(crate) enum Interpolator {}

    #[derive(Default)]
    pub(crate) struct Maker;

    impl Maker {
        pub(crate) fn interpolator(
            &mut self,
            _: &wgpu::Device,
            _: (u32, u32),
            _: (u32, u32),
            _: wgpu::TextureFormat,
        ) -> Option<Interpolator> {
            None
        }

        pub(crate) fn refuse(&mut self, _: (u32, u32), _: (u32, u32), _: wgpu::TextureFormat) {}

        pub(crate) fn ask_again(&mut self) {}
    }

    pub(crate) enum Interpolation {}

    impl Interpolation {
        pub(crate) fn new(
            _: &wgpu::Device,
            _: &wgpu::Queue,
            interpolator: Interpolator,
            _: (u32, u32),
            _: (u32, u32),
            _: (wgpu::TextureUsages, wgpu::TextureUsages),
        ) -> Option<Self> {
            match interpolator {}
        }

        pub(crate) fn encode(&mut self, _: &wgpu::Device, _: &mut wgpu::CommandEncoder, _: &Frame) -> Option<wgpu::CommandBuffer> {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_of_view_is_given_in_degrees() {
        assert!((fov_degrees(std::f32::consts::FRAC_PI_3) - 60.0).abs() < 1e-4);
    }

    #[test]
    fn the_time_between_two_frames_stays_a_frame_long() {
        assert_eq!(delta_seconds(1.0 / 30.0), 1.0 / 30.0);
        assert_eq!(delta_seconds(0.0), 1.0 / 60.0, "the first frame");
        assert_eq!(delta_seconds(-0.5), 1.0 / 60.0, "a clock that went back");
        assert_eq!(delta_seconds(f32::NAN), 1.0 / 60.0);
        assert_eq!(delta_seconds(30.0), 1.0, "after a pause");
        assert_eq!(delta_seconds(1e-6), 1.0 / 1000.0);
    }

    #[test]
    fn the_depth_ends_at_the_far_plane() {
        let k = near_over_far(0.1, 256.0);
        let depth = |z: f32| ((0.1 / z - k).max(0.0)) / (1.0 - k);
        assert!((depth(0.1) - 1.0).abs() < 1e-6, "the near plane");
        assert!(depth(256.0).abs() < 1e-6, "the far plane");
        assert_eq!(depth(4096.0), 0.0, "past it, and the sky");
        // (the depth of a reverse-Z projection from 0.1 to 256)
        let z = 10.0f32;
        assert!((depth(z) - 0.1 * (256.0 - z) / (z * (256.0 - 0.1))).abs() < 1e-6);
        assert_eq!(near_over_far(0.1, 0.0), 0.0, "no far plane");
        assert_eq!(near_over_far(0.0, 256.0), 0.0);
    }

    #[test]
    fn only_the_windows_8_bit_formats_are_taken() {
        assert_eq!(metal_format(wgpu::TextureFormat::Bgra8Unorm), Some(80));
        assert_eq!(metal_format(wgpu::TextureFormat::Rgba8Unorm), Some(70));
        assert_eq!(metal_format(wgpu::TextureFormat::Rgba16Float), None);
        assert_eq!(
            metal_format(wgpu::TextureFormat::Bgra8UnormSrgb),
            None,
            "the suffix is taken off first"
        );
    }

    /// A square that moves 20 pixels to the right each frame, its motion
    /// given as the prepass gives it (zw, in uv, since the last frame): the
    /// first frame MetalFX makes is the newer scene as it is, the one after
    /// its warm-up shows the square half way. The test of the motion's sign
    /// and scale, of the warm-up, and of the whole path to MetalFX; skipped
    /// where MetalFX has no frame interpolation (before macOS 26, or not an
    /// Apple GPU).
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_square_that_moves_is_drawn_half_way_gpu() {
        a_square_moves(256);
    }

    /// The same with the world drawn at half the window's size, as under an
    /// upscaler: the depth and the motion are the world's, the scenes the
    /// window's.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_square_that_moves_is_drawn_half_way_in_a_denser_window_gpu() {
        a_square_moves(128);
    }

    /// A device MetalFX interpolates frames on; None, said, where there is
    /// none.
    #[cfg(target_vendor = "apple")]
    fn metalfx_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU adapter");
            return None;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        if support_on(&device) != crate::MetalFxSupport::Ready {
            eprintln!("skipped: no MetalFX frame interpolation on this system");
            return None;
        }
        Some((device, queue))
    }

    /// The interpolator for a window of `side` pixels each way, once the
    /// worker has made it; None when it is not there after ten seconds.
    #[cfg(target_vendor = "apple")]
    fn made(maker: &mut Maker, device: &wgpu::Device, side: u32) -> Option<imp::Interpolator> {
        let started = std::time::Instant::now();
        loop {
            if let Some(made) = maker.interpolator(device, (side, side), (side, side), wgpu::TextureFormat::Bgra8Unorm) {
                return Some(made);
            }
            if started.elapsed() > std::time::Duration::from_secs(10) {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Sizes the viewer refused give no interpolator, though the one made
    /// for them is kept: given again at the next frame, the interpolation
    /// was set up, refused and warned of at every frame.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn refused_sizes_give_no_interpolator_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let mut maker = Maker::default();
        assert!(made(&mut maker, &device, 256).is_some(), "no interpolator after 10 s");
        maker.refuse((256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm);
        assert!(
            maker
                .interpolator(&device, (256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm)
                .is_none(),
            "the sizes are refused, and their interpolator given all the same"
        );
    }

    /// A refusal lasts while its sizes are the ones asked: once others were,
    /// coming back to them asks MetalFX again, since what refused them (the
    /// video memory, a thread that did not start) can be gone.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_refusal_ends_once_other_sizes_are_asked_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let mut maker = Maker::default();
        maker.refuse((256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm);
        assert!(
            maker
                .interpolator(&device, (256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm)
                .is_none(),
            "refused sizes are not asked again while they are the ones wanted"
        );
        assert!(
            made(&mut maker, &device, 128).is_some(),
            "no interpolator at other sizes after 10 s"
        );
        assert!(
            made(&mut maker, &device, 256).is_some(),
            "the sizes refused before are still refused after others were asked"
        );
    }

    /// A failure is shown (Preferences reads [`support`]) while its sizes
    /// are asked and nothing new is: once MetalFX is asked again, for other
    /// sizes or for the same after frame generation was off, that request
    /// has not failed, and the note said it had while it was being made.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_failure_is_shown_until_metalfx_is_asked_again_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let failed = || support() == crate::MetalFxSupport::Failed;
        let refused_at_256 = |device: &wgpu::Device| {
            let (mut maker, tx) = Maker::making((256, 256), (256, 256), format);
            tx.send(None).expect("the maker listens");
            assert!(maker.interpolator(device, (256, 256), (256, 256), format).is_none());
            maker
        };
        // the window resized
        let mut maker = refused_at_256(&device);
        assert!(failed(), "MetalFX refused the sizes asked");
        assert!(maker.interpolator(&device, (256, 256), (256, 256), format).is_none());
        assert!(failed(), "still the sizes asked: still shown");
        assert!(maker.interpolator(&device, (128, 128), (128, 128), format).is_none());
        assert!(!failed(), "shown as failed at sizes MetalFX is only now asked for");
        assert!(made(&mut maker, &device, 128).is_some());
        // frame generation off, then on
        let mut maker = refused_at_256(&device);
        maker.ask_again();
        assert!(failed(), "off: the last request failed and none is made");
        assert!(maker.interpolator(&device, (256, 256), (256, 256), format).is_none());
        assert!(!failed(), "shown as failed while MetalFX is asked again");
        assert!(made(&mut maker, &device, 256).is_some());
    }

    /// A refusal that comes for sizes left while they were being made is
    /// not kept, were they come back to in the meantime: they are asked
    /// again, as after any other sizes.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_refusal_for_sizes_left_meanwhile_is_not_kept_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let (mut maker, worker) = Maker::making((256, 256), (256, 256), format);
        assert!(
            maker.interpolator(&device, (128, 128), (128, 128), format).is_none(),
            "the worker is still at the first sizes"
        );
        worker.send(None).expect("the maker listens");
        assert!(
            made(&mut maker, &device, 256).is_some(),
            "sizes left while they were made, then come back to, are still refused"
        );
    }

    /// A refusal shows in Preferences once its maker takes it, not when the
    /// worker ends: the worker of a renderer gone (a GPU lost) would mark
    /// the device that replaced it.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_refusal_shows_once_its_maker_takes_it_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let (mut maker, worker) = Maker::making((256, 256), (256, 256), format);
        worker.send(None).expect("the maker listens");
        assert_eq!(support(), crate::MetalFxSupport::Ready, "nothing taken yet");
        assert!(maker.interpolator(&device, (256, 256), (256, 256), format).is_none());
        assert_eq!(support(), crate::MetalFxSupport::Failed);
        // (left as the next test finds it)
        support_on(&device);
    }

    /// Frame generation off, a refusal ends: on again, its sizes are asked
    /// again. The video memory that refused them, for which frame
    /// generation goes off a while, can be free by then.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_refusal_ends_once_frame_generation_was_off_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let mut maker = Maker::default();
        maker.refuse((256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm);
        maker.ask_again();
        assert!(
            made(&mut maker, &device, 256).is_some(),
            "the sizes refused before it went off are still refused"
        );
    }

    /// A refusal that comes from before frame generation went off is not
    /// kept either: on again, the sizes are asked afresh.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_refusal_from_before_it_went_off_is_not_kept_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        let (mut maker, worker) = Maker::making((256, 256), (256, 256), wgpu::TextureFormat::Bgra8Unorm);
        maker.ask_again();
        worker.send(None).expect("the maker listens");
        assert!(
            made(&mut maker, &device, 256).is_some(),
            "refused by the worker of before it went off, and not asked again"
        );
    }

    /// The inputs' pass is made with the interpolator, on the worker: the
    /// first frame that had the interpolator compiled the pass itself (105
    /// to 152 ms on an Apple M5 Pro the first time Metal sees the shader).
    /// A pass the device refuses gives no interpolator: drawn in the
    /// frame's encoder, it had the whole frame rejected, a black window,
    /// where frame generation alone is to be left out.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_refused_inputs_pass_gives_no_interpolator_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = metalfx_device() else {
            return;
        };
        // (a refusal nothing checks goes to the device's handler, which
        // panics unless told otherwise)
        device.on_uncaptured_error(std::sync::Arc::new(|_| {}));
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let mut maker = Maker::with_inputs("fs_missing");
        let started = std::time::Instant::now();
        while support() != crate::MetalFxSupport::Failed {
            assert!(
                maker.interpolator(&device, (256, 256), (256, 256), format).is_none(),
                "an interpolator whose inputs' pass the device refused"
            );
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "no refusal after 10 s");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            maker.interpolator(&device, (256, 256), (256, 256), format).is_none(),
            "sizes whose pass was refused are asked again at once"
        );
        assert!(support() == crate::MetalFxSupport::Failed, "Preferences says so");
    }

    /// The square of the tests above, its depth and motion `render` pixels
    /// wide and high under scenes of 256.
    #[cfg(target_vendor = "apple")]
    fn a_square_moves(render: u32) {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = metalfx_device() else {
            return;
        };
        const SIZE: u32 = 256;
        const SQUARE: u32 = 48;
        const TOP: u32 = 104;
        const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
        let size = (SIZE, SIZE);
        let world = (render, render);
        let texture = |label, side: u32, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let write = |t: &wgpu::Texture, bytes: &[u8], texel: u32| {
            queue.write_texture(
                t.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(t.width() * texel),
                    rows_per_image: None,
                },
                t.size(),
            );
        };
        let in_square = |x: u32, y: u32, left: u32| (left..left + SQUARE).contains(&x) && (TOP..TOP + SQUARE).contains(&y);
        // a grey ground with a little texture, a white square on it
        let scene = |left: u32| -> Vec<u8> {
            (0..SIZE * SIZE)
                .flat_map(|i| {
                    let (x, y) = (i % SIZE, i / SIZE);
                    let v = if in_square(x, y, left) {
                        255
                    } else {
                        96 + ((x / 8 + y / 8) % 2) as u8 * 8
                    };
                    [v, v, v, 255]
                })
                .collect()
        };
        // a 16-bit float's bytes, of 0 or of a value it holds whole
        let half = |v: f32| -> [u8; 2] {
            if v == 0.0 {
                return [0, 0];
            }
            let bits = v.to_bits();
            let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
            assert!((1..31).contains(&exponent) && bits & 0x1fff == 0, "{v} as a 16-bit float");
            ((((bits >> 31) << 15) | ((exponent as u32) << 10) | ((bits >> 13) & 0x3ff)) as u16).to_le_bytes()
        };
        const STEP: u32 = 20;
        let left = |frame: u32| 40 + STEP * frame;
        let scene_usage = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        let output_usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        // the scenes in turn, as frame generation keeps them
        let scenes: [wgpu::Texture; 3] = std::array::from_fn(|_| texture("scene", SIZE, FORMAT, scene_usage));
        let output = texture("output", SIZE, FORMAT, output_usage);
        // the prepass's texture: xy the normal (never 0 where it drew), zw
        // the motion since the last frame in uv
        let moved = STEP as f32 / SIZE as f32;
        let motion_texels = |left: u32| -> Vec<u8> {
            (0..render * render)
                .flat_map(|i| {
                    // (the scene's pixel under the world's)
                    let (x, y) = (i % render * SIZE / render, i / render * SIZE / render);
                    let m = if in_square(x, y, left) { moved } else { 0.0 };
                    [0.5f32, 0.5, m, 0.0].map(half)
                })
                .flatten()
                .collect()
        };
        let motion = texture(
            "prepass motion",
            render,
            crate::gtao::NORMAL_FORMAT,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        assert_eq!(crate::gtao::NORMAL_FORMAT, wgpu::TextureFormat::Rgba16Float);
        let motion_view = motion.create_view(&Default::default());
        // one depth for the ground and the square: a clear
        let depth = texture(
            "depth",
            render,
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth_view = depth.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.02),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        // (the output read back below: a clear wgpu tracks, as frame
        // generation's)
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("output clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        queue.submit([encoder.finish()]);
        write(&scenes[0], &scene(left(0)), 4);

        let mut maker = Maker::default();
        let started = std::time::Instant::now();
        let interpolator = loop {
            if let Some(made) = maker.interpolator(&device, world, size, FORMAT) {
                break made;
            }
            assert_eq!(support(), crate::MetalFxSupport::Ready, "MetalFX refused the interpolator");
            assert!(started.elapsed() < std::time::Duration::from_secs(30), "no interpolator after 30 s");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let mut interpolation =
            Interpolation::new(&device, &queue, interpolator, world, size, (scene_usage, output_usage)).expect("the interpolation");
        let row = (SIZE * 4).div_ceil(256) * 256;
        let y = TOP + SQUARE / 2;
        // the frame made with scene `frame` and the one before: its middle
        // row
        let mut made = |frame: u32| -> Vec<u8> {
            let slot = (frame % 3) as usize;
            write(&scenes[slot], &scene(left(frame)), 4);
            write(&motion, &motion_texels(left(frame)), 8);
            let values = Frame {
                color: &scenes[slot],
                prev_color: &scenes[(slot + 2) % 3],
                output: &output,
                depth: &depth_view,
                motion: Some(&motion_view),
                reproj: glam::Mat4::IDENTITY,
                jitter: glam::Vec2::ZERO,
                near: 0.1,
                far: 512.0,
                fov_y: 1.0,
                delta: 1.0 / 60.0,
                reset: frame == 1,
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            let commands = interpolation.encode(&device, &mut encoder, &values).expect("MetalFX's commands");
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: crate::readback::readback_size(u64::from(row * SIZE)),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut read = device.create_command_encoder(&Default::default());
            read.copy_texture_to_buffer(
                output.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(SIZE),
                    },
                },
                output.size(),
            );
            queue.submit([encoder.finish(), commands, read.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("the readback"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU");
            let data = buffer.slice(..).get_mapped_range().expect("the mapped readback");
            (0..SIZE).map(|x| data[(y * row + x * 4) as usize]).collect()
        };
        // where the square is seen on the row: its first and last pixel
        let seen = |line: &[u8]| {
            let white = |x: &u8| *x > 200;
            (line.iter().position(white), line.iter().rposition(white))
        };
        let within = |at: Option<usize>, x: u32| at.is_some_and(|at| at.abs_diff(x as usize) <= 3);
        // the frame of the reset: the newer scene as it is
        let first = made(1);
        let (from, to) = seen(&first);
        assert!(
            within(from, left(1)) && within(to, left(1) + SQUARE - 1),
            "the reset's frame: {first:?}"
        );
        // the first one shown: half way between the last two scenes
        let mut shown = Vec::new();
        for frame in 2..=WARM_UP + 1 {
            shown = made(frame);
        }
        let half_way = (left(WARM_UP) + left(WARM_UP + 1)) / 2;
        let (from, to) = seen(&shown);
        assert!(
            within(from, half_way) && within(to, half_way + SQUARE - 1),
            "half way ({half_way} to {}): seen {from:?} to {to:?}, {shown:?}",
            half_way + SQUARE - 1
        );
        assert!(shown[32] < 160 && shown[240] < 160, "the ground: {shown:?}");
    }
}
