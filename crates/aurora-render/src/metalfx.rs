//! Apple MetalFX's temporal upscaler in FSR's place, on macOS.
//!
//! MetalFX is a framework of macOS itself (`MTLFXTemporalScaler`, macOS 13
//! and later on an Apple GPU): nothing of Apple's is shipped with the
//! viewer. It draws while the anti-aliasing is FSR and Preferences ›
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
//! take this frame's pixels instead of the history; macOS 14.4 and later
//! only (`reactive_supported`). Known on an Apple M2 Max, 2133x1200 to
//! 3200x1800: it is read (forced to 1, the still plaza's edges turn jagged),
//! and costs about 0.3 ms a frame (the mask pass 0.05 to 0.09 ms, MetalFX's
//! post-processing 0.85 to 1.10 ms; 3 to 4 % of the GPU frame), but no gain
//! was seen in the demo's plaza, its fountain or a crowd. Where one should
//! show: glass in front of something moving, particles over a moving
//! background, blended hair while the view turns.
//!
//! The denoised upscaler is experimental and off by default too
//! (Preferences › Graphics › "MetalFX denoiser",
//! `RenderSettings::metalfx_denoise`; `AURORA_METALFX_DENOISE=1` or `0` for
//! a run). On, with something traced (the renderer's `rr_wanted`, as for
//! DLSS Ray Reconstruction), `MTLFXTemporalDenoisedScaler` (macOS 26 and
//! later, Apple silicon) takes the plain scaler's place and cleans the
//! traced light while it upscales, from the guides Ray Reconstruction reads:
//! the scene pass draws its G-buffer and base colour, and RR's own depth and
//! motion (renderer.rs `RrInputs`), and a pass here makes the diffuse and
//! specular albedos, the world normals and the roughness from them
//! (shaders/dlss_guides.wgsl `fs_metalfx`), with the camera's matrices, and
//! its strength mask: the sky, a mirror's sharp reflection (one ray, no
//! noise) and what FSR's reactive mask finds (the blended faces, the
//! particles, the water) are left alone, which it blurred or smeared. As
//! under RR, every traced pass keeps its own denoiser unless
//! `AURORA_RT_RAW` or `AURORA_RT_GI_RAW` hands it over raw
//! (rt_shadows.rs `set_raw`). A system or GPU without it leaves the plain
//! one drawing. So does a denoised scaler MetalFX does not make, or whose
//! guides or textures the video memory refuses: the denoised upscaler is
//! then given up until a new device, the guides no longer drawn, and
//! Preferences says so (`denoise_gave_up`).
//!
//! Aurora's own feature: Firestorm has no upscaler.

/// MetalFX draws the FSR frames: the setting (`RenderSettings::metalfx`),
/// unless `AURORA_METALFX` says otherwise for this run (`1` or `0`).
pub(crate) fn wanted(setting: bool) -> bool {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *ON.get_or_init(|| forced_by(std::env::var("AURORA_METALFX").ok().as_deref()));
    cfg!(target_os = "macos") && forced.unwrap_or(setting)
}

/// MetalFX reads FSR's reactive mask: the setting
/// (`RenderSettings::metalfx_reactive`), unless `AURORA_METALFX_REACTIVE`
/// says otherwise for this run (`1` or `0`), where the system has it.
pub(crate) fn reactive_wanted(setting: bool) -> bool {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *ON.get_or_init(|| forced_by(std::env::var("AURORA_METALFX_REACTIVE").ok().as_deref()));
    forced.unwrap_or(setting) && reactive_supported()
}

/// MetalFX's denoised upscaler is asked for: the setting
/// (`RenderSettings::metalfx_denoise`), unless `AURORA_METALFX_DENOISE` says
/// otherwise for this run (`1` or `0`). Whether the system has it is
/// [`denoise_supported`].
pub(crate) fn denoise_wanted(setting: bool) -> bool {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *ON.get_or_init(|| forced_by(std::env::var("AURORA_METALFX_DENOISE").ok().as_deref()));
    forced.unwrap_or(setting)
}

/// What `AURORA_METALFX`, `AURORA_METALFX_REACTIVE` or
/// `AURORA_METALFX_DENOISE` asks: None when unset or empty.
fn forced_by(value: Option<&str>) -> Option<bool> {
    let v = value?.trim();
    (!v.is_empty()).then_some(!matches!(v, "0" | "off"))
}

/// The scaler converts each motion vector to pixels by these factors: the
/// inputs' pass writes them in uv, one being the whole render size.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn motion_scale(render: (u32, u32)) -> [f32; 2] {
    [render.0 as f32, render.1 as f32]
}

/// The jitter given to MetalFX, in render pixels: where the jitter moved the
/// image (the renderer's `taa_jitter`, y down), as FSR and DLSS take it.
/// `AURORA_METALFX_JITTER=x|y|xy` flips the axes named, to debug it (a
/// still scene must resolve sharp).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn jitter(jitter: glam::Vec2, flip: &str) -> [f32; 2] {
    [
        if flip.contains('x') { -jitter.x } else { jitter.x },
        if flip.contains('y') { -jitter.y } else { jitter.y },
    ]
}

