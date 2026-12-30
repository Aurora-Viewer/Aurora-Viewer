//! Apple MetalFX's temporal upscaler in FSR's place, on macOS and iPadOS.
//!
//! MetalFX is a framework of the system itself (`MTLFXTemporalScaler`,
//! macOS 13 and iPadOS 16 and later, on a GPU that has it): nothing of
//! Apple's is shipped with the viewer. It draws while the anti-aliasing is FSR and Preferences ›
//! Graphics › Anti-aliasing is MetalFX (`RenderSettings::metalfx`;
//! `AURORA_METALFX=1` or `0` overrides it for a run), as DLSS does on Linux
//! and Windows (dlss.rs): FSR's render size, jitter and texture bias stay as
//! they are. MetalFX takes DLSS's inputs, from the same pass
//! (shaders/dlss_motion.wgsl: the motion in uv without the jitter, the
//! scene's colour made safe), and writes the image the post passes read
//! instead of FSR's. FSR stays beside it for the display depth and for the
//! frames MetalFX cannot draw.
//!
//! The scaler is made on a worker thread ([`Maker`]), FSR drawing until it
//! is there. Its work goes into a command buffer of its own (a wgpu encoder
//! opened through wgpu-hal's Metal backend), submitted right after the
//! encoder its inputs were drawn in, as DLSS's is. wgpu's Metal textures are
//! hazard-tracked, so Metal orders the scaler's reads after the passes that
//! wrote them, and the alpha pass after its write.
//!
//! The reactive mask is experimental and off by default (Preferences ›
//! Graphics › "MetalFX reactive mask", `RenderSettings::metalfx_reactive`;
//! `AURORA_METALFX_REACTIVE=1` or `0` for a run). On, the scaler reads FSR's
//! generated mask (`Fsr::encode_reactive`: the scene copy against the
//! composited colour), so the blended faces, the particles and the water
//! take this frame's pixels instead of the history; macOS 14.4 and iPadOS
//! 17.4 and later only (`reactive_supported`). Known on an Apple M2 Max, 2133x1200 to
//! 3200x1800: it is read (forced to 1, the still plaza's edges turn jagged),
//! and costs about 0.3 ms a frame (the mask pass 0.05 to 0.09 ms, MetalFX's
//! post-processing 0.85 to 1.10 ms; 3 to 4 % of the GPU frame), but no gain
//! was seen in the demo's plaza, its fountain or a crowd. Where one should
//! show: glass in front of something moving, particles over a moving
//! background, blended hair while the view turns.
//!
//! Aurora's own feature: Firestorm has no upscaler.

/// MetalFX draws the FSR frames: the setting (`RenderSettings::metalfx`),
/// unless `AURORA_METALFX` says otherwise for this run (`1` or `0`).
pub(crate) fn wanted(setting: bool) -> bool {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *ON.get_or_init(|| forced_by(std::env::var("AURORA_METALFX").ok().as_deref()));
    cfg!(target_vendor = "apple") && forced.unwrap_or(setting)
}

/// MetalFX reads FSR's reactive mask: the setting
/// (`RenderSettings::metalfx_reactive`), unless `AURORA_METALFX_REACTIVE`
/// says otherwise for this run (`1` or `0`), where the system has it.
pub(crate) fn reactive_wanted(setting: bool) -> bool {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *ON.get_or_init(|| forced_by(std::env::var("AURORA_METALFX_REACTIVE").ok().as_deref()));
    forced.unwrap_or(setting) && reactive_supported()
}

/// What `AURORA_METALFX` or `AURORA_METALFX_REACTIVE` asks: None when unset
/// or empty.
pub(crate) fn forced_by(value: Option<&str>) -> Option<bool> {
    let v = value?.trim();
    (!v.is_empty()).then_some(!matches!(v, "0" | "off"))
}

/// The scaler converts each motion vector to pixels by these factors: the
/// inputs' pass writes them in uv, one being the whole render size.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub(crate) fn motion_scale(render: (u32, u32)) -> [f32; 2] {
    [render.0 as f32, render.1 as f32]
}