/// MetalFX's temporal scaler takes an output 1 to 3 times its input on each
/// axis (`supportedInputContentMaxScaleForDevice`: 3 on an Apple M2 Max),
/// which FSR's quality modes stay within. Checked before the scaler is
/// made: a size it refuses leaves FSR drawing.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn scale_supported(render: (u32, u32), display: (u32, u32), max: f32) -> bool {
    let ratio = |r: u32, d: u32| d as f32 / r.max(1) as f32;
    let (x, y) = (ratio(render.0, display.0), ratio(render.1, display.1));
    render.0 > 0 && render.1 > 0 && x >= 1.0 && y >= 1.0 && x <= max + 1e-3 && y <= max + 1e-3
}

/// `MTLTextureUsage`'s bits a wgpu texture's usages give it on Metal
/// (wgpu-hal metal/conv.rs `map_texture_usage`): a sampled texture is
/// read, a storage one read and written, an attachment a render target.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn metal_usage(usage: wgpu::TextureUsages) -> usize {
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
/// For the denoised upscaler, `depth` and `motion` are Ray Reconstruction's
/// copies (renderer.rs `RrInputs`), the surface the guides describe.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Inputs<'a> {
    pub color: &'a wgpu::TextureView,
    pub depth: (&'a wgpu::Texture, &'a wgpu::TextureView),
    pub motion: &'a wgpu::TextureView,
    pub reactive: &'a wgpu::Texture,
    /// the denoised upscaler's sources, None for the plain one
    pub guides: Option<Guides<'a>>,
}

/// What the denoised upscaler's guides are drawn from: the scene pass's
/// G-buffer (octahedral normal, roughness, metallic) and its base colour.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Guides<'a> {
    pub gbuf: &'a wgpu::TextureView,
    pub albedo: &'a wgpu::TextureView,
}

/// The frame's values (dlss.rs `Frame`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Frame {
    pub motion_reproj: [[f32; 4]; 4],
    /// where the jitter moved the image, in render pixels (y down)
    pub jitter: glam::Vec2,
    pub reset: bool,
    pub motion_on: bool,
    /// the camera's projection, without the jitter
    pub proj: glam::Mat4,
    /// world to camera
    pub view: glam::Mat4,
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

/// MetalFX can read a reactive mask on this system (macOS 14.4 and later),
/// as [`support_on`] found it.
pub(crate) fn reactive_supported() -> bool {
    imp::reactive_supported()
}

/// MetalFX's denoised upscaler can draw on this device (macOS 26 and later,
/// Apple silicon), as [`support_on`] found it; false again once one could
/// not be made, or its guides or textures were refused, until a new device.
pub(crate) fn denoise_supported() -> bool {
    imp::denoise_supported()
}

/// The denoised upscaler was given up on this device after [`support_on`]
/// found it: Preferences says that, not what the system would lack.
pub(crate) fn denoise_gave_up() -> bool {
    imp::denoise_gave_up()
}

/// The video memory refused the render targets only the denoised upscaler
/// reads (renderer.rs, `make_targets`): given up on this device, so the
/// pipelines are built again without the guides, the next try makes the
/// set without them and the plain upscaler draws, instead of the interface
/// alone at every try (dlss.rs `rr_targets_refused`).
pub(crate) fn denoise_guides_refused() {
    imp::denoise_guides_refused();
}

pub(crate) use imp::{Maker, MetalFx};

#[cfg(target_os = "macos")]
mod imp {
    use super::{Frame, Inputs};
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_metal_fx::{
        MTLFXTemporalDenoisedScaler, MTLFXTemporalDenoisedScalerBase, MTLFXTemporalDenoisedScalerDescriptor, MTLFXTemporalScaler,
        MTLFXTemporalScalerBase, MTLFXTemporalScalerDescriptor,
    };
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use wgpu::hal::api::Metal;

    const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
    const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// the denoised upscaler's albedos (dlss.rs `GUIDE_FORMAT`)
    const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    /// its world normals: a signed format, as Apple asks (dlss.rs
    /// `NORMAL_FORMAT`)
    const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// its roughness (the G-buffer's is 8 bits), and its strength mask
    const ROUGHNESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

    /// What the device that opened last allows ([`support_on`]): 0 unknown,
    /// 1 ready, 2 not on this GPU or macOS.
    static DEVICE: AtomicU8 = AtomicU8::new(0);
    /// The last scaler asked for could not be made: FSR draws. Cleared by
    /// the next one made.
    static FAILED: AtomicBool = AtomicBool::new(false);
    /// The descriptor has the reactive mask's setters (macOS 14.4 and later).
    static REACTIVE: AtomicBool = AtomicBool::new(false);
    /// The denoised upscaler can be made on this device: cleared when one
    /// fails, so the plain one draws until a new device.
    static DENOISE: AtomicBool = AtomicBool::new(false);
    /// It was there and was given up ([`denoise_failed`]), until a new
    /// device.
    static DENOISE_GAVE_UP: AtomicBool = AtomicBool::new(false);

    pub(crate) fn support_on(device: &wgpu::Device) -> crate::MetalFxSupport {
        // SAFETY: the hal device is only borrowed for these calls; the class
        // methods read the device's capabilities and change nothing. The
        // denoised descriptor's class is asked only where the system has it
        // (macOS 26 and later)
        let (supported, denoise) = unsafe { device.as_hal::<Metal>() }.map_or((false, false), |hal| unsafe {
            let raw = hal.raw_device();
            let supported = MTLFXTemporalScalerDescriptor::supportsDevice(raw);
            let denoise = supported
                && matrices::PASSED_HERE
                && objc2::runtime::AnyClass::get(c"MTLFXTemporalDenoisedScalerDescriptor").is_some()
                && MTLFXTemporalDenoisedScalerDescriptor::supportsDevice(raw);
            (supported, denoise)
        });
        // SAFETY: a new descriptor, asked whether it answers a selector
        let reactive =
            supported && unsafe { MTLFXTemporalScalerDescriptor::new().respondsToSelector(objc2::sel!(setReactiveMaskTextureEnabled:)) };
        REACTIVE.store(reactive, Ordering::Relaxed);
        DENOISE.store(denoise, Ordering::Relaxed);
        DENOISE_GAVE_UP.store(false, Ordering::Relaxed);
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

    pub(crate) fn denoise_supported() -> bool {
        DENOISE.load(Ordering::Relaxed)
    }

    pub(crate) fn denoise_gave_up() -> bool {
        DENOISE_GAVE_UP.load(Ordering::Relaxed)
    }

    pub(crate) fn denoise_guides_refused() {
        denoise_failed("the video memory refused its guides' render targets");
    }

    fn failed(why: &str) {
        log::warn!("MetalFX: {why}: FSR draws");
        FAILED.store(true, Ordering::Relaxed);
    }

    /// The denoised upscaler given up on this device: the renderer
    /// compiles its pipelines again without the guides, and the plain
    /// upscaler draws. Called by the renderer that met the failure, on its
    /// thread, never by a scaler's worker: the flag is the device's that
    /// opened last, and a worker may outlive its renderer and its device.
    fn denoise_failed(why: &str) {
        // (said once: nothing asks for it again on this device)
        if DENOISE.swap(false, Ordering::Relaxed) {
            log::warn!("MetalFX: {why}: the plain upscaler draws");
            DENOISE_GAVE_UP.store(true, Ordering::Relaxed);
        }
    }

    /// The denoised scaler's camera matrices, `simd_float4x4` properties
    /// objc2 has no binding for (its encoding is `{?=[4]}`): sent through
    /// `objc_msgSend` with the C type's own layout, four 128-bit vectors,
    /// which arm64 passes and returns in four vector registers. Apple
    /// silicon only (`PASSED_HERE`), where the denoised scaler is. Each
    /// scaler made is checked once by writing a matrix and reading it back
    /// ([`round_trips`]): a mismatch gives the denoised upscaler up.
    #[cfg(target_arch = "aarch64")]
    mod matrices {
        use objc2::runtime::{AnyObject, Sel};

        pub(super) const PASSED_HERE: bool = true;

        /// `simd_float4x4`: four columns of `simd_float4`.
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Simd4x4([core::arch::aarch64::float32x4_t; 4]);

        // (a NEON vector has a defined arm64 C ABI, the one `simd_float4`
        // uses; `round_trips` checks it on each scaler made)
        #[allow(improper_ctypes_definitions)]
        type Setter = unsafe extern "C-unwind" fn(*const AnyObject, Sel, Simd4x4);
        #[allow(improper_ctypes_definitions)]
        type Getter = unsafe extern "C-unwind" fn(*const AnyObject, Sel) -> Simd4x4;

        fn simd(m: glam::Mat4) -> Simd4x4 {
            // SAFETY: four f32 each, read from the column's own array
            Simd4x4(m.to_cols_array_2d().map(|c| unsafe { core::arch::aarch64::vld1q_f32(c.as_ptr()) }))
        }

        /// Sets the matrix property `set` (`setWorldToViewMatrix:` or
        /// `setViewToClipMatrix:`) of `object`.
        ///
        /// # Safety
        /// `object` answers `set` with a `simd_float4x4` argument.
        pub(super) unsafe fn set<T: ?Sized + objc2::Message>(object: &T, set: Sel, m: glam::Mat4) {
            // SAFETY: objc_msgSend called with the method's own signature
            // (the caller's guarantee), the receiver alive through the call
            unsafe {
                let send = std::mem::transmute::<unsafe extern "C-unwind" fn(), Setter>(objc2::ffi::objc_msgSend);
                send(std::ptr::from_ref(object).cast(), set, simd(m));
            }
        }

        /// Reads the matrix property `get` of `object`.
        ///
        /// # Safety
        /// `object` answers `get` with a `simd_float4x4` result.
        pub(super) unsafe fn get<T: ?Sized + objc2::Message>(object: &T, get: Sel) -> glam::Mat4 {
            // SAFETY: as `set`; the four vectors are 16 f32, column by column
            unsafe {
                let send = std::mem::transmute::<unsafe extern "C-unwind" fn(), Getter>(objc2::ffi::objc_msgSend);
                let m = send(std::ptr::from_ref(object).cast(), get);
                glam::Mat4::from_cols_array_2d(&std::mem::transmute::<Simd4x4, [[f32; 4]; 4]>(m))
            }
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    mod matrices {
        use objc2::runtime::Sel;

        pub(super) const PASSED_HERE: bool = false;

        /// Never called: the denoised upscaler is not offered here.
        pub(super) unsafe fn set<T: ?Sized + objc2::Message>(_: &T, _: Sel, _: glam::Mat4) {}

        pub(super) unsafe fn get<T: ?Sized + objc2::Message>(_: &T, _: Sel) -> glam::Mat4 {
            glam::Mat4::ZERO
        }
    }

    /// Whether a matrix written to the denoised scaler reads back the same,
    /// both properties: the check of [`matrices`]' calls.
    fn round_trips(s: &ProtocolObject<dyn MTLFXTemporalDenoisedScaler>) -> bool {
        let m = glam::Mat4::from_cols_array(&std::array::from_fn(|i| i as f32 + 0.5));
        // SAFETY: both selectors are the denoised scaler's simd_float4x4
        // properties (MTLFXTemporalDenoisedScaler.h)
        unsafe {
            matrices::set(s, objc2::sel!(setWorldToViewMatrix:), m);
            matrices::set(s, objc2::sel!(setViewToClipMatrix:), m.transpose());
            matrices::get(s, objc2::sel!(worldToViewMatrix)) == m && matrices::get(s, objc2::sel!(viewToClipMatrix)) == m.transpose()
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct MotionU {
        reproj: [[f32; 4]; 4],
        jitter_uv: [f32; 2],
        motion_on: f32,
        pad: f32,
    }

    /// shaders/dlss_guides.wgsl `U` (dlss.rs `GuidesU`)
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct GuidesU {
        inv_view_proj: [[f32; 4]; 4],
        eye: [f32; 4],
    }

    /// One of MetalFX's two temporal scalers.
    #[derive(Clone)]
    enum Raw {
        Plain(Retained<ProtocolObject<dyn MTLFXTemporalScaler>>),
        /// `MTLFXTemporalDenoisedScaler`: it also denoises the traced light
        /// from the guides
        Denoised(Retained<ProtocolObject<dyn MTLFXTemporalDenoisedScaler>>),
    }

    /// The MetalFX object, reached only through `&mut`: its setters are
    /// not thread-safe. Made on the [`Maker`]'s worker thread, then used by
    /// the renderer's thread. `reactive`: made to read a reactive mask
    /// (macOS 14.4 and later).
    pub(crate) struct Scaler {
        raw: Raw,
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
        fn get(&mut self) -> &Raw {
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

    /// The render and display sizes a scaler is made for, whether it reads
    /// the reactive mask, and whether it is the denoised one.
    type Sizes = ((u32, u32), (u32, u32), bool, bool);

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
        /// finish first). `denoise`: the denoised upscaler.
        pub(crate) fn scaler(
            &mut self,
            device: &wgpu::Device,
            render: (u32, u32),
            display: (u32, u32),
            reactive: bool,
            denoise: bool,
        ) -> Option<Scaler> {
            let sizes = (render, display, reactive, denoise);
            if let Some((at, rx)) = &self.working {
                let at = *at;
                match rx.try_recv() {
                    Ok(Some(scaler)) => self.made = Some((at, scaler)),
                    Ok(None) => {
                        // (a denoised one, `make_denoised`: given up here,
                        // by the renderer that asked for it)
                        if at.3 {
                            denoise_failed("the denoised scaler could not be made");
                        }
                        self.refused = Some(at);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => failed("its worker thread stopped"),
                }
                self.working = None;
            }
            // (before the scaler kept: what the viewer refused to make with
            // it, its textures among them, would be made and refused again
            // at every frame)
            if self.refused == Some(sizes) {
                return None;
            }
            if let Some((at, scaler)) = &self.made
                && *at == sizes
            {
                return Some(scaler.share());
            }
            if super::support() != crate::MetalFxSupport::NoDevice {
                self.start(device, sizes);
            }
            None
        }

        /// The sizes given refused by the viewer (`MetalFx::new`): FSR draws
        /// until they change. A denoised setup refused (its guides'
        /// textures among them) gives the denoised upscaler up: the guides
        /// are no longer drawn, and the plain upscaler is asked for once
        /// the targets are made without them.
        pub(crate) fn refuse(&mut self, render: (u32, u32), display: (u32, u32), reactive: bool, denoise: bool) {
            if denoise {
                denoise_failed("the denoised scaler's textures or passes could not be made");
            }
            self.refused = Some((render, display, reactive, denoise));
        }

        /// MetalFX no longer wanted: the scaler kept is let go.
        pub(crate) fn forget(&mut self) {
            self.made = None;
            self.refused = None;
        }

        fn start(&mut self, device: &wgpu::Device, sizes: Sizes) {
            let (render, display, reactive, denoise) = sizes;
            // SAFETY: the hal device is only borrowed to read a limit and to
            // retain the MTLDevice, which is thread-safe (MTLDevice: Send +
            // Sync) and outlives the worker through that retain. The
            // denoised descriptor's class is there where `denoise` is asked
            // (`support_on` found it)
            let Some((raw, max)) = (unsafe {
                device.as_hal::<Metal>().map(|hal| {
                    let raw = hal.raw_device();
                    let max = if denoise {
                        MTLFXTemporalDenoisedScalerDescriptor::supportedInputContentMaxScaleForDevice(raw)
                    } else {
                        MTLFXTemporalScalerDescriptor::supportedInputContentMaxScaleForDevice(raw)
                    };
                    (Retained::from(raw), max)
                })
            }) else {
                self.refused = Some(sizes);
                return;
            };
            if !super::scale_supported(render, display, max) {
                if denoise {
                    denoise_failed(&format!(
                        "{render:?} to {display:?} is outside the denoised upscaler's range (up to {max}x)"
                    ));
                } else {
                    failed(&format!("{render:?} to {display:?} is outside its range (up to {max}x)"));
                }
                self.refused = Some(sizes);
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("aurora-metalfx".into()).spawn(move || {
                let started = std::time::Instant::now();
                let made = if denoise {
                    make_denoised(&raw, render, display, reactive)
                } else {
                    make_plain(&raw, render, display, reactive)
                };
                match &made {
                    Some(s) => log::info!(
                        "MetalFX: {} scaler {}x{} to {}x{} made in {} ms, reactive mask {}",
                        if denoise { "denoised" } else { "temporal" },
                        render.0,
                        render.1,
                        display.0,
                        display.1,
                        started.elapsed().as_millis(),
                        if s.reactive { "on" } else { "off" }
                    ),
                    // (`make_denoised` said why; the maker gives it up)
                    None if denoise => {}
                    None => failed(&format!("no temporal scaler for {render:?} to {display:?}")),
                }
                // (the renderer gone meanwhile: nobody to receive it)
                let _ = tx.send(made);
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

    /// The plain temporal scaler. `reactive` only where the descriptor
    /// answers the reactive mask's setters (macOS 14.4 and later).
    fn make_plain(
        raw: &ProtocolObject<dyn objc2_metal::MTLDevice>,
        render: (u32, u32),
        display: (u32, u32),
        reactive: bool,
    ) -> Option<Scaler> {
        // SAFETY: a descriptor of plain numbers and formats the device
        // accepts (checked on an Apple M2 Max: Rgba16Float colour and
        // output, Depth32Float depth, Rg16Float motion, R8Unorm reactive
        // mask); the reactive mask's setters only where the descriptor
        // answers them
        unsafe {
            let d = MTLFXTemporalScalerDescriptor::new();
            // the glass, the particles and the water: their pixels left to
            // this frame where FSR's mask says they changed the scene, as
            // FSR does with the same mask (asked only where `support_on`
            // found the setters)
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
            // the scene's exposure is 1 before the tone mapping, as FSR
            // takes it (fsr.rs)
            d.setAutoExposureEnabled(false);
            d.newTemporalScalerWithDevice(raw).map(|s| Scaler {
                raw: Raw::Plain(s),
                reactive,
            })
        }
    }

    /// The denoised scaler, with the plain one's inputs and the guides'
    /// formats; None, the log saying why, when MetalFX does not make it or
    /// its matrices do not read back. The maker that asked gives the
    /// denoised upscaler up when it hears of it ([`Maker::scaler`]), not
    /// this worker, which may outlive its renderer: after a device lost and
    /// replaced it would give it up for the new device.
    fn make_denoised(
        raw: &ProtocolObject<dyn objc2_metal::MTLDevice>,
        render: (u32, u32),
        display: (u32, u32),
        reactive: bool,
    ) -> Option<Scaler> {
        // SAFETY: as `make_plain`, on the denoised descriptor (macOS 26 and
        // later, whose class `support_on` found), with the guides' formats
        let made = unsafe {
            let d = MTLFXTemporalDenoisedScalerDescriptor::new();
            if reactive {
                d.setReactiveMaskTextureEnabled(true);
                d.setReactiveMaskTextureFormat(objc2_metal::MTLPixelFormat::R8Unorm);
            }
            d.setColorTextureFormat(objc2_metal::MTLPixelFormat::RGBA16Float);
            d.setDepthTextureFormat(objc2_metal::MTLPixelFormat::Depth32Float);
            d.setMotionTextureFormat(objc2_metal::MTLPixelFormat::RG16Float);
            d.setDiffuseAlbedoTextureFormat(objc2_metal::MTLPixelFormat::RGBA8Unorm);
            d.setSpecularAlbedoTextureFormat(objc2_metal::MTLPixelFormat::RGBA8Unorm);
            d.setNormalTextureFormat(objc2_metal::MTLPixelFormat::RGBA16Float);
            d.setRoughnessTextureFormat(objc2_metal::MTLPixelFormat::R8Unorm);
            // the pixels it leaves alone (dlss_guides.wgsl `fs_metalfx`)
            d.setDenoiseStrengthMaskTextureEnabled(true);
            d.setDenoiseStrengthMaskTextureFormat(objc2_metal::MTLPixelFormat::R8Unorm);
            d.setOutputTextureFormat(objc2_metal::MTLPixelFormat::RGBA16Float);
            d.setInputWidth(render.0 as usize);
            d.setInputHeight(render.1 as usize);
            d.setOutputWidth(display.0 as usize);
            d.setOutputHeight(display.1 as usize);
            d.setAutoExposureEnabled(false);
            d.newTemporalDenoisedScalerWithDevice(raw)
        };
        let Some(s) = made else {
            log::warn!("MetalFX: no denoised scaler for {render:?} to {display:?}");
            return None;
        };
        if !round_trips(&s) {
            log::warn!("MetalFX: the denoised scaler's camera matrices did not read back");
            return None;
        }
        Some(Scaler {
            raw: Raw::Denoised(s),
            reactive,
        })
    }

    /// The denoised upscaler's guides, at the render size, drawn from the
    /// G-buffer and the base colour (shaders/dlss_guides.wgsl `fs_metalfx`).
    struct GuidePass {
        diffuse: (wgpu::Texture, wgpu::TextureView),
        specular: (wgpu::Texture, wgpu::TextureView),
        normals: (wgpu::Texture, wgpu::TextureView),
        roughness: (wgpu::Texture, wgpu::TextureView),
        /// 1 where the denoiser leaves the pixel alone
        ignored: (wgpu::Texture, wgpu::TextureView),
        pipeline: wgpu::RenderPipeline,
        group: wgpu::BindGroup,
        buffer: wgpu::Buffer,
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
        /// the denoised scaler's guides
        guides: Option<GuidePass>,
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
        /// scaler asks for texture usages the viewer's lack, the video
        /// memory refused its textures (the log says why), or a denoised
        /// scaler is given no guides.
        pub(crate) fn new(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            lost: &crate::device_lost::DeviceLost,
            scaler: Scaler,
            render: (u32, u32),
            display: (u32, u32),
            inputs: &Inputs,
        ) -> Option<Self> {
            let read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let written = wgpu::TextureUsages::STORAGE_BINDING | read;
            let reactive = scaler.reactive;
            let unused = (0, read);
            // SAFETY: plain reads of the scaler's properties, the reactive
            // one only of a scaler made with the mask (macOS 14.4 and later)
            let needs = unsafe {
                match &scaler.raw {
                    Raw::Plain(s) => [
                        (s.colorTextureUsage().0, read),
                        (s.depthTextureUsage().0, inputs.depth.0.usage()),
                        (s.motionTextureUsage().0, read),
                        (s.outputTextureUsage().0, written),
                        if reactive {
                            (s.reactiveTextureUsage().0, inputs.reactive.usage())
                        } else {
                            unused
                        },
                        unused,
                        unused,
                        unused,
                        unused,
                        unused,
                    ],
                    Raw::Denoised(s) => [
                        (s.colorTextureUsage().0, read),
                        (s.depthTextureUsage().0, inputs.depth.0.usage()),
                        (s.motionTextureUsage().0, read),
                        (s.outputTextureUsage().0, written),
                        if reactive {
                            (s.reactiveTextureUsage().0, inputs.reactive.usage())
                        } else {
                            unused
                        },
                        (s.diffuseAlbedoTextureUsage().0, read),
                        (s.specularAlbedoTextureUsage().0, read),
                        (s.normalTextureUsage().0, read),
                        (s.roughnessTextureUsage().0, read),
                        (s.denoiseStrengthMaskTextureUsage().0, read),
                    ],
                }
            };
            if let Some((need, _)) = needs.iter().find(|(need, given)| need & !super::metal_usage(*given) != 0) {
                failed(&format!("it asks for texture usages {need:#x} the viewer's textures lack"));
                return None;
            }
            let denoised = matches!(scaler.raw, Raw::Denoised(_));
            let guides_in = match (&inputs.guides, denoised) {
                (Some(g), true) => Some(g),
                (None, true) => {
                    failed("the denoised scaler was given no guides");
                    return None;
                }
                (_, false) => None,
            };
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
            let ((motion, color, output, guide_textures), refused) = crate::gpu_alloc::scoped(device, || {
                (
                    texture("MetalFX motion vectors", render, MOTION_FORMAT, read),
                    texture("MetalFX colour", render, COLOR_FORMAT, read),
                    texture("MetalFX output", display, COLOR_FORMAT, written),
                    guides_in.is_some().then(|| {
                        (
                            texture("MetalFX diffuse albedo", render, ALBEDO_FORMAT, read),
                            texture("MetalFX specular albedo", render, ALBEDO_FORMAT, read),
                            texture("MetalFX normals", render, NORMAL_FORMAT, read),
                            texture("MetalFX roughness", render, ROUGHNESS_FORMAT, read),
                            texture("MetalFX denoise strength", render, ROUGHNESS_FORMAT, read),
                        )
                    }),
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
            let pass = |module: &wgpu::ShaderModule, label, entry_point, targets: &[Option<wgpu::ColorTargetState>]| {
                use crate::pipeline_cache::CachedPipelines as _;
                device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module,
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
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("MetalFX inputs"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_motion.wgsl").into()),
            });
            let pipeline = pass(
                &shader,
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
            let view = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("MetalFX inputs"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    view(0, inputs.depth.1),
                    view(1, inputs.motion),
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffer.as_entire_binding(),
                    },
                    view(3, inputs.color),
                ],
            });
            let reactive_view = inputs.reactive.create_view(&Default::default());
            let guides = guides_in
                .zip(guide_textures)
                .map(|(g, (diffuse, specular, normals, roughness, ignored))| {
                    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("MetalFX guides"),
                        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_guides.wgsl").into()),
                    });
                    let pipeline = pass(
                        &module,
                        "MetalFX guides",
                        "fs_metalfx",
                        &[
                            Some(ALBEDO_FORMAT.into()),
                            Some(ALBEDO_FORMAT.into()),
                            Some(NORMAL_FORMAT.into()),
                            Some(ROUGHNESS_FORMAT.into()),
                            Some(ROUGHNESS_FORMAT.into()),
                        ],
                    );
                    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("MetalFX guides"),
                        size: std::mem::size_of::<GuidesU>() as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("MetalFX guides"),
                        layout: &pipeline.get_bind_group_layout(0),
                        entries: &[
                            view(0, inputs.depth.1),
                            view(1, g.gbuf),
                            view(2, g.albedo),
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: buffer.as_entire_binding(),
                            },
                            view(5, inputs.motion),
                            view(6, inputs.color),
                            view(7, &reactive_view),
                        ],
                    });
                    GuidePass {
                        diffuse,
                        specular,
                        normals,
                        roughness,
                        ignored,
                        pipeline,
                        group,
                        buffer,
                    }
                });
            let alpha_pipeline = pass(
                &shader,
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
                entries: &[view(3, inputs.color)],
            });
            FAILED.store(false, Ordering::Relaxed);
            Some(Self {
                scaler,
                render,
                depth: inputs.depth.0.clone(),
                reactive: reactive.then(|| inputs.reactive.clone()),
                motion,
                color,
                output,
                pipeline,
                group,
                buffer,
                guides,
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

        /// The denoised upscaler draws: it cleans the traced light too.
        pub(crate) fn denoises(&self) -> bool {
            matches!(self.scaler.raw, Raw::Denoised(_))
        }

        /// The inputs' pass (and the guides' for the denoised scaler) into
        /// `encoder`, then MetalFX's work in a command buffer of its own, to
        /// submit right after `encoder`'s. None when the encoder is not a
        /// Metal one: FSR draws the frame.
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
            {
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
            if let Some(g) = &self.guides {
                let u = GuidesU {
                    inv_view_proj: (f.proj * f.view).inverse().to_cols_array_2d(),
                    eye: f.view.inverse().w_axis.to_array(),
                };
                queue.write_buffer(&g.buffer, 0, bytemuck::bytes_of(&u));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("MetalFX guides"),
                    color_attachments: &[
                        target(&g.diffuse.1),
                        target(&g.specular.1),
                        target(&g.normals.1),
                        target(&g.roughness.1),
                        target(&g.ignored.1),
                    ],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&g.pipeline);
                pass.set_bind_group(0, &g.group, &[]);
                pass.draw(0..3, 0..1);
            }
            let mut own = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("MetalFX") });
            let [jx, jy] = super::jitter(f.jitter, &self.flip);
            let [mx, my] = super::motion_scale(self.render);
            let reset = f.reset || self.fresh;
            // SAFETY: the textures are this MetalFx's (and the renderer's
            // depth, which it clones): they outlive the submission, which
            // also uses each of them in wgpu's own passes, so wgpu keeps them
            // until the GPU is done. The hal textures are borrowed only for
            // the setters. The command buffer is `own`'s, opened by
            // `as_hal_mut` with no Metal encoder active, and submitted
            // right after `encoder`'s. The matrices go to the denoised
            // scaler's own simd_float4x4 properties.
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
                let guides = match &self.guides {
                    Some(g) => Some((
                        raw(&g.diffuse.0)?,
                        raw(&g.specular.0)?,
                        raw(&g.normals.0)?,
                        raw(&g.roughness.0)?,
                        raw(&g.ignored.0)?,
                    )),
                    None => None,
                };
                match (self.scaler.get(), guides) {
                    (Raw::Plain(s), _) => {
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
                        s.setReset(reset);
                        own.as_hal_mut::<Metal, _, _>(|e| {
                            let cmd = e?.raw_command_buffer()?;
                            s.encodeToCommandBuffer(cmd);
                            Some(())
                        })
                    }
                    (Raw::Denoised(s), Some((diffuse, specular, normals, roughness, ignored))) => {
                        if let Some(r) = &reactive {
                            s.setReactiveMaskTexture(Some(r));
                        }
                        s.setColorTexture(Some(&color));
                        s.setDepthTexture(Some(&depth));
                        s.setMotionTexture(Some(&motion));
                        s.setDiffuseAlbedoTexture(Some(&diffuse));
                        s.setSpecularAlbedoTexture(Some(&specular));
                        s.setNormalTexture(Some(&normals));
                        s.setRoughnessTexture(Some(&roughness));
                        s.setDenoiseStrengthMaskTexture(Some(&ignored));
                        s.setOutputTexture(Some(&output));
                        s.setJitterOffsetX(jx);
                        s.setJitterOffsetY(jy);
                        s.setMotionVectorScaleX(mx);
                        s.setMotionVectorScaleY(my);
                        s.setDepthReversed(true);
                        s.setShouldResetHistory(reset);
                        matrices::set(&**s, objc2::sel!(setWorldToViewMatrix:), f.view);
                        matrices::set(&**s, objc2::sel!(setViewToClipMatrix:), f.proj);
                        own.as_hal_mut::<Metal, _, _>(|e| {
                            let cmd = e?.raw_command_buffer()?;
                            s.encodeToCommandBuffer(cmd);
                            Some(())
                        })
                    }
                    (Raw::Denoised(_), None) => None,
                }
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

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The flags are the process's: one test reads and writes them at a
        /// time.
        static FLAGS: std::sync::Mutex<()> = std::sync::Mutex::new(());

        fn flags() -> std::sync::MutexGuard<'static, ()> {
            FLAGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
        }

        /// The flags as `support_on` leaves them on a Mac that has the
        /// denoised upscaler.
        fn offered() {
            DENOISE.store(true, Ordering::Relaxed);
            DENOISE_GAVE_UP.store(false, Ordering::Relaxed);
        }

        const RENDER: (u32, u32) = (640, 360);
        const DISPLAY: (u32, u32) = (1280, 720);

        fn gpu() -> Option<wgpu::Device> {
            let instance = wgpu::Instance::default();
            let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
                eprintln!("no GPU adapter: skipped");
                return None;
            };
            let (device, _) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
            Some(device)
        }

        #[test]
        fn a_denoised_setup_the_viewer_refuses_gives_the_denoiser_up() {
            let _flags = flags();
            offered();
            let mut maker = Maker::default();
            maker.refuse(RENDER, DISPLAY, false, false);
            assert!(denoise_supported(), "a plain setup refused says nothing of the denoised one");
            maker.refuse(RENDER, DISPLAY, false, true);
            assert!(
                !denoise_supported(),
                "the guides are no longer asked for: the plain upscaler can draw"
            );
        }

        #[test]
        fn guides_the_video_memory_refused_give_the_denoiser_up() {
            let _flags = flags();
            offered();
            denoise_guides_refused();
            assert!(!denoise_supported());
        }

        #[test]
        fn a_denoiser_given_up_is_told_apart_from_one_the_mac_lacks() {
            let _flags = flags();
            // (as `support_on` leaves a Mac without it)
            DENOISE.store(false, Ordering::Relaxed);
            DENOISE_GAVE_UP.store(false, Ordering::Relaxed);
            assert!(!denoise_gave_up());
            denoise_failed("a test");
            assert!(!denoise_gave_up(), "nothing was there to give up");
            offered();
            assert!(!denoise_gave_up());
            denoise_failed("a test");
            assert!(!denoise_supported());
            assert!(denoise_gave_up());
        }

        /// A scaler kept serves again at its sizes, until the viewer refuses
        /// what it made with it: then it is not handed out at every frame
        /// for the same setup to fail again. Needs a GPU:
        /// `cargo test --workspace refused_scaler -- --ignored`.
        #[test]
        #[ignore = "requires a GPU"]
        fn gpu_a_refused_scaler_is_not_handed_out_again() {
            let _gpu = crate::test_gpu::lock();
            let _flags = flags();
            let Some(device) = gpu() else {
                return;
            };
            if support_on(&device) != crate::MetalFxSupport::Ready {
                eprintln!("no MetalFX on this device: skipped");
                return;
            }
            // SAFETY: the hal device is borrowed to retain the MTLDevice
            let raw = unsafe { device.as_hal::<Metal>().map(|hal| Retained::from(hal.raw_device())) }.expect("a Metal device");
            let scaler = make_plain(&raw, RENDER, DISPLAY, false).expect("a plain scaler");
            let mut maker = Maker {
                made: Some(((RENDER, DISPLAY, false, false), scaler)),
                ..Default::default()
            };
            assert!(
                maker.scaler(&device, RENDER, DISPLAY, false, false).is_some(),
                "kept: it serves again"
            );
            maker.refuse(RENDER, DISPLAY, false, false);
            assert!(maker.scaler(&device, RENDER, DISPLAY, false, false).is_none(), "refused: FSR draws");
            assert!(maker.working.is_none(), "and none is made for these sizes again");
        }

        /// A denoised scaler its worker could not make gives the denoiser
        /// up when the maker that asked for it hears of it, on the
        /// renderer's thread. Needs a GPU:
        /// `cargo test --workspace denoised_scaler_not_made -- --ignored`.
        #[test]
        #[ignore = "requires a GPU"]
        fn gpu_a_denoised_scaler_not_made_gives_the_denoiser_up_where_it_was_asked() {
            let _gpu = crate::test_gpu::lock();
            let _flags = flags();
            let Some(device) = gpu() else {
                return;
            };
            support_on(&device);
            // (whatever this Mac has: no denoised scaler is made here)
            offered();
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(None).expect("the maker's end is open");
            let mut maker = Maker {
                working: Some(((RENDER, DISPLAY, false, true), rx)),
                ..Default::default()
            };
            assert!(maker.scaler(&device, RENDER, DISPLAY, false, true).is_none());
            assert!(!denoise_supported(), "given up by the maker that asked");
            assert!(denoise_gave_up());
            assert!(maker.working.is_none(), "and not asked again");
            // (the device's own answer again, for the tests after this one)
            support_on(&device);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{Frame, Inputs};

    pub(crate) fn support_on(_: &wgpu::Device) -> crate::MetalFxSupport {
        crate::MetalFxSupport::NotMacOs
    }

    pub(crate) fn support() -> crate::MetalFxSupport {
        crate::MetalFxSupport::NotMacOs
    }

    pub(crate) fn reactive_supported() -> bool {
        false
    }

    pub(crate) fn denoise_supported() -> bool {
        false
    }

    pub(crate) fn denoise_gave_up() -> bool {
        false
    }

    pub(crate) fn denoise_guides_refused() {}

    /// No MetalFX outside macOS: never made.
    pub(crate) enum Scaler {}

    #[derive(Default)]
    pub(crate) struct Maker;

    impl Maker {
        pub(crate) fn scaler(&mut self, _: &wgpu::Device, _: (u32, u32), _: (u32, u32), _: bool, _: bool) -> Option<Scaler> {
            None
        }

        pub(crate) fn refuse(&mut self, _: (u32, u32), _: (u32, u32), _: bool, _: bool) {}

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

        pub(crate) fn denoises(&self) -> bool {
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