/// The jitter given to MetalFX, in render pixels: where the jitter moved the
/// image (the renderer's `taa_jitter`, y down), as FSR and DLSS take it.
/// `AURORA_METALFX_JITTER=x|y|xy` flips the axes named, to debug it (a
/// still scene must resolve sharp).
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub(crate) fn jitter(jitter: glam::Vec2, flip: &str) -> [f32; 2] {
    [
        if flip.contains('x') { -jitter.x } else { jitter.x },
        if flip.contains('y') { -jitter.y } else { jitter.y },
    ]
}

/// MetalFX's temporal scaler takes an output 1 to 3 times its input on each
/// axis (`supportedInputContentMaxScaleForDevice`: 3 on an Apple M2 Max),
/// which FSR's quality modes stay within. Checked before the scaler is
/// made: a size it refuses leaves FSR drawing.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
fn scale_supported(render: (u32, u32), display: (u32, u32), max: f32) -> bool {
    let ratio = |r: u32, d: u32| d as f32 / r.max(1) as f32;
    let (x, y) = (ratio(render.0, display.0), ratio(render.1, display.1));
    render.0 > 0 && render.1 > 0 && x >= 1.0 && y >= 1.0 && x <= max + 1e-3 && y <= max + 1e-3
}

/// `MTLTextureUsage`'s bits a wgpu texture's usages give it on Metal
/// (wgpu-hal metal/conv.rs `map_texture_usage`): a sampled texture is
/// read, a storage one read and written, an attachment a render target.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub(crate) fn metal_usage(usage: wgpu::TextureUsages) -> usize {
    const SHADER_READ: usize = 1;
    const SHADER_WRITE: usize = 2;
    const RENDER_TARGET: usize = 4;
    let mut bits = 0;
    if usage.intersects(wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING) {
        bits |= SHADER_READ;
    }
    if usage.contains(wgpu::TextureUsages::STORAGE_BINDING) {
        bits |= SHADER_WRITE;
    }
    if usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
        bits |= RENDER_TARGET;
    }
    bits
}

/// What MetalFX reads, at the render size: the scene, its depth (the
/// occlusion depth FSR and DLSS read, reverse-Z), the prepass motion and
/// FSR's generated reactive mask (fsr.rs `Fsr::reactive`).
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub(crate) struct Inputs<'a> {
    pub color: &'a wgpu::TextureView,
    pub depth: (&'a wgpu::Texture, &'a wgpu::TextureView),
    pub motion: &'a wgpu::TextureView,
    pub reactive: &'a wgpu::Texture,
}

/// The frame's values (dlss.rs `Frame`).
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub(crate) struct Frame {
    pub motion_reproj: [[f32; 4]; 4],
    /// where the jitter moved the image, in render pixels (y down)
    pub jitter: glam::Vec2,
    pub reset: bool,
    pub motion_on: bool,
}

/// Whether MetalFX can draw on this device: what Preferences shows.
pub(crate) fn support_on(device: &wgpu::Device) -> crate::MetalFxSupport {
    imp::support_on(device)
}

/// [`support_on`] with what the renderers met since: a scaler MetalFX
/// would not make leaves FSR drawing, and Preferences says so.
pub(crate) fn support() -> crate::MetalFxSupport {
    imp::support()
}

/// MetalFX can read a reactive mask on this system (macOS 14.4, iPadOS 17.4 and later),
/// as [`support_on`] found it.
pub(crate) fn reactive_supported() -> bool {
    imp::reactive_supported()
}

pub(crate) use imp::{Maker, MetalFx};

#[cfg(target_vendor = "apple")]
mod imp {
    use super::{Frame, Inputs};
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_metal_fx::{MTLFXTemporalScaler, MTLFXTemporalScalerBase, MTLFXTemporalScalerDescriptor};
    use std::sync::atomic::{AtomicU8, Ordering};
    use wgpu::hal::api::Metal;

    const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
    const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

    /// What the device that opened last allows ([`support_on`]): 0 unknown,
    /// 1 ready, 2 not on this GPU or system version.
    static DEVICE: AtomicU8 = AtomicU8::new(0);
    /// The last scaler asked for could not be made: FSR draws. Cleared by
    /// the next one made.
    static FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// The descriptor has the reactive mask's setters (macOS 14.4, iPadOS 17.4 and later).
    static REACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    pub(crate) fn support_on(device: &wgpu::Device) -> crate::MetalFxSupport {
        // SAFETY: the hal device is only borrowed for this call; the class
        // method reads the device's capabilities and changes nothing.
        let supported = unsafe { device.as_hal::<Metal>() }
            .is_some_and(|hal| unsafe { MTLFXTemporalScalerDescriptor::supportsDevice(hal.raw_device()) });
        // SAFETY: a new descriptor, asked whether it answers a selector
        let reactive =
            supported && unsafe { MTLFXTemporalScalerDescriptor::new().respondsToSelector(objc2::sel!(setReactiveMaskTextureEnabled:)) };
        REACTIVE.store(reactive, Ordering::Relaxed);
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

    pub(crate) fn reactive_supported() -> bool {
        REACTIVE.load(Ordering::Relaxed)
    }

    fn failed(why: &str) {
        log::warn!("MetalFX: {why}: FSR draws");
        FAILED.store(true, Ordering::Relaxed);
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct MotionU {
        reproj: [[f32; 4]; 4],
        jitter_uv: [f32; 2],
        motion_on: f32,
        pad: f32,
    }

    /// The MetalFX object, reached only through `&mut`: its setters are
    /// not thread-safe. Made on the [`Maker`]'s worker thread, then used by
    /// the renderer's thread. `reactive`: made to read a reactive mask
    /// (macOS 14.4, iPadOS 17.4 and later).
    pub(crate) struct Scaler {
        raw: Retained<ProtocolObject<dyn MTLFXTemporalScaler>>,
        reactive: bool,
    }

    // SAFETY: a Metal object may be used from any thread, one at a time;
    // `Scaler` gives the object out only through `&mut self`, so a shared
    // reference on another thread can do nothing with it.
    unsafe impl Send for Scaler {}
    // SAFETY: as above; `&Scaler` only retains the object again
    // (`share`), and Objective-C's retain count is atomic.
    unsafe impl Sync for Scaler {}

    impl Scaler {
        fn get(&mut self) -> &ProtocolObject<dyn MTLFXTemporalScaler> {
            &self.raw
        }

        /// The same scaler, for the [`MetalFx`] of targets made anew at its
        /// sizes; the [`Maker`] keeps its own handle only to give it again.
        fn share(&self) -> Scaler {
            Scaler {
                raw: self.raw.clone(),
                reactive: self.reactive,
            }
        }
    }

    /// The render and display sizes a scaler is made for, and whether it
    /// reads the reactive mask.
    type Sizes = ((u32, u32), (u32, u32), bool);

    /// Makes the temporal scalers on a worker thread: MetalFX takes 90 to
    /// 400 ms for each new size on an Apple M2 Max (more the first time,
    /// while it compiles its kernels), which on the render thread would hold
    /// a frame at every step of a window's resize. FSR draws until the
    /// scaler is there. One is made at a time; the last one made is kept,
    /// and serves again when the targets are made anew at its sizes.
    #[derive(Default)]
    pub(crate) struct Maker {
        working: Option<(Sizes, std::sync::mpsc::Receiver<Option<Scaler>>)>,
        made: Option<(Sizes, Scaler)>,
        /// sizes MetalFX or the viewer refused: not asked again until
        /// the sizes change
        refused: Option<Sizes>,
    }

    impl Maker {
        /// The scaler for `render` drawn at `display` once it is made; until
        /// then None, its making started (or the one in progress let
        /// finish first).
        pub(crate) fn scaler(&mut self, device: &wgpu::Device, render: (u32, u32), display: (u32, u32), reactive: bool) -> Option<Scaler> {
            let sizes = (render, display, reactive);
            if let Some((at, rx)) = &self.working {
                let at = *at;
                match rx.try_recv() {
                    Ok(Some(scaler)) => self.made = Some((at, scaler)),
                    Ok(None) => self.refused = Some(at),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => failed("its worker thread stopped"),
                }
                self.working = None;
            }
            if let Some((at, scaler)) = &self.made
                && *at == sizes
            {
                return Some(scaler.share());
            }
            if self.refused != Some(sizes) && super::support() != crate::MetalFxSupport::NoDevice {
                self.start(device, sizes);
            }
            None
        }

        /// The sizes given refused by the viewer (`MetalFx::new`): FSR draws
        /// until they change.
        pub(crate) fn refuse(&mut self, render: (u32, u32), display: (u32, u32), reactive: bool) {
            self.refused = Some((render, display, reactive));
        }

        /// MetalFX no longer wanted: the scaler kept is let go.
        pub(crate) fn forget(&mut self) {
            self.made = None;
            self.refused = None;
        }

        fn start(&mut self, device: &wgpu::Device, sizes: Sizes) {
            let (render, display, reactive) = sizes;
            // SAFETY: the hal device is only borrowed to read a limit and to
            // retain the MTLDevice, which is thread-safe (MTLDevice: Send +
            // Sync) and outlives the worker through that retain.
            let Some((raw, max)) = (unsafe {
                device.as_hal::<Metal>().map(|hal| {
                    let raw = hal.raw_device();
                    (
                        Retained::from(raw),
                        MTLFXTemporalScalerDescriptor::supportedInputContentMaxScaleForDevice(raw),
                    )
                })
            }) else {
                self.refused = Some(sizes);
                return;
            };
            if !super::scale_supported(render, display, max) {
                failed(&format!("{render:?} to {display:?} is outside its range (up to {max}x)"));
                self.refused = Some(sizes);
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("aurora-metalfx".into()).spawn(move || {
                let started = std::time::Instant::now();
                // SAFETY: a descriptor of plain numbers and formats the
                // device accepts (checked on an Apple M2 Max: Rgba16Float
                // colour and output, Depth32Float depth, Rg16Float motion,
                // R8Unorm reactive mask); the reactive mask's setters only
                // where the descriptor answers them (macOS 14.4, iPadOS 17.4 and later)
                let (made, reactive) = unsafe {
                    let d = MTLFXTemporalScalerDescriptor::new();
                    // the glass, the particles and the water: their pixels
                    // left to this frame where FSR's mask says they changed
                    // the scene, as FSR does with the same mask (asked only
                    // where `support_on` found the setters)
                    let reactive = reactive && d.respondsToSelector(objc2::sel!(setReactiveMaskTextureEnabled:));
                    if reactive {
                        d.setReactiveMaskTextureEnabled(true);
                        d.setReactiveMaskTextureFormat(objc2_metal::MTLPixelFormat::R8Unorm);
                    }
                    d.setColorTextureFormat(objc2_metal::MTLPixelFormat::RGBA16Float);
                    d.setDepthTextureFormat(objc2_metal::MTLPixelFormat::Depth32Float);
                    d.setMotionTextureFormat(objc2_metal::MTLPixelFormat::RG16Float);
                    d.setOutputTextureFormat(objc2_metal::MTLPixelFormat::RGBA16Float);
                    d.setInputWidth(render.0 as usize);
                    d.setInputHeight(render.1 as usize);
                    d.setOutputWidth(display.0 as usize);
                    d.setOutputHeight(display.1 as usize);
                    // the scene's exposure is 1 before the tone mapping, as
                    // FSR takes it (fsr.rs)
                    d.setAutoExposureEnabled(false);
                    (d.newTemporalScalerWithDevice(&raw), reactive)
                };
                match &made {
                    Some(_) => log::info!(
                        "MetalFX: temporal scaler {}x{} to {}x{} made in {} ms, reactive mask {}",
                        render.0,
                        render.1,
                        display.0,
                        display.1,
                        started.elapsed().as_millis(),
                        if reactive { "on" } else { "off" }
                    ),
                    None => failed(&format!("no temporal scaler for {render:?} to {display:?}")),
                }
                // (the renderer gone meanwhile: nobody to receive it)
                let _ = tx.send(made.map(|raw| Scaler { raw, reactive }));
            });
            match spawned {
                Ok(_) => self.working = Some((sizes, rx)),
                Err(e) => {
                    failed(&format!("its worker thread did not start ({e})"));
                    self.refused = Some(sizes);
                }
            }
        }
    }

    /// The temporal scaler of one render and display size, with the
    /// textures it reads and writes.
    pub(crate) struct MetalFx {
        scaler: Scaler,
        render: (u32, u32),
        depth: wgpu::Texture,
        /// FSR's generated reactive mask, given to a scaler made to read one
        reactive: Option<wgpu::Texture>,
        /// the inputs' pass writes these two (dlss_motion.wgsl `fs_main`)
        motion: (wgpu::Texture, wgpu::TextureView),
        color: (wgpu::Texture, wgpu::TextureView),
        output: (wgpu::Texture, wgpu::TextureView),
        pipeline: wgpu::RenderPipeline,
        group: wgpu::BindGroup,
        buffer: wgpu::Buffer,
        /// the scene's alpha over MetalFX's image (`fs_alpha`)
        alpha: (wgpu::RenderPipeline, wgpu::BindGroup),
        /// `AURORA_METALFX_JITTER`, read once
        flip: String,
        /// no frame drawn yet: the scaler's history (of other targets, or
        /// none) is dropped at the first
        fresh: bool,
    }

    impl MetalFx {
        /// MetalFX drawing `render` at `display` with `scaler`, made for
        /// those sizes ([`Maker::scaler`]); None, and FSR draws, when the
        /// scaler asks for texture usages the viewer's lack or the video
        /// memory refused its textures (the log says why).
        pub(crate) fn new(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            lost: &crate::device_lost::DeviceLost,
            scaler: Scaler,
            render: (u32, u32),
            display: (u32, u32),
            inputs: &Inputs,
        ) -> Option<Self> {
            let Scaler { raw: scaler, reactive } = scaler;
            let read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let written = wgpu::TextureUsages::STORAGE_BINDING | read;
            // SAFETY: plain reads of the scaler's properties, the reactive
            // one only of a scaler made with the mask (macOS 14.4, iPadOS 17.4 and later)
            let needs = unsafe {
                [
                    (scaler.colorTextureUsage().0, read),
                    (scaler.depthTextureUsage().0, inputs.depth.0.usage()),
                    (scaler.motionTextureUsage().0, read),
                    (scaler.outputTextureUsage().0, written),
                    if reactive {
                        (scaler.reactiveTextureUsage().0, inputs.reactive.usage())
                    } else {
                        (0, read)
                    },
                ]
            };
            if let Some((need, _)) = needs.iter().find(|(need, given)| need & !super::metal_usage(*given) != 0) {
                failed(&format!("it asks for texture usages {need:#x} the viewer's textures lack"));
                return None;
            }
            let texture = |label, size: (u32, u32), format, usage| {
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
                    usage,
                    view_formats: &[],
                });
                let v = t.create_view(&Default::default());
                (t, v)
            };
            let ((motion, color, output), refused) = crate::gpu_alloc::scoped(device, || {
                (
                    texture("MetalFX motion vectors", render, MOTION_FORMAT, read),
                    texture("MetalFX colour", render, COLOR_FORMAT, read),
                    texture("MetalFX output", display, COLOR_FORMAT, written),
                )
            });
            if refused {
                failed("the video memory refused its textures");
                return None;
            }
            // Only MetalFX writes the output, in commands wgpu does not see,
            // so wgpu would count it unwritten and clear it before the alpha
            // pass, after MetalFX drew into it: one black frame per scaler.
            // A clear wgpu tracks, once, marks it written (dlss.rs does the
            // same).
            {
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("MetalFX output clear"),
                });
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("MetalFX output clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &output.1,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                // (noted for the line of a device loss, device_lost.rs)
                crate::device_lost::submit_tracked(lost, queue, lost.last_frame(), [encoder.finish()]);
            }
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("MetalFX inputs"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_motion.wgsl").into()),
            });
            let pass = |label, entry_point, targets: &[Option<wgpu::ColorTargetState>]| {
                use crate::pipeline_cache::CachedPipelines as _;
                device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry_point),
                        compilation_options: Default::default(),
                        targets,
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            let pipeline = pass(
                "MetalFX inputs",
                "fs_main",
                &[Some(MOTION_FORMAT.into()), Some(COLOR_FORMAT.into())],
            );
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("MetalFX inputs"),
                size: std::mem::size_of::<MotionU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("MetalFX inputs"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(inputs.depth.1),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(inputs.motion),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(inputs.color),
                    },
                ],
            });
            let alpha_pipeline = pass(
                "MetalFX alpha",
                "fs_alpha",
                &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALPHA,
                })],
            );
            let alpha_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("MetalFX alpha"),
                layout: &alpha_pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(inputs.color),
                }],
            });
            FAILED.store(false, std::sync::atomic::Ordering::Relaxed);
            Some(Self {
                scaler: Scaler { raw: scaler, reactive },
                render,
                depth: inputs.depth.0.clone(),
                reactive: reactive.then(|| inputs.reactive.clone()),
                motion,
                color,
                output,
                pipeline,
                group,
                buffer,
                alpha: (alpha_pipeline, alpha_group),
                flip: std::env::var("AURORA_METALFX_JITTER").unwrap_or_default(),
                fresh: true,
            })
        }

        /// The image MetalFX writes, at the display size.
        pub(crate) fn output(&self) -> &wgpu::TextureView {
            &self.output.1
        }

        /// MetalFX reads FSR's reactive mask: the frame makes it first
        /// (fsr.rs `Fsr::encode_reactive`).
        pub(crate) fn reads_reactive(&self) -> bool {
            self.reactive.is_some()
        }

        /// The inputs' pass into `encoder`, then MetalFX's work in a command
        /// buffer of its own, to submit right after `encoder`'s. None when
        /// the encoder is not a Metal one: FSR draws the frame.
        pub(crate) fn encode(
            &mut self,
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            encoder: &mut wgpu::CommandEncoder,
            f: &Frame,
        ) -> Option<wgpu::CommandBuffer> {
            let size = glam::Vec2::new(self.render.0 as f32, self.render.1 as f32);
            let u = MotionU {
                reproj: f.motion_reproj,
                jitter_uv: (f.jitter / size).to_array(),
                motion_on: if f.motion_on { 1.0 } else { 0.0 },
                pad: 0.0,
            };
            queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
            {
                let target = |view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("MetalFX inputs"),
                    color_attachments: &[target(&self.motion.1), target(&self.color.1)],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.group, &[]);
                pass.draw(0..3, 0..1);
            }
            let mut own = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("MetalFX") });
            let [jx, jy] = super::jitter(f.jitter, &self.flip);
            let [mx, my] = super::motion_scale(self.render);
            // SAFETY: the textures are this MetalFx's (and the renderer's
            // depth, which it clones): they outlive the submission, which
            // also uses each of them in wgpu's own passes, so wgpu keeps them
            // until the GPU is done. The hal textures are borrowed only for
            // the setters. The command buffer is `own`'s, opened by
            // `as_hal_mut` with no Metal encoder active, and submitted
            // right after `encoder`'s.
            let encoded = unsafe {
                let raw = |t: &wgpu::Texture| t.as_hal::<Metal>().map(|h| Retained::from(h.raw_handle()));
                let (Some(color), Some(depth), Some(motion), Some(output)) =
                    (raw(&self.color.0), raw(&self.depth), raw(&self.motion.0), raw(&self.output.0))
                else {
                    return None;
                };
                let reactive = match &self.reactive {
                    Some(t) => Some(raw(t)?),
                    None => None,
                };
                let s = self.scaler.get();
                if let Some(r) = &reactive {
                    s.setReactiveMaskTexture(Some(r));
                }
                s.setColorTexture(Some(&color));
                s.setDepthTexture(Some(&depth));
                s.setMotionTexture(Some(&motion));
                s.setOutputTexture(Some(&output));
                s.setInputContentWidth(self.render.0 as usize);
                s.setInputContentHeight(self.render.1 as usize);
                s.setJitterOffsetX(jx);
                s.setJitterOffsetY(jy);
                s.setMotionVectorScaleX(mx);
                s.setMotionVectorScaleY(my);
                s.setDepthReversed(true);
                s.setReset(f.reset || self.fresh);
                own.as_hal_mut::<Metal, _, _>(|e| {
                    let cmd = e?.raw_command_buffer()?;
                    s.encodeToCommandBuffer(cmd);
                    Some(())
                })
            };
            if encoded.is_none() {
                failed("not a Metal command encoder");
                return None;
            }
            self.fresh = false;
            Some(own.finish())
        }

        /// The scene's alpha of this frame over the image MetalFX wrote,
        /// into the encoder submitted after MetalFX's command buffer.
        pub(crate) fn encode_alpha(&self, encoder: &mut wgpu::CommandEncoder) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("MetalFX alpha"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.output.1,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.alpha.0);
            pass.set_bind_group(0, &self.alpha.1, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(not(target_vendor = "apple"))]
mod imp {
    use super::{Frame, Inputs};

    pub(crate) fn support_on(_: &wgpu::Device) -> crate::MetalFxSupport {
        crate::MetalFxSupport::NotApple
    }

    pub(crate) fn support() -> crate::MetalFxSupport {
        crate::MetalFxSupport::NotApple
    }

    pub(crate) fn reactive_supported() -> bool {
        false
    }

    /// No MetalFX outside Apple's systems: never made.
    pub(crate) enum Scaler {}

    #[derive(Default)]
    pub(crate) struct Maker;

    impl Maker {
        pub(crate) fn scaler(&mut self, _: &wgpu::Device, _: (u32, u32), _: (u32, u32), _: bool) -> Option<Scaler> {
            None
        }

        pub(crate) fn refuse(&mut self, _: (u32, u32), _: (u32, u32), _: bool) {}

        pub(crate) fn forget(&mut self) {}
    }

    pub(crate) enum MetalFx {}

    impl MetalFx {
        pub(crate) fn new(
            _: &wgpu::Device,
            _: &wgpu::Queue,
            _: &crate::device_lost::DeviceLost,
            scaler: Scaler,
            _: (u32, u32),
            _: (u32, u32),
            _: &Inputs,
        ) -> Option<Self> {
            match scaler {}
        }

        pub(crate) fn output(&self) -> &wgpu::TextureView {
            match *self {}
        }

        pub(crate) fn reads_reactive(&self) -> bool {
            match *self {}
        }

        pub(crate) fn encode(
            &mut self,
            _: &wgpu::Device,
            _: &wgpu::Queue,
            _: &mut wgpu::CommandEncoder,
            _: &Frame,
        ) -> Option<wgpu::CommandBuffer> {
            match *self {}
        }

        pub(crate) fn encode_alpha(&self, _: &mut wgpu::CommandEncoder) {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_overrides_the_setting_only_when_set() {
        assert_eq!(forced_by(None), None);
        assert_eq!(forced_by(Some("")), None);
        assert_eq!(forced_by(Some("  ")), None);
        assert_eq!(forced_by(Some("1")), Some(true));
        assert_eq!(forced_by(Some("on")), Some(true));
        assert_eq!(forced_by(Some("0")), Some(false));
        assert_eq!(forced_by(Some("off")), Some(false));
    }

    #[test]
    fn motion_in_uv_scales_to_render_pixels() {
        assert_eq!(motion_scale((1600, 900)), [1600.0, 900.0]);
    }

    #[test]
    fn the_jitter_keeps_its_sign_unless_an_axis_is_flipped() {
        let j = glam::Vec2::new(0.25, -0.125);
        assert_eq!(jitter(j, ""), [0.25, -0.125]);
        assert_eq!(jitter(j, "x"), [-0.25, -0.125]);
        assert_eq!(jitter(j, "y"), [0.25, 0.125]);
        assert_eq!(jitter(j, "xy"), [-0.25, 0.125]);
    }

    #[test]
    fn every_fsr_quality_mode_is_within_metalfx_range() {
        use crate::FsrQuality::*;
        let display = (3200, 1800);
        for q in [NativeAa, Quality, Balanced, Performance, UltraPerformance] {
            let r = q.ratio();
            let render = ((display.0 as f32 / r).round() as u32, (display.1 as f32 / r).round() as u32);
            assert!(scale_supported(render, display, 3.0), "{q:?}: {render:?}");
        }
    }

    #[test]
    fn sizes_outside_the_range_are_refused() {
        assert!(!scale_supported((1000, 500), (900, 500), 3.0), "an output smaller than the input");
        assert!(!scale_supported((500, 300), (2000, 1200), 3.0), "4x");
        assert!(!scale_supported((0, 300), (900, 900), 3.0), "an empty input");
        assert!(scale_supported((1067, 600), (3200, 1800), 3.0), "3x, rounded");
    }

    #[test]
    fn the_metal_usages_follow_wgpu_hal() {
        use wgpu::TextureUsages as U;
        assert_eq!(metal_usage(U::TEXTURE_BINDING), 1);
        assert_eq!(metal_usage(U::STORAGE_BINDING), 1 | 2);
        assert_eq!(metal_usage(U::RENDER_ATTACHMENT), 4);
        assert_eq!(
            metal_usage(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::STORAGE_BINDING),
            1 | 2 | 4
        );
        assert_eq!(metal_usage(U::COPY_SRC | U::COPY_DST), 0);
    }
}
