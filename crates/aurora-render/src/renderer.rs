// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class2/deferred/alphaF.glsl,
//   newview/lldrawpoolalpha.cpp, newview/lldrawpoolalpha.h,
//   newview/lldrawpoolwaterexclusion.cpp, newview/lldrawpoolwaterexclusion.h,
//   newview/lldrawpoolwlsky.cpp, newview/lldrawpoolwlsky.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llheroprobemanager.cpp, newview/llheroprobemanager.h,
//   newview/llreflectionmap.cpp, newview/llreflectionmap.h,
//   newview/llreflectionmapmanager.cpp, newview/llreflectionmapmanager.h,
//   llinventory/llsettingssky.cpp, llinventory/llsettingssky.h,
//   newview/llsettingsvo.cpp, newview/llsettingsvo.h, newview/lltoolpie.cpp,
//   newview/lltoolpie.h, newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerdisplay.cpp, newview/llviewerdisplay.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h, newview/pipeline.cpp,
//   newview/app_settings/shaders/class1/deferred/postDeferredTonemap.glsl,
//   newview/app_settings/shaders/class1/deferred/shadowAlphaMaskF.glsl,
//   newview/app_settings/shaders/class3/deferred/spotLightF.glsl,
//   newview/app_settings/shaders/class3/environment/waterF.glsl
//     Copyright (C) 2007-2024, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Frame orchestration through wgpu's Vulkan backend:
//!
//! 1. cascaded sun shadows
//! 2. single-sample depth prepass (shared by SSAO, water, SSR, particles, TAA)
//! 3. ambient occlusion (optional): the Legacy SSAO at half resolution, or
//!    GTAO in compute (gtao.rs); then the sun's contact shadows in compute
//!    (contact_shadows.rs, optional)
//! 4. planar reflections: water and the nearest mirror (optional, reduced resolution)
//! 5. scene pass A: sky, terrain, opaque and masked geometry (MSAA, HDR);
//!    with MSAA, first a depth prepass of its multisampled depth
//! 6. copy of the resolved scene (refraction / SSR source)
//! 7. scene pass B: SSR, water, alpha-blended faces, particles
//! 8. TAA (optional), tonemapping, egui overlay
//!
//! This is the render thread's half of the renderer (render_thread.rs): the
//! [`Backend`] owns the window surface, the pipelines, the render targets,
//! the per-frame buffers and the readbacks, and turns a frame packet
//! (packet.rs) into GPU work. The scene's data (draw records, culling
//! tables, geometry, texture pages) belongs to the main thread's `Renderer`
//! (main_thread.rs): the backend only sees the handles a packet carries,
//! and it alone uses the queue.

use crate::curvature::Curvature;
use crate::gpu_cull::{
    BIN_PROBE, BIN_PROBE_SHADOW, BIN_REFL_MIRROR, BIN_REFL_WATER, BIN_SHADOW, BIN_SHADOW_ALPHA, BIN_SPOT, BIN_WATER_EXCLUSION, COUNT_PRE1,
    COUNT_PRE2, CullFrame, GpuCull, MAIN_BINS, REGION_PRE1, REGION_PRE2, SPOT_SHADOWS, frame_flags,
};
use crate::helpers::Helpers;
use crate::light_tiles::{self, LightCulling, LightSets};
use crate::packet::{Capture, FramePacket, FrameResult, SceneGpu, Spent, SurfaceState};
use crate::pipeline_cache::CachedPipelines;
use crate::types::*;
use crate::ui_frame::EguiFrame;
use crate::upload::FrameUploads;
use crate::writes::TrackedSink;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const CASCADES: usize = 3;
const MAX_LIGHTS: usize = 64;
/// Index in `FrameU::features` of the face-select pattern's texture slot
/// (common.wgsl FEATURE_FACE_SELECT_SLOT).
const FEATURE_FACE_SELECT_SLOT: usize = 2;
/// Bit of `FrameU::features[0]`: a temporal anti-aliasing blends the frames
/// (common.wgsl FEATURE_TEMPORAL_AA).
pub(crate) const FEATURE_TEMPORAL_AA: u32 = 2;
/// Tries at setting up the XR session for one VR request, and the wait
/// between them (`render_xr`).
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const XR_RETRIES: u8 = 3;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const XR_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(750);
/// `AURORA_DEMO_VR_CLOSED`: the frame the VR runtime is taken as closing at.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn demo_vr_closed() -> Option<u64> {
    static AT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| std::env::var("AURORA_DEMO_VR_CLOSED").ok()?.trim().parse().ok())
}
/// How often the runtime's events are read while no VR session runs: often
/// enough to let a closing runtime go within its grace of a few seconds
/// (`xr_frame::runtime_leaving`), one call to an in-process queue each time.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const XR_IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(250);
/// How long a snapshot's DLSS set aside waits for the next film frame
/// once the window's targets are back (`Backend::dlss_aside`): a film
/// export asks for it again within a frame or two.
const DLSS_ASIDE: std::time::Duration = std::time::Duration::from_secs(2);
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The G-buffer at the Standard precision: 8 bits per channel.
const GBUF_STANDARD: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// A colour target of 16 normalized bits per channel, on the device that has
/// it (`main_thread.rs` `open_device` asks for it where `gbuf_wide` holds).
pub(crate) const GBUF_WIDE: wgpu::Features = wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;

/// The adapter draws into that target, resolves it and filters it: what the
/// G-buffer needs of its format.
pub(crate) fn gbuf_wide(adapter: &wgpu::Adapter) -> bool {
    if !adapter
        .features()
        .contains(GBUF_WIDE | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    {
        return false;
    }
    let f = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Unorm);
    f.allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
        && f.flags.contains(
            wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4
                | wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE
                | wgpu::TextureFormatFeatureFlags::FILTERABLE,
        )
}

/// The G-buffer's format (octahedral normal, roughness, metallic). `high`
/// ([`NormalPrecision::high`]): 16 bits per channel, as the normals of
/// LLPipeline::addDeferredAttachments (indra/newview/pipeline.cpp,
/// GL_RGBA16; originally LGPL 2.1), in 8 bits' place: eight step the normal
/// by 0.45 degrees, and a mirror doubles it, so that the traced reflection
/// of a smooth face came in terraces, 30 cm apart at 20 m. `wide`: the
/// device draws 16 normalized bits at the pass's sample count
/// (`Backend::gbuf_wide`); without, 16-bit floats, the HDR target's format,
/// which every device draws and resolves at each sample count offered:
/// steps of 0.06 degrees at most.
pub(crate) fn gbuf_format(high: bool, wide: bool) -> wgpu::TextureFormat {
    match (high, wide) {
        (false, _) => GBUF_STANDARD,
        (true, true) => wgpu::TextureFormat::Rgba16Unorm,
        (true, false) => HDR_FORMAT,
    }
}

/// The G-buffer `s` asks of a renderer of `device` at `samples`: none, or
/// its format. `wide`: the sample counts of the 16 normalized bits
/// (`Backend::gbuf_wide`). The reflections count as traced with the sun's
/// shadows on only: nothing is traced without them (`rt_now`).
fn gbuf_wanted(device: &wgpu::Device, external: bool, wide: &[u32], s: &RenderSettings, samples: u32) -> Option<wgpu::TextureFormat> {
    let traced = s.shadow_resolution > 0 && crate::rt_shadows::traced(device, external, s.ray_tracing).reflections;
    s.gbuffer()
        .then(|| gbuf_format(s.normal_precision.high(s.ssr, traced), wide.contains(&samples)))
}

/// The G-buffer the scene's pipelines draw into: the settings' (`gbuf`,
/// [`gbuf_wanted`]), or the Standard one when only Ray Reconstruction's guides
/// ask for one (`rr`).
fn gbuf_drawn(gbuf: Option<wgpu::TextureFormat>, rr: bool) -> Option<wgpu::TextureFormat> {
    gbuf.or(rr.then_some(GBUF_STANDARD))
}

/// The base colour beside the G-buffer, for DLSS Ray Reconstruction's guides.
pub(crate) const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

static RR_UNTRACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The window's settings trace nothing for DLSS Ray Reconstruction to clean
/// up: ray tracing or its sun shadows off, or the shadows off (`rr_wanted`).
/// Preferences says so under a Ray Reconstruction chosen and ready; while
/// it waits for anything else (a resize, the guides compiling, a snapshot,
/// a DLSS failure) it says nothing.
pub fn rr_untraced() -> bool {
    RR_UNTRACED.load(std::sync::atomic::Ordering::Relaxed)
}
const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightU {
    pos_radius: [f32; 4],
    color_falloff: [f32; 4],
}

/// Projector of a light (types.rs `Projector`), kept apart from `LightU`:
/// every lit fragment reads the lights, few of them are projectors.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ProjectorU {
    matrix: [[f32; 4]; 4],
    /// Apex of the frustum, focus.
    origin: [f32; 4],
    /// Direction, depth of the frustum.
    dir: [f32; 4],
    /// Near distance, ambiance.
    params: [f32; 4],
    /// Texture slot.
    tex: [u32; 4],
}

/// Must match `Frame` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameU {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    eye_view_proj: [[f32; 4]; 4],
    inv_view_proj_rot: [[f32; 4]; 4],
    eye: [f32; 4],
    camera_pos: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    ground_color: [f32; 4],
    fog: [f32; 4],
    params: [f32; 4],
    cascade_splits: [f32; 4],
    screen: [f32; 4],
    misc: [f32; 4],
    clip_plane: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    water_fog: [f32; 4],
    water_params: [f32; 4],
    water_waves: [f32; 4],
    water_normal: [f32; 4],
    water_air_vp: [[f32; 4]; 4],
    water_air_inv_vp: [[f32; 4]; 4],
    water_air: [f32; 4],
    /// The connected regions' water (min x, min y, max x, max y): past it
    /// the water lies at `water_air[2]` (`FrameParams::void_water`).
    water_void: [f32; 4],
    mirror_plane: [f32; 4],
    mirror_box: [[f32; 4]; 4],
    mirror_view_proj: [[f32; 4]; 4],
    sky_light: [f32; 4],
    sky_sunlight: [f32; 4],
    sky_ambient: [f32; 4],
    sky_blue_horizon: [f32; 4],
    sky_blue_density: [f32; 4],
    sky_glow: [f32; 4],
    sky_cloud_color: [f32; 4],
    sky_cloud_pd1: [f32; 4],
    sky_cloud_pd2: [f32; 4],
    sky_sun: [f32; 4],
    sky_moon: [f32; 4],
    sky_misc: [f32; 4],
    tex_slots: [u32; 4],
    sky_ll: [f32; 4],
    sky_obj_light: [f32; 4],
    sky_optics: [f32; 4],
    sky_optics_tex: [u32; 4],
    /// Night sky (stars.rs `StarFrame::uniform`).
    sky_stars: [[f32; 4]; 3],
    /// The pass's target size for the stars' footprint (width, height,
    /// 1/w, 1/h; 0: `screen`), for the reflections that keep the main
    /// view's `screen` but draw smaller.
    sky_star_pass: [f32; 4],
    studio_aurora: [[f32; 4]; 4],
    anim_clock: [u32; 4],
    selection_color: [f32; 4],
    /// The poser's hovered part: bit j for palette joint j (shaders'
    /// `in_poser_part`).
    part_joints: [[u32; 4]; 2],
    part_classes: [[u32; 4]; 8],
    rez_gradient: [[f32; 4]; 3],
    cascade_vp: [[[f32; 4]; 4]; CASCADES],
    lights: [LightU; MAX_LIGHTS],
    /// Which of `lights` a fragment walks (light_tiles.rs).
    light_sets: LightSets,
    /// Projector of light `i`, for the lights of `light_projectors`.
    projectors: [ProjectorU; MAX_LIGHTS],
    /// Bit `i` (low word, then high word): light `i` is a projector.
    light_projectors: [u32; 4],
    /// World to the clip space of each projector shadow map.
    spot_vp: [[[f32; 4]; 4]; SPOT_SHADOWS],
    /// Light of each projector shadow map (-1: none).
    spot_lights: [[i32; 4]; SPOT_SHADOWS / 4],
    /// What each map leaves of its shadows unlit: 1 - fade (spotLightF's
    /// shadow_fade).
    spot_fade: [[f32; 4]; SPOT_SHADOWS / 4],
    /// x: 1 when the shading takes the contact shadows (main view only).
    contact: [f32; 4],
    /// x: common.wgsl FEATURE_* bits, the same in every pass.
    features: [u32; 4],
    /// The motion vectors' projections, without the TAA jitter (main view
    /// only): this frame's and the last frame's of a position relative to
    /// `eye`, and this frame's clip space to the last frame's.
    motion_vp: [[f32; 4]; 4],
    motion_prev_vp: [[f32; 4]; 4],
    motion_reproj: [[f32; 4]; 4],
    /// Rain prototype: x how hard it rains (0..1).
    rain: [f32; 4],
    /// Rain prototype's wetness memory: its corner (xy) and size (z, 0:
    /// none), w how hard it rained while it was wetted (the wet ground's
    /// strength once it stopped).
    rain_wet: [f32; 4],
    /// The memory's last corner (xy), the time since its last update (z,
    /// s; < 0: no history), w how soaked a place new to it is (the rain's
    /// time so far, then drying).
    rain_wet_step: [f32; 4],
    /// Rain prototype's look: x puddles (0/1), y how far the wet ground is
    /// drawn (m).
    rain_look: [f32; 4],
    /// Rain prototype's wind: xy how far it has carried the drops (m), zw
    /// the wind now (m/s).
    rain_wind: [f32; 4],
    /// Snow cover: x how hard it snows (0..1), y how deep the snow lies on
    /// a place new to the memory (0..1), z 1 while rain melts it, w the
    /// detail texture's slot (0: none).
    snow_cover: [f32; 4],
    /// Snow footprints' map: its corner (xy), size (z, 0: none), w how many
    /// `snow_stamps` this frame.
    snow_trail: [f32; 4],
    /// Its last corner (xy), the time since (z, s; < 0: none), w how hard
    /// it snows (the prints fill in).
    snow_trail_step: [f32; 4],
    /// Feet set down this frame: x, y (m), the foot's heading (rad), its
    /// half length (m).
    snow_stamps: [[f32; 4]; crate::types::SNOW_STAMPS],
    /// The lightning's glow in the sky: xy the way to it, z its height
    /// (sine), w how bright.
    lightning: [f32; 4],
    /// The aurora (`RainLook::aurora`).
    aurora: [f32; 4],
    /// The main view of a photo tile: its part of the photo
    /// ([`photo_part`]); zero otherwise. The screen-space reflections fade
    /// at the photo's edges, not the tile's.
    photo: [f32; 4],
    /// x: the material textures' mip bias (main view under FSR drawing the
    /// world smaller, [`crate::fsr::mip_bias`]); 0 in every other pass.
    tex_lod: [f32; 4],
    /// x: 1 when the shading reads the soft shadows' mask (main view only);
    /// y: the share of the light the sun's shadows let through
    /// (1 - the shadow intensity), in every pass; z: the projectors'
    /// light size in metres for their soft shadows (0 = the 5-tap filter of
    /// before), main view only. In the pick view w excludes Ignore Object.
    soft: [f32; 4],
    /// The soles' heights of `snow_stamps` (m), four to a vec4.
    snow_stamp_z: [[f32; 4]; crate::types::SNOW_STAMPS / 4],
    /// x: how far the snow lying is drawn (m), whatever falls
    /// (`RainLook::snow_distance`); yzw unused.
    snow_far: [f32; 4],
    /// Planet curvature (`Curvature::uniform`): xy the main camera, z 1 / 2R.
    curvature: [f32; 4],
    /// Aurora Weather's fog (fog.rs `frame_terms`; zero: none).
    fog_look: [[f32; 4]; 7],
    /// Aurora Weather's tint, gust and fall (`WeatherTint::uniform`; zero:
    /// none).
    weather_tint: [[f32; 4]; 4],
    /// Aurora Weather's debris pictures (`DebrisLook::pictures`): [0..2]
    /// the leaves', [2..4] the paper's; zero: none.
    debris_pictures: [[u32; 4]; 4],
}

/// Must match `ShadowParams` in object.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShadowU {
    vp: [[f32; 4]; 4],
    anim_clock: [u32; 4],
    /// x: 1 for the rain prototype's shelter map (`fs_shadow`)
    kind: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostU {
    exposure: f32,
    output_srgb: f32,
    tonemapper: f32,
    fxaa: f32,
    sharpen: f32,
    glow: f32,
    debug_glow: f32,
    legacy_gamma: f32,
    bloom: f32,
    bloom_threshold: f32,
    bloom_knee: f32,
    bloom_norm: f32,
    tonemap_mix: f32,
    /// Written on the GPU by `Exposure::encode`; 1 until then.
    auto_exposure: f32,
    /// A cut-out photo (cutout.rs): 1 the snapshot, 2 the live view over
    /// its checkerboard, 3 the live view over `cutout_key`.
    cutout: f32,
    /// One step of a color channel of the target ([`dither_step`]).
    dither: f32,
    /// The part of the photo the frame draws ([`photo_part`]).
    photo_part: [f32; 4],
    /// The key color of a cut-out live view (`FrameParams::cutout_key`),
    /// linear RGB.
    cutout_key: [f32; 4],
}

/// One step of a color channel of `format`, for the noise the post pass
/// adds before the target rounds its color (post.wgsl `dithered`): 0 for a
/// format with no steps to hide (floats) or one this does not know.
fn dither_step(format: wgpu::TextureFormat) -> f32 {
    use wgpu::TextureFormat as F;
    match format {
        F::Bgra8Unorm | F::Bgra8UnormSrgb | F::Rgba8Unorm | F::Rgba8UnormSrgb => 1.0 / 255.0,
        F::Rgb10a2Unorm => 1.0 / 1023.0,
        _ => 0.0,
    }
}

/// Where `PostU::auto_exposure` sits in the post uniforms.
const POST_AUTO_EXPOSURE_OFFSET: u64 = std::mem::offset_of!(PostU, auto_exposure) as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlowU {
    delta: [f32; 2],
    strength: f32,
    _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SmaaU {
    rt: [f32; 4],
    output_srgb: f32,
    _pad: [f32; 3],
}

/// SMAA 1x (preset high) as Firestorm's RenderFSAAType 2: edge detection,
/// blending weights and neighborhood blending after the post pass, which
/// then renders into an 8-bit gamma-encoded image.
struct Smaa {
    layout: wgpu::BindGroupLayout,
    post_ldr: wgpu::RenderPipeline,
    edge: wgpu::RenderPipeline,
    weights: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    area: wgpu::TextureView,
    search: wgpu::TextureView,
    sampler: wgpu::Sampler,
    buffer: wgpu::Buffer,
}

/// Screen-sized SMAA images and the bind group of each pass (the texture a
/// pass writes is replaced by `dummy` in its own bind group).
struct SmaaTargets {
    ldr: wgpu::TextureView,
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    bgs: [wgpu::BindGroup; 3],
}

impl Smaa {
    const LDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// `post_layouts`: the post pass's groups (scene image, bloom).
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        post_layouts: [&wgpu::BindGroupLayout; 2],
        surface_format: wgpu::TextureFormat,
    ) -> Smaa {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let (area_t, area) = make_view(device, "smaa area", 160, 560, wgpu::TextureFormat::Rg8Unorm, 1, usage);
        let (search_t, search) = make_view(device, "smaa search", 64, 16, wgpu::TextureFormat::R8Unorm, 1, usage);
        let upload = |t: &wgpu::Texture, bytes: &[u8], w: u32, h: u32, bpp: u32| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: t,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * bpp),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        };
        upload(&area_t, include_bytes!("smaa/area.bin"), 160, 560, 2);
        upload(&search_t, include_bytes!("smaa/search.bin"), 64, 16, 1);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("smaa"),
            entries: &[
                float_tex(0),
                float_tex(1),
                float_tex(2),
                float_tex(3),
                float_tex(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(6, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smaa"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("smaa"),
            size: std::mem::size_of::<SmaaU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let desc = |label: &'static str, vs: &'static str, fs: &'static str, format: wgpu::TextureFormat| PipeDesc {
            label,
            vs,
            fs: Some(fs),
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            a2c: false,
            samples: 1,
            format: Some(format),
            gbuf: None,
            albedo: false,
            range: None,
            depth_format: None,
            depth_bias: Default::default(),
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("smaa"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/smaa.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("smaa"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let edge = make_pipeline(
            device,
            &module,
            &pl,
            desc("smaa edges", "vs_smaa", "fs_smaa_edge", wgpu::TextureFormat::Rg8Unorm),
        );
        let weights = make_pipeline(device, &module, &pl, desc("smaa weights", "vs_smaa", "fs_smaa_weights", Self::LDR));
        let blend = make_pipeline(device, &module, &pl, desc("smaa blend", "vs_smaa", "fs_smaa_blend", surface_format));
        let post_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post ldr"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post ldr"),
            bind_group_layouts: &[Some(post_layouts[0]), Some(post_layouts[1])],
            immediate_size: 0,
        });
        let post_ldr = make_pipeline(device, &post_module, &post_pl, desc("post ldr", "vs_post", "fs_post", Self::LDR));
        Smaa {
            layout,
            post_ldr,
            edge,
            weights,
            blend,
            area,
            search,
            sampler,
            buffer,
        }
    }

    fn make_targets(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        dummy: &wgpu::TextureView,
        width: u32,
        height: u32,
        surface_srgb: bool,
    ) -> SmaaTargets {
        let (w, h) = (width.max(1), height.max(1));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let ldr = make_view(device, "smaa color", w, h, Self::LDR, 1, usage).1;
        let edges = make_view(device, "smaa edges", w, h, wgpu::TextureFormat::Rg8Unorm, 1, usage).1;
        let weights = make_view(device, "smaa weights", w, h, Self::LDR, 1, usage).1;
        let u = SmaaU {
            rt: [1.0 / w as f32, 1.0 / h as f32, w as f32, h as f32],
            output_srgb: if surface_srgb { 1.0 } else { 0.0 },
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
        let bg = |color: &wgpu::TextureView, e: &wgpu::TextureView, b: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("smaa"),
                layout: &self.layout,
                entries: &[
                    tex(0, color),
                    tex(1, e),
                    tex(2, b),
                    tex(3, &self.area),
                    tex(4, &self.search),
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: self.buffer.as_entire_binding(),
                    },
                ],
            })
        };
        let bgs = [bg(&ldr, dummy, dummy), bg(&ldr, &edges, dummy), bg(&ldr, dummy, &weights)];
        SmaaTargets { ldr, edges, weights, bgs }
    }

    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        t: &SmaaTargets,
        surface: &wgpu::TextureView,
        ts: Option<wgpu::RenderPassTimestampWrites>,
    ) {
        let passes: [(&wgpu::TextureView, &wgpu::RenderPipeline, &wgpu::BindGroup); 3] = [
            (&t.edges, &self.edge, &t.bgs[0]),
            (&t.weights, &self.weights, &t.bgs[1]),
            (surface, &self.blend, &t.bgs[2]),
        ];
        let mut ts = ts;
        for (i, (target, pipe, bg)) in passes.into_iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("smaa"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: if i == 2 { ts.take() } else { None },
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// The irradiance pass of LLReflectionMapManager: direct light only, without
/// the sky ambient (LLSettingsVOSky::applySpecial) nor the hemisphere colours
/// the surfaces of a sky with a probe ambiance take it from (shade_pbr); no
/// clouds (LLDrawPoolWLSky::renderDeferred); the sky's blue_horizon and
/// blue_density at their HSL lightness (RenderDesaturateIrradiance,
/// draw_color), so that the sky does not tint the world's ambient blue; the
/// `lights` local lights times `light_scale` (mLightScale).
fn irradiance_pass_uniforms(u: &mut FrameU, light_scale: f32, lights: usize) {
    let lightness = |c: [f32; 4]| {
        let l = (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) * 0.5;
        [l, l, l, c[3]]
    };
    u.sky_blue_horizon = lightness(u.sky_blue_horizon);
    u.sky_blue_density = lightness(u.sky_blue_density);
    let no_light = |c: [f32; 4]| [0.0, 0.0, 0.0, c[3]];
    u.sky_ambient = no_light(u.sky_ambient);
    u.sky_zenith = no_light(u.sky_zenith);
    u.sky_horizon = no_light(u.sky_horizon);
    u.ground_color = no_light(u.ground_color);
    u.sky_cloud_color[3] = 0.0;
    for light in &mut u.lights[..lights] {
        for channel in &mut light.color_falloff[..3] {
            *channel *= light_scale;
        }
    }
}

/// The projector shadow maps of a frame: each projector of the frame's list
/// that casts shadows, with the view-projection of its map. None without
/// shadows (reflections, probe faces and impostor pictures draw none), nor
/// for a projector among the first `traced` lights, whose shadows the
/// traced lights' pass draws (`Renderer::traced_projectors`).
fn spot_shadow_views(
    f: &FrameParams,
    limit: usize,
    shelter: Option<(usize, Mat4)>,
    traced: usize,
) -> [Option<(SpotShadow, Mat4)>; SPOT_SHADOWS] {
    let mut views: [Option<(SpotShadow, Mat4)>; SPOT_SHADOWS] = std::array::from_fn(|k| {
        let s = f.spot_shadows[k].filter(|_| k < limit);
        let s = s.filter(|s| f.shadows && projector_map_drawn(s.light, traced))?;
        let light = f.lights.get(s.light as usize).filter(|_| (s.light as usize) < MAX_LIGHTS)?;
        Some((s, light.projector?.shadow_matrix))
    });
    // Aurora Weather: while it rains (or the ground is still wet, see
    // `Backend::rain_shelter`), map `shelter` is the shelter map, the depth
    // of what is overhead seen straight down: the first map past the
    // projectors' (`projector_shadows::shelter_slot`), so that none of them
    // loses its shadow; the last projector's only at the full budget. No
    // light uses it (`RAIN_SHELTER_LIGHT` in the frame's spot lights).
    if let Some((slot, vp)) = shelter.filter(|&(k, _)| k < SPOT_SHADOWS) {
        views[slot] = Some((
            SpotShadow {
                light: u32::MAX,
                fade: 0.0,
            },
            vp,
        ));
    }
    views
}

/// Whether the traced passes light and shadow by the frame's light,
/// `sun_dir`: the one that shades, the moon's at night as the shadow maps'
/// (world/env.rs: the sun when it is up, else the moon, else straight down;
/// LLEnvironment::getLightDirection). Tracing only while the sun was
/// visible let the moon through every roof.
fn traced_light_up(sun_dir: Vec3) -> bool {
    sun_dir.z > 0.0
}

/// Whether the shadow map of the projector at `light` in the frame's list is
/// drawn while the first `traced` lights are traced: only past them.
fn projector_map_drawn(light: u32, traced: usize) -> bool {
    light as usize >= traced
}

/// With the shadows off, how long the shelter map drawn alone is kept while
/// the camera stays in its texel (what is built or moved under a roof shows
/// within it).
const SHELTER_REFRESH: Duration = Duration::from_secs(1);

/// The shelter map's entry in the frame's spot lights: not a light, and not
/// -1 either (an empty slot's).
const RAIN_SHELTER_LIGHT: i32 = -2;

/// The shelter map: 80 m square around the camera, from 60 m above it to
/// 60 m below, looking straight down, `map_px` texels a side; snapped to
/// whole texels on the world's grid, so that a texel covers the same ground
/// whatever the camera does. Snapped to whole metres (3.2 texels of a 256 px
/// map, 6.4 of a 512 px one), every step moved the whole map onto a grid
/// shifted by part of a texel: the edges of the lying snow, of the cover
/// over it and of deep snow popped as the camera moved or orbited.
fn rain_shelter_matrix(camera: Vec3, map_px: u32) -> Mat4 {
    // looking down -Z with +Y up, the view is a plain translation; the
    // orthographic projection (right-handed, depth 0 at the top to 1 at
    // the bottom, like the projectors' maps) then scales it
    const HALF: f32 = 40.0;
    const DEPTH: f32 = 120.0;
    // (HALF is a whole number of texels at any power-of-two size: the map's
    // edges, and so every texel boundary, fall on multiples of a texel)
    let texel = 2.0 * HALF / map_px.max(2) as f32;
    let (cx, cy, top) = (
        (camera.x / texel).round() * texel,
        (camera.y / texel).round() * texel,
        camera.z.round() + DEPTH * 0.5,
    );
    Mat4::from_cols(
        Vec4::new(1.0 / HALF, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / HALF, 0.0, 0.0),
        Vec4::new(0.0, 0.0, -1.0 / DEPTH, 0.0),
        Vec4::new(-cx / HALF, -cy / HALF, top / DEPTH, 1.0),
    )
}

/// Screen-space glow as LLPipeline::generateGlow / combineGlow (originally LGPL 2.1,
/// Linden Research / Firestorm): the glow amount accumulated in the scene
/// alpha is extracted from the gamma-corrected image into 512x512 8-bit
/// targets, blurred RenderGlowIterations (2) x 2 times, then added.
struct Glow {
    /// [0] / [1] blur ping-pong (the result ends in [1]), [2] extraction.
    views: [wgpu::TextureView; 3],
    extract: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    /// Blur sources: ([2], h), ([0], v), ([1], h); passes use 0, 1, 2, 1.
    blur_bgs: [wgpu::BindGroup; 3],
}

impl Glow {
    const SIZE: u32 = 512;
    /// RenderGlowWidth / glow resolution (RenderGlowResolutionPow 9).
    const DELTA: f32 = 1.3 / 512.0;
    /// RenderGlowStrength.
    const STRENGTH: f32 = 0.325;

    fn new(device: &wgpu::Device, post_layout: &wgpu::BindGroupLayout) -> Glow {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let views = [0, 1, 2].map(|i| make_view(device, &format!("glow {i}"), Self::SIZE, Self::SIZE, fmt, 1, usage).1);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glow"),
            entries: &[
                float_tex(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let ubuf = |delta: [f32; 2]| {
            let u = GlowU {
                delta,
                strength: Self::STRENGTH,
                _pad: 0.0,
            };
            crate::gpu_alloc::buffer_init(device, "glow params", bytemuck::bytes_of(&u), wgpu::BufferUsages::UNIFORM)
        };
        let h = ubuf([Self::DELTA, 0.0]);
        let v = ubuf([0.0, Self::DELTA]);
        let bg = |src: &wgpu::TextureView, u: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glow"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: u.as_entire_binding(),
                    },
                ],
            })
        };
        let blur_bgs = [bg(&views[2], &h), bg(&views[0], &v), bg(&views[1], &h)];
        let desc = |label: &'static str, vs: &'static str, fs: &'static str| PipeDesc {
            label,
            vs,
            fs: Some(fs),
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            a2c: false,
            samples: 1,
            format: Some(fmt),
            gbuf: None,
            albedo: false,
            range: None,
            depth_format: None,
            depth_bias: Default::default(),
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        let post_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glow extract"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glow extract"),
            bind_group_layouts: &[Some(post_layout)],
            immediate_size: 0,
        });
        let extract = make_pipeline(device, &post_module, &post_pl, desc("glow extract", "vs_post", "fs_glow_extract"));
        let blur_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glow blur"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/glow.wgsl").into()),
        });
        let blur_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glow blur"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let blur = make_pipeline(device, &blur_module, &blur_pl, desc("glow blur", "vs_glow", "fs_glow_blur"));
        Glow {
            views,
            extract,
            blur,
            blur_bgs,
        }
    }

    /// Extraction from the scene image (`post_bg`), then the blur passes.
    fn encode(&self, encoder: &mut wgpu::CommandEncoder, post_bg: &wgpu::BindGroup) {
        let run = |encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, pipe: &wgpu::RenderPipeline, bg: &wgpu::BindGroup| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glow"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
        };
        run(encoder, &self.views[2], &self.extract, post_bg);
        for (i, b) in [0usize, 1, 2, 1].into_iter().enumerate() {
            run(encoder, &self.views[i % 2], &self.blur, &self.blur_bgs[b]);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TaaU {
    /// This frame's clip space, without the jitter, to the last frame's
    /// (`camera_reproj`).
    reproj: [[f32; 4]; 4],
    params: [f32; 4],
    /// x: 1 when the motion vectors move the history (`taa_motion_now`);
    /// yz: where the jitter moved the image, in uv (y down).
    motion: [f32; 4],
}

/// This frame's clip space, without the jitter, to the last frame's (FSR's
/// `motion_reproj` and the TAA pass's). The inverse and the product are in
/// f64, so they add no error of their own to the two f32 view-projections.
fn camera_reproj(prev_vp: Mat4, unjittered_vp: Mat4) -> Mat4 {
    (prev_vp.as_dmat4() * unjittered_vp.as_dmat4().inverse()).as_mat4()
}

/// The TAA pass's uniform. Its static path (`fs_taa`: the sky, the water and
/// what did not move) unprojects the pixel where the jittered sample really
/// was, `jitter` (in pixels, y down) before the pixel, and moves it by the
/// camera alone through `reproj`, as FSR's `camera_motion` does: a still
/// pixel reads its own history. It used to unproject the pixel's centre
/// through the jittered inverse, which read the history one jitter away, and
/// a still scene trembled with each frame's sub-pixel offset (#3649). The
/// motion path's vectors already leave the jitter out.
fn taa_uniform(reproj: Mat4, reset: bool, world_size: (u32, u32), motion: bool, jitter: glam::Vec2) -> TaaU {
    TaaU {
        reproj: reproj.to_cols_array_2d(),
        params: [if reset { 1.0 } else { 0.0 }, 0.1, world_size.0 as f32, world_size.1 as f32],
        motion: [
            if motion { 1.0 } else { 0.0 },
            jitter.x / world_size.0 as f32,
            jitter.y / world_size.1 as f32,
            0.0,
        ],
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SsaoU {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    params: [f32; 4],
}

struct Taa {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    history: [wgpu::TextureView; 2],
    /// bind group `i` reads history[1 - i] and is used when writing history[i]
    bind_groups: [wgpu::BindGroup; 2],
    /// post bind group reading history[i]
    post_bgs: [wgpu::BindGroup; 2],
    /// The normals and motion target of the depth prepass when GTAO has
    /// none to share (`motion_view`); its bind groups read
    /// whichever one existed when they were made (`remake_taa` follows
    /// every rebuild of the targets).
    motion: Option<wgpu::TextureView>,
    /// FSR 3.1 in the place of the TAA pass (`AURORA_FSR=1`, fsr.rs), with
    /// the post bind group reading its image.
    fsr: Option<(crate::fsr::Fsr, wgpu::BindGroup)>,
    /// DLSS in FSR's place (`AURORA_DLSS=1`, dlss.rs), with the post bind
    /// group reading its image; FSR stays beside it for the display depth
    /// and for the day DLSS fails.
    dlss: Option<(crate::dlss::Dlss, wgpu::BindGroup)>,
    /// Apple MetalFX in FSR's place on macOS (`AURORA_METALFX=1`,
    /// metalfx.rs), with the post bind group reading its image; FSR stays
    /// beside it as for DLSS.
    metalfx: Option<(crate::metalfx::MetalFx, wgpu::BindGroup)>,
    parity: usize,
    reset: bool,
}

/// The depth prepass's colour target this frame, when something reads the
/// motion (`Backend::motion_now`): the mesh normals (xy) and each pixel's
/// screen motion (zw, object.wgsl `depth_normal`). GTAO's normals when its
/// targets exist (TAA then reads the same), else TAA's own, else the motion
/// blur's (`Backend::prepass_motion`).
fn motion_view<'a>(
    motion_now: bool,
    targets: &'a Targets,
    taa: Option<&'a Taa>,
    blur: Option<&'a wgpu::TextureView>,
) -> Option<&'a wgpu::TextureView> {
    if !motion_now {
        return None;
    }
    targets
        .gtao
        .as_ref()
        .map(|g| &g.normals)
        .or_else(|| taa.and_then(|t| t.motion.as_ref()))
        .or(blur)
}

/// The coverage from which a blended face gives FSR and TAA its own depth
/// and motion (`fsr_blend_normal`): the glass faint enough to show what lies
/// behind keeps its edges anti-aliased, the softest fringes (smoke, hair
/// tips) leave the motion to what is behind them.
const FSR_BLEND_ALPHA: f64 = 0.1;

/// The opacity from which a blended texel is drawn into the depth the
/// occlusion and the contact shadows read (`fs_depth_occlusion`): opaque to
/// the eye, where the Legacy Viewer's shadows stop treating a face as
/// semi-transparent (`alpha < 0.88`, shadowAlphaMaskF.glsl). From one
/// half, as before, what stands behind a pane of glass took the pane's
/// occlusion instead of its own wherever the glass was a little more
/// opaque, along the texels of its streaks. The shading fades the terms in
/// from there (`blend_screen_share`, common.wgsl).
pub(crate) const SCREEN_BLEND_ALPHA: f64 = 0.88;

/// The opacity from which a blended texel is a solid surface: it takes the
/// screen-space terms whole (`blend_screen_share`), and it is in the solid
/// depth a blended fragment is measured against (`Targets::solid_depth`).
pub(crate) const SCREEN_SOLID_ALPHA: f64 = 0.95;

/// FSR's upscale ratio under `aa`, none without FSR.
fn fsr_ratio(aa: AntiAliasing) -> Option<f32> {
    match aa {
        AntiAliasing::Fsr(q) => Some(q.ratio()),
        _ => None,
    }
}

/// `AURORA_FSR_BLEND_MOTION=0`: the blended faces give FSR no motion of
/// their own, nor DLSS frame generation with Ray Reconstruction, which
/// reads the same (`dlss_inputs`) (read once).
fn fsr_blend_motion() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_FSR_BLEND_MOTION").map_or(true, |v| v.trim() != "0"))
}

/// `AURORA_TAA_BLEND_MOTION=0`: the blended faces give TAA no depth and no
/// motion of their own, as before (read once).
fn taa_blend_motion() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_TAA_BLEND_MOTION").map_or(true, |v| v.trim() != "0"))
}

/// The replay of a frame's write journal is logged over this (ms).
const SLOW_WRITES_MS: f32 = 4.0;

/// Work of the helper threads (`Backend::finishers`).
fn finish_encoder(encoder: wgpu::CommandEncoder) -> wgpu::CommandBuffer {
    encoder.finish()
}

/// View-projection matrix for positions given relative to `eye`, a point
/// at or near the camera of `view`.
///
/// The object shaders subtract `eye` from the translation of the model
/// matrix before anything else, so every product works on distances from
/// the camera, not on region coordinates. High above the ground those are
/// too coarse in single precision (steps of 0.24 mm between 2048 and
/// 4096 m): each vertex then landed up to a pixel away from its place on
/// close objects, somewhere else whenever the view changed (edges trembling
/// while the camera moves). LL viewers have the same steps per object (the
/// model-view matrix is multiplied on the CPU), not per vertex.
///
/// `exact`: `eye` is the very position `view` looks from (the main camera).
/// The relative view is then its rotation alone; the translation of `view`
/// (minus the rotated eye, rounded to those same steps) is left out.
/// Otherwise the translation left is computed in double precision.
pub fn eye_view_proj(proj: Mat4, view: Mat4, eye: Vec3, exact: bool) -> Mat4 {
    let relative = if exact {
        Mat4::from_mat3(glam::Mat3::from_mat4(view))
    } else {
        (view.as_dmat4() * glam::DMat4::from_translation(eye.as_dvec3())).as_mat4()
    };
    proj * relative
}

/// Inverse of the projection by the view's rotation alone: it turns a screen
/// point into a direction from the camera. The sky took its directions from
/// the full inverse minus the camera position, both rounded to the f32 of
/// region coordinates: at skybox heights they shook by about a pixel from one
/// frame to the next as the camera moved (#1059).
pub(crate) fn inv_view_proj_rot(proj: Mat4, view: Mat4) -> Mat4 {
    let rotation = glam::DMat4::from_mat3(glam::Mat3::from_mat4(view).as_dmat3());
    (proj.as_dmat4() * rotation).inverse().as_mat4()
}

/// AURORA_EYE_RELATIVE=0: object vertices transformed in region coordinates,
/// as before (comparison).
fn eye_relative_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("AURORA_EYE_RELATIVE").is_none_or(|v| v != "0"))
}

/// Halton(2,3) jitter sequence in [-0.5, 0.5].
fn halton(i: u64, base: u64) -> f32 {
    let mut f = 1.0f32;
    let mut r = 0.0f32;
    let mut i = i;
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r - 0.5
}

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no compatible Vulkan adapter found: {0}")]
    NoAdapter(String),
    #[error("device request failed: {0}")]
    Device(String),
    #[error("surface error: {0}")]
    Surface(String),
    #[error("the graphics driver lost the device while the viewer was starting (see the log)")]
    DeviceLost,
    #[error("the graphics card's video memory is full")]
    VideoMemoryFull,
}

/// A device lost while the backend is being made: the error, at the points
/// where wgpu's `create_buffer_init` used to panic on a buffer that could
/// not be made ("water effects" on Intel Iris Xe, #1892;
/// `gpu_alloc::buffer_init` no longer panics there). Nothing fails on its
/// own: a lost device takes every call without a word. As in `Backend`'s
/// `Drop` (#1650), the surface is left to the process.
fn lost_at_start(lost: &crate::device_lost::DeviceLost, surface: &Arc<wgpu::Surface<'static>>) -> Result<(), RenderError> {
    if !lost.get() {
        return Ok(());
    }
    std::mem::forget(surface.clone());
    Err(RenderError::DeviceLost)
}

/// `AURORA_DLSS_RR_BEHIND=1` (debug, docs/TESTING.md): Ray Reconstruction's
/// depth, motion and guides stay those of the opaque surface behind the
/// blended faces opaque to the eye (`RrInputs`), to compare. The impostor
/// cards are in scene pass A, so they stay in all three.
fn rr_inputs_behind() -> bool {
    static BEHIND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *BEHIND.get_or_init(|| std::env::var("AURORA_DLSS_RR_BEHIND").is_ok_and(|v| v == "1"))
}

/// The depth and motion DLSS Ray Reconstruction reads, one surface for
/// depth, motion and guide normal as NVIDIA's RR guide asks (3.4.1): the
/// motion copied from the depth prepass before the occlusion's passes draw
/// into it (GTAO's normals, or TAA's motion), with none of its own where an
/// impostor card is nearer (they have no prepass: the card's depth moves
/// the pixel, `fs_impostor_still`); the depth once scene pass A is drawn
/// (the prepass's and the cards'). Then the blended faces opaque to the eye
/// (`SCREEN_BLEND_ALPHA`, the heads, bodies and hair that look solid) are
/// drawn over both (`rr_blend`), their mesh normal marked in the motion's
/// xy (object.wgsl `NORMAL_RR_FACE`), where the guides take that face's normal and
/// colour instead of scene pass A's G-buffer (dlss_guides.wgsl): a blended
/// avatar moving over a wall keeps its own history. Fainter blended faces
/// and the water keep the surface behind them in all three (the guide's
/// choice for a transparent surface without specular motion, 3.4.1, and
/// for refraction, 3.5): they are in the colour alone.
/// `AURORA_DLSS_RR_BEHIND=1` leaves those blended faces out
/// (`rr_inputs_behind`). Made only with the pipelines that draw the guides
/// (`rr_compiled`), as part of the targets.
struct RrInputs {
    depth: (wgpu::Texture, wgpu::TextureView),
    motion: (wgpu::Texture, wgpu::TextureView),
}

/// A planar reflection render target.
struct ReflTarget {
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    width: u32,
    height: u32,
}

struct Targets {
    color_msaa: Option<wgpu::TextureView>,
    color_tex: wgpu::Texture,
    color: wgpu::TextureView,
    /// Multisampled depth (MSAA only; otherwise `depth_ss` is the scene depth).
    depth_msaa: Option<wgpu::TextureView>,
    depth_msaa_tex: Option<wgpu::Texture>,
    /// A copy of the scene depth (same size and samples) the rigged blended
    /// faces draw into, writing their depth as they go
    /// (`RiggedBlendDepth::Layered` and `Layers`, made on its first use).
    blend_layers: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// The lists of the blended fragments of each pixel
    /// (`RiggedBlendDepth::Exact`, made on its first use).
    blend_exact: Option<crate::blend_exact::Lists>,
    /// Single-sample depth from the prepass.
    depth_ss_tex: wgpu::Texture,
    depth_ss: wgpu::TextureView,
    /// Nearest water/exclusion surface, ordered by view distance even inside near.
    water_interface: wgpu::TextureView,
    water_mask: wgpu::TextureView,
    scene_copy_tex: wgpu::Texture,
    scene_copy: wgpu::TextureView,
    /// G-buffer (normal, roughness, metallic) for SSR.
    gbuf_msaa: Option<wgpu::TextureView>,
    gbuf: Option<wgpu::TextureView>,
    /// Base colour beside it, for Ray Reconstruction (`rr_guides`).
    albedo_msaa: Option<wgpu::TextureView>,
    pub(crate) albedo: Option<wgpu::TextureView>,
    /// Ray Reconstruction's depth and motion, with its base colour.
    rr_inputs: Option<RrInputs>,
    /// SSAO raw and blurred (half resolution).
    ao: Option<(wgpu::TextureView, wgpu::TextureView, u32, u32)>,
    /// GTAO's targets (gtao.rs), when its method is chosen or `AURORA_AO`
    /// keeps both ready.
    gtao: Option<crate::gtao::Targets>,
    /// The frame groups bind GTAO's occlusion rather than the Legacy one.
    gtao_shown: bool,
    /// The depth for occlusion, FSR, TAA and traced lighting: the prepass
    /// with the blended faces opaque to the eye drawn over it
    /// (`SCREEN_BLEND_ALPHA`).
    ao_depth: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// That depth takes the blended faces opaque to the eye
    /// (`blend_in_ao_depth`). Not when TAA alone asked for it: it then holds
    /// the prepass until the impostor cards' depth, then the blended faces'
    /// motion (`fsr_blend_normal`), are drawn; TAA reads it then, and FSR's
    /// frame generation beside that motion.
    ao_depth_blend: bool,
    /// The prepass with the blended faces solid to the eye drawn over it
    /// (`SCREEN_SOLID_ALPHA`): the occlusion's depth before the texels
    /// between `SCREEN_BLEND_ALPHA` and that enter it. A blended fragment
    /// reads it to know whether it lies on a surface (common.wgsl
    /// `on_occlusion_surface`): in the occlusion's own depth such a texel
    /// would find itself, and a layer on a skin could not be told from a
    /// pane of glass.
    solid_depth: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// The contact shadows' mask (contact_shadows.rs), when they are on or
    /// `AURORA_CONTACT_SHADOWS` keeps it ready.
    contact: Option<crate::contact_shadows::Targets>,
    /// The ray-traced shadows' mask (rt_shadows.rs), when the device traces:
    /// bound in the contact mask's place.
    rt: Option<crate::rt_shadows::Targets>,
    /// The soft sun shadows' mask (soft_shadows.rs), when they are on or
    /// `AURORA_SOFT_SHADOWS` keeps it ready.
    soft: Option<crate::soft_shadows::Targets>,
    water_refl: Option<ReflTarget>,
    water_air: Option<ReflTarget>,
    mirror: Option<ReflTarget>,
    post_bind_group: wgpu::BindGroup,
}

type SidedPipelines = [wgpu::RenderPipeline; 2];

/// LLDrawPoolAlpha::renderAlpha keeps ordinary alpha faces hardware-culled.
pub(crate) fn blend_cull(double_sided: bool) -> Option<wgpu::Face> {
    if double_sided { None } else { Some(wgpu::Face::Back) }
}

/// Consecutive sidedness runs, without reordering the sorted blend list.
fn blend_runs(sided: &[bool], range: std::ops::Range<u32>) -> impl Iterator<Item = (std::ops::Range<u32>, bool)> + '_ {
    let mut start = range.start;
    std::iter::from_fn(move || {
        if start >= range.end {
            return None;
        }
        let double_sided = sided.get(start as usize).copied().unwrap_or(false);
        let from = start;
        start += 1;
        while start < range.end && sided.get(start as usize).copied().unwrap_or(false) == double_sided {
            start += 1;
        }
        Some((from..start, double_sided))
    })
}

struct Pipelines {
    hud_opaque: wgpu::RenderPipeline,
    hud_blend: wgpu::RenderPipeline,
    hud_debug_red: wgpu::RenderPipeline,
    hud_debug_blue: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    /// The volumetric clouds' weather map (env.wgsl `fs_cloud_weather`).
    clouds_weather: wgpu::RenderPipeline,
    terrain: wgpu::RenderPipeline,
    /// PBR terrain (vs_terrain_pbr / fs_terrain_pbr), masked or not.
    terrain_pbr: wgpu::RenderPipeline,
    pre_terrain: wgpu::RenderPipeline,
    pre_terrain_normal: wgpu::RenderPipeline,
    pre_terrain_msaa: Option<wgpu::RenderPipeline>,
    opaque: wgpu::RenderPipeline,
    opaque_2s: wgpu::RenderPipeline,
    mask: wgpu::RenderPipeline,
    mask_2s: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    water_unclipped: Option<wgpu::RenderPipeline>,
    water_mask: wgpu::RenderPipeline,
    water_exclusion: wgpu::RenderPipeline,
    blend: SidedPipelines,
    /// Blended faces lit before their invisible fragments are dropped, for
    /// frames that ask for it ([`BlendDiscard::Alternate`] only).
    blend_late: Option<SidedPipelines>,
    /// Blended faces of rigged meshes, drawn before the others and writing
    /// depth from 1/255 (`DrawLists::blend_depth`; into the scene depth with
    /// `RiggedBlendDepth::Write`, into `Targets::blend_layers` with
    /// `Layered`).
    blend_depth: SidedPipelines,
    /// The rigged blended faces' depth where at least half covered
    /// (`HalfCovered`, then their colour without depth; `Layered`, after
    /// their colour).
    blend_depth_mask: SidedPipelines,
    blend_depth_color: SidedPipelines,
    /// Their depth where nearly opaque, before their colour (`Runs`).
    blend_depth_opaque: SidedPipelines,
    /// `Split`: their texels at least half covered, writing depth as they
    /// are drawn, then the fainter ones, depth tested only.
    blend_depth_solid: SidedPipelines,
    blend_depth_fringe: SidedPipelines,
    /// `Layers`: after each object's fringes, their depth from 1/255.
    blend_depth_fringe_depth: SidedPipelines,
    /// `Exact`: every blended face once, lit and filed in the front of its
    /// pixels (`fs_blend_once`), into the targets of the haze.
    blend_once: SidedPipelines,
    /// The main view's `sky`, `terrain`, `terrain_pbr`, `opaque`,
    /// `opaque_2s`, `mask`, `mask_2s` and `blend_once` compiled again for the
    /// frame's switches (pipeline_fold.rs).
    fold: pipeline_fold::Folder,
    /// `Exact`, between runs of blended faces: the cut of each pixel into
    /// the depth of the pass (`fs_blend_cut`).
    blend_cut: wgpu::RenderPipeline,
    /// `Exact`, over the screen: the light of the blended fragments over
    /// what is drawn (`fs_blend_over`), then their glow (`fs_blend_glow`).
    blend_over: wgpu::RenderPipeline,
    blend_glow: wgpu::RenderPipeline,
    /// The two in one draw (`fs_blend_both`), where the device blends from
    /// two sources.
    blend_both: Option<wgpu::RenderPipeline>,
    /// The blended faces under the water (`DrawLists::blend_under_water`):
    /// their colour, which writes no depth, then their depth into the
    /// single-sampled scene depth and, with MSAA, the multisampled one.
    blend_under: SidedPipelines,
    blend_under_depth_ss: SidedPipelines,
    blend_under_depth_msaa: Option<SidedPipelines>,
    particles: wgpu::RenderPipeline,
    water_particles: wgpu::RenderPipeline,
    water_particles_under: wgpu::RenderPipeline,
    /// Rain prototype (`vs_rain` in env.wgsl, `AURORA_RAIN`).
    rain: wgpu::RenderPipeline,
    /// Aurora Weather's debris (debris.rs, `vs_debris`): cards and points
    /// tested against the depth, their edges a hashed alpha test.
    debris: wgpu::RenderPipeline,
    /// Rain prototype's splashes (`vs_rain_splash`).
    rain_splash: wgpu::RenderPipeline,
    /// Deep snow's surface (`vs_snow_mesh`): writes the depth.
    snow_mesh: wgpu::RenderPipeline,
    /// Rain prototype's distant rain (`fs_rain_far`).
    rain_far: wgpu::RenderPipeline,
    /// Rain prototype's wetness memory update (`fs_rain_wet_update`).
    rain_wet_update: wgpu::RenderPipeline,
    /// Snow footprints' update (`fs_snow_trail_update`).
    snow_trail_update: wgpu::RenderPipeline,
    /// What deep snow lies on (`fs_snow_base`).
    snow_base: wgpu::RenderPipeline,
    /// What each of deep snow's grid points lies on (`fs_snow_points`).
    snow_points: wgpu::RenderPipeline,
    /// Deep snow's grid triangles judged (`fs_snow_cells`).
    snow_cells: wgpu::RenderPipeline,
    /// Deep snow's grid points' pillows and banks (`fs_snow_point_shape`).
    snow_point_shape: wgpu::RenderPipeline,
    /// Rain prototype's wet ground and puddles (`fs_rain_wet`).
    rain_wet: wgpu::RenderPipeline,
    /// The same with the screen-space reflections' G-buffer (`fs_rain_wet_g`).
    rain_wet_g: Option<wgpu::RenderPipeline>,
    glow: wgpu::RenderPipeline,
    /// `glow` clipped to the camera's side of the water (blended faces).
    glow_water: wgpu::RenderPipeline,
    glow_max: wgpu::RenderPipeline,
    glow_suppress: wgpu::RenderPipeline,
    /// Debug "Show transparency": red and blue translucent faces.
    debug_red: wgpu::RenderPipeline,
    land_overlay: wgpu::RenderPipeline,
    debug_blue: wgpu::RenderPipeline,
    debug_green: wgpu::RenderPipeline,
    debug_yellow: wgpu::RenderPipeline,
    /// Debug wireframe (None without POLYGON_MODE_LINE).
    debug_wire: Option<wgpu::RenderPipeline>,
    /// Selection wireframes (SilhouetteParentColor / SilhouetteChildColor).
    select_wire: SelectionWirePipelines,
    hud_select_wire: SelectionWirePipelines,
    creation_preview: wgpu::RenderPipeline,
    physics_fill: wgpu::RenderPipeline,
    physics_wire: Option<wgpu::RenderPipeline>,
    selection_mask: wgpu::RenderPipeline,
    prim_outline_root: wgpu::RenderPipeline,
    prim_outline_child: wgpu::RenderPipeline,
    /// One independent selection layer per component, each with a root and child label.
    transparent_prim_outlines: [[wgpu::RenderPipeline; 2]; 4],
    /// The face-select pattern over the selected HUD faces (selection.rs).
    selection_pattern: wgpu::RenderPipeline,
    /// The face-select pattern over the selected world faces, blended into
    /// the HDR scene with the debug overlays (selection.rs).
    selection_pattern_hdr: wgpu::RenderPipeline,
    /// The poser's hovered part on the subject's skinned faces.
    part_mask: wgpu::RenderPipeline,
    /// The visible part of the subject's faces (part_pick.rs).
    part_pick: wgpu::RenderPipeline,
    /// LiveMesh's Fit lab (fit_clip.rs): the garment's outer surface as a
    /// depth, the body's visible faces as a mask.
    fit_garment: wgpu::RenderPipeline,
    fit_body: wgpu::RenderPipeline,
    ssr: Option<wgpu::RenderPipeline>,
    /// SSR's composite of the traced reflections (rt_shadows.rs), when they
    /// are on.
    ssr_rt: Option<wgpu::RenderPipeline>,
    pre_opaque: wgpu::RenderPipeline,
    pre_opaque_2s: wgpu::RenderPipeline,
    pre_portal: wgpu::RenderPipeline,
    pre_portal_2s: wgpu::RenderPipeline,
    pre_mask: wgpu::RenderPipeline,
    pre_mask_2s: wgpu::RenderPipeline,
    /// The same four writing GTAO's mesh normals as well
    /// (`gtao::NORMAL_FORMAT`), in the order of the main bins.
    pre_normal: [wgpu::RenderPipeline; MAIN_BINS],
    /// Opaque normal passes with the finite portal cut; ordinary normals
    /// retain their lean vertex path while no avatar intersects a portal.
    pre_normal_portal: [wgpu::RenderPipeline; 2],
    /// Blended faces into the depth the contact shadows read
    /// (contact_shadows.rs) and the occlusion's, once the solid ones are in
    /// it: those opaque to the eye (`SCREEN_BLEND_ALPHA`), and the fainter
    /// ones rising out of a solid surface (object.wgsl `risen_depth`).
    /// The depth alone.
    pre_contact: SidedPipelines,
    /// Those opaque to the eye with GTAO's mesh normals, into the
    /// occlusion's depth.
    pre_contact_normal: SidedPipelines,
    pre_sky_layer: SidedPipelines,
    /// The blended texels solid to the eye (`SCREEN_SOLID_ALPHA`), drawn
    /// first: the solid depth is copied from the result, and `pre_contact`
    /// reads it.
    pre_solid: SidedPipelines,
    pre_solid_normal: SidedPipelines,
    /// FSR and TAA: the blended faces covered from `FSR_BLEND_ALPHA`, with
    /// their motion, into the occlusion's depth once the occlusion and the
    /// contact shadows have read it.
    fsr_blend_normal: SidedPipelines,
    /// Ray Reconstruction only (made with its guides' pipelines): the
    /// blended faces opaque to the eye (`SCREEN_BLEND_ALPHA`), with their
    /// motion and normal marked (object.wgsl `fs_depth_rr_face`), into its copies of the
    /// depth and the motion (`RrInputs`).
    rr_blend: Option<SidedPipelines>,
    /// Depth prepass into the scene pass's own multisampled depth (MSAA
    /// only): ordinary / portal-clipped, each one-sided and two-sided.
    pre_msaa: Option<[[wgpu::RenderPipeline; 2]; 2]>,
    refl_sky: wgpu::RenderPipeline,
    refl_terrain: wgpu::RenderPipeline,
    refl_terrain_pbr: wgpu::RenderPipeline,
    refl_obj: wgpu::RenderPipeline,
    /// The mirror's blended faces (`fs_reflect_blend`): the rigged ones
    /// writing depth, then the others reading it.
    refl_blend_rigged: wgpu::RenderPipeline,
    refl_blend: wgpu::RenderPipeline,
    /// Shadow casters with the alpha test of `fs_shadow`.
    shadow: wgpu::RenderPipeline,
    /// Opaque shadow casters: the same vertices, no fragment shader.
    shadow_depth: wgpu::RenderPipeline,
    /// Terrain casters with the terrain's alpha test (`fs_shadow_terrain`):
    /// the other casters keep `fs_shadow` without the terrain's inputs.
    shadow_terrain: wgpu::RenderPipeline,
    /// The rain's shelter map: `shadow` and `shadow_terrain` without the
    /// depth bias. It is a height map, not a shadow: the slope's bias set
    /// each slope's surface lower than it is, by twice its rise over a
    /// texel (12 cm on a gentle 20 % slope at 31 cm texels), and the snow,
    /// lying on what the map says, left every slope bare.
    shelter: wgpu::RenderPipeline,
    shelter_terrain: wgpu::RenderPipeline,
    /// Aurora Weather's canopy map (debris.rs, object.wgsl `fs_canopy`) and
    /// the floor under it (`fs_canopy_floor`).
    canopy: wgpu::RenderPipeline,
    canopy_floor: wgpu::RenderPipeline,
    /// Aurora Weather's fog: the walls drawn into its flow grid (fog.rs
    /// `Flow`, object.wgsl `fs_fog_voxel`).
    fog_voxel: wgpu::RenderPipeline,
    post: wgpu::RenderPipeline,
    /// Faces drawn under a pixel (drawn_pick.rs): culled like the scene's
    /// one-sided and two-sided faces.
    pick: wgpu::RenderPipeline,
    pick_terrain: wgpu::RenderPipeline,
    pick_terrain_mask: wgpu::RenderPipeline,
    pick_2s: wgpu::RenderPipeline,
    pick_visible: wgpu::RenderPipeline,
    pick_left: wgpu::RenderPipeline,
    pick_left_2s: wgpu::RenderPipeline,
    pick_mask: wgpu::RenderPipeline,
    pick_mask_2s: wgpu::RenderPipeline,
    pick_left_visible: wgpu::RenderPipeline,
    pick_overlay: wgpu::RenderPipeline,
}

struct Ssao {
    layout: wgpu::BindGroupLayout,
    ssao: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
}

struct GpuTimer {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: Vec<(wgpu::Buffer, Arc<AtomicBool>, bool)>,
    next: usize,
    period_ns: f32,
    last_ms: Option<f32>,
    /// The world pixels of the frame `last_ms` measures (a photo frame's are
    /// the photo's): the cost of a pixel, which plans the photo's tiles.
    last_pixels: u64,
    /// The world pixels of each readback slot's frame.
    slot_pixels: [std::cell::Cell<u64>; 3],
    /// What a photo of `last_pixels` is planned by: `last_ms` and the
    /// rounds its traced passes run that the view's frame does not
    /// (rt_shadows.rs `STILL_ROUNDS`).
    last_photo_ms: Option<f32>,
    /// Those rounds, for each readback slot's frame (0: a frame that
    /// traces nothing over frames, or a photo's own).
    slot_rounds: [std::cell::Cell<u32>; 3],
    /// Whether each readback slot's frame traced (`rt_now`): its readback
    /// comes back frames later, after ray tracing may have been turned on
    /// or off.
    slot_traced: [std::cell::Cell<bool>; 3],
    /// Marks between and inside passes are written
    /// (TIMESTAMP_QUERY_INSIDE_ENCODERS + TIMESTAMP_QUERY_INSIDE_PASSES).
    marks: bool,
    /// Last breakdown by kind of element (ms), in [`GpuElement::ALL`] order.
    last_elements: Option<[f32; GpuElement::ALL.len()]>,
    /// Last breakdown of `GpuElement::ShadowsDepth` (ms), in
    /// [`GPU_SHADOW_PARTS`] order.
    last_shadow_parts: Option<[f32; 5]>,
    /// Last times of the depth prepasses (ms), in [`GPU_DEPTH`] order.
    last_depth: Option<[f32; 2]>,
    /// Last time of the ambient occlusion (ms).
    last_ssao: Option<f32>,
    /// Last time of the contact shadows (ms).
    last_contact: Option<f32>,
    /// Last time of the ray-traced passes (ms): their depth layer, the
    /// levels' builds, the traced shadows and lights and the indirect light;
    /// None for a frame that traced nothing. The traced reflections come
    /// later, in `MARK_COPY_END`'s range.
    last_traced: Option<f32>,
    /// Last time of the volumetric clouds' compute (ms).
    last_clouds: Option<f32>,
    /// Last time of the far terrain's draws (ms).
    last_far: Option<f32>,
    /// Last time of the soft sun shadows (ms).
    last_soft: Option<f32>,
    /// Last time of the bloom levels (ms).
    last_bloom: Option<f32>,
    /// Last times of the rest of the effects (ms), in [`GPU_EFFECT_PARTS`]
    /// order.
    last_effects: Option<[f32; 4]>,
    /// Last times of the weather (ms), in [`GPU_WEATHER_PARTS`] order.
    last_weather: Option<[f32; 6]>,
    /// AURORA_MSAA_PREPASS=alt: the variant each readback slot's frame was
    /// drawn with, and the frames measured since the variant last changed.
    slot_prepass: [std::cell::Cell<bool>; 3],
    /// The stochastic transparency's pass times summed over `st_n` frames,
    /// logged every 120 (with `AURORA_PROFILE=1`).
    st_sum: [f32; 4],
    st_n: u32,
    /// The last frame's stochastic pass times (`AURORA_PROFILE_FRAMES`).
    last_st: Option<[f32; 4]>,
    /// Whether each readback slot's frame drew the stochastic transparency:
    /// its marks are written every frame (empty spans when it did not run),
    /// so their timestamps alone cannot tell.
    slot_st: [std::cell::Cell<bool>; 3],
    compare: PrepassCompare,
    /// DLSS frame generation's GPU work, after the frame's last timestamp
    /// (its copies, the generation, the interface mix and the copies for
    /// sl-ngx's presenter; on Windows what the viewer submits before
    /// Streamline's present): two timestamps of their own, resolved after
    /// the frame's into its readback slot, behind the frame's
    /// (with the marks only: written between passes)
    fg_query: wgpu::QuerySet,
    fg_resolve: wgpu::Buffer,
    /// Whether each readback slot's frame wrote them
    slot_fg: [std::cell::Cell<bool>; 3],
    /// Last time of frame generation's work (ms; None in a frame without it)
    last_fg: Option<f32>,
}

/// AURORA_MSAA_PREPASS=alt: GPU times of the frames drawn with one variant,
/// from one switch to the next.
#[derive(Default)]
struct PrepassCompare {
    prepass: bool,
    /// Frames still to leave out after a switch.
    skip: u32,
    /// Per frame: the whole frame, each [`GpuElement`], each [`GPU_DEPTH`].
    frames: Vec<[f32; COMPARE_KEYS.len()]>,
}

const COMPARE_KEYS: [&str; 3 + GpuElement::ALL.len()] = [
    "gpu",
    "shadows_depth",
    "effects",
    "terrain_sky",
    "objects",
    "water",
    "transparent",
    "weather",
    "post",
    "depth",
    "depth_msaa",
];

impl PrepassCompare {
    /// A measured frame drawn with (or without) the prepass. Logs the
    /// median of each time over the frames of a variant when it ends:
    /// another process's turn on the GPU lands in one step of one frame,
    /// which a median leaves out and a mean does not.
    fn add(&mut self, prepass: bool, times: [f32; COMPARE_KEYS.len()]) {
        if prepass != self.prepass {
            let n = self.frames.len();
            if n >= 20 {
                let mut line = format!("prepass={} frames={n}", if self.prepass { "on" } else { "off" });
                for (k, key) in COMPARE_KEYS.iter().enumerate() {
                    let mut v: Vec<f32> = self.frames.iter().map(|f| f[k]).collect();
                    v.sort_by(f32::total_cmp);
                    line.push_str(&format!(" {key}={:.3}", v[n / 2]));
                }
                log::info!("msaa prepass alt: {line}");
            }
            self.frames.clear();
            self.prepass = prepass;
            // the first frames after a switch are not at their steady cost
            self.skip = 8;
        }
        if self.skip > 0 {
            self.skip -= 1;
        } else {
            self.frames.push(times);
        }
    }
}

/// Timestamps of a frame: 0 first pass, 1 end of post / HUDs, then the marks.
const GPU_TIMESTAMPS: u32 = 2 + GPU_MARKS;
const GPU_MARKS: u32 = 45;
/// Mark indices, in frame order. Those inside the scene passes split them
/// by draw group; a timestamp there waits for the draws before it, so the
/// split is close but not exact (the GPU overlaps neighbouring draws).
/// Measured on the blended faces: when they are heavy, part of their shading
/// is still running at the marks that follow them and is counted there (the
/// particles, then the post element); transparent + post is what stays put.
const MARK_SHADOWS_END: u32 = 2;
/// Depth prepass, occlusion culling, second prepass.
const MARK_DEPTH_END: u32 = 3;
const MARK_SSAO_END: u32 = 4;
/// Planar reflections, then the reflection probe face and its filtering.
const MARK_REFL_END: u32 = 5;
/// After the impostor pictures.
const MARK_SCENE_BEGIN: u32 = 6;
/// Inside scene pass A.
const MARK_SKY_END: u32 = 7;
const MARK_TERRAIN_END: u32 = 8;
const MARK_OBJECTS_END: u32 = 9;
/// After scene pass A (impostor cards, then the far terrain from
/// `MARK_FAR_BEGIN`).
const MARK_SCENE_A_END: u32 = 10;
/// After the scene copy (refraction / SSR source).
const MARK_COPY_END: u32 = 11;
/// Inside scene pass B.
const MARK_SSR_END: u32 = 12;
const MARK_WATER_END: u32 = 13;
const MARK_GLOW_END: u32 = 14;
/// Blended faces and the debug / selection overlays.
const MARK_BLEND_END: u32 = 15;
/// After scene pass B (particles).
const MARK_SCENE_END: u32 = 16;
/// Before the shadow pass (after the culling), then inside it after the
/// first and the second cascade.
const MARK_SHADOW_BEGIN: u32 = 17;
const MARK_SHADOW_C0_END: u32 = 18;
const MARK_SHADOW_C1_END: u32 = 19;
/// What `GpuElement::ShadowsDepth` is made of (`ShadowStats::gpu_ms`): the
/// GPU culling, the three cascades, then the depth prepass with the
/// occlusion.
const GPU_SHADOW_PARTS: [&[(u32, u32)]; 5] = [
    &[(0, MARK_SHADOW_BEGIN)],
    &[(MARK_SHADOW_BEGIN, MARK_SHADOW_C0_END)],
    &[(MARK_SHADOW_C0_END, MARK_SHADOW_C1_END)],
    // the third cascade and the projectors' maps, without the shelter map
    &[(MARK_SHADOW_C1_END, MARK_SHELTER_BEGIN), (MARK_SHELTER_END, MARK_SHADOWS_END)],
    &[(MARK_SHADOWS_END, MARK_DEPTH_END)],
];
/// After the prepass of the multisampled depth, which opens the scene
/// encoder (written right after `MARK_SCENE_BEGIN` without MSAA).
const MARK_DEPTH_MSAA_END: u32 = 20;
/// Around the sun shafts (sun_shafts.rs) and the bloom levels (bloom.rs),
/// after the glow; part of the post.
const MARK_BLOOM_BEGIN: u32 = 21;
const MARK_BLOOM_END: u32 = 22;
/// The depth prepasses on their own, both counted in the first element:
/// single-sample prepass with the occlusion culling, multisampled prepass.
const GPU_DEPTH: [(u32, u32); 2] = [(MARK_SHADOWS_END, MARK_DEPTH_END), (MARK_WATER_INTERFACE_END, MARK_DEPTH_MSAA_END)];
/// After the contact shadows and the ray-traced passes, which follow the
/// occlusion in that order (`MARK_TRACE_BEGIN` between the two; written
/// there when they are off): inside the effects' range from
/// `MARK_SSAO_END` to `MARK_REFL_END`.
const MARK_CONTACT_END: u32 = 23;
const MARK_WATER_INTERFACE_END: u32 = 24;
const MARK_WATER_AIR_BEGIN: u32 = 25;
const MARK_WATER_AIR_END: u32 = 26;
/// Rain prototype, inside scene pass B: before the wet ground (which ends
/// at `MARK_SSR_END`), and around the drops.
const MARK_WET_BEGIN: u32 = 27;
const MARK_RAIN_BEGIN: u32 = 28;
const MARK_RAIN_END: u32 = 29;
/// Aurora Weather: around the shelter map (the last projector map, inside
/// the shadow pass after the cascades; both written together when it is not
/// drawn), and around the wetness and footprints memories (after scene pass
/// A, before the scene copy).
const MARK_SHELTER_BEGIN: u32 = 30;
const MARK_SHELTER_END: u32 = 31;
const MARK_WEATHER_MEMORY_BEGIN: u32 = 32;
const MARK_WEATHER_MEMORY_END: u32 = 33;
/// Depth-based stochastic transparency (oit_stochastic.rs), written every
/// frame (empty spans, after the rain, when it is off): before its passes,
/// after the total alpha, after the stochastic depth, after the accumulation,
/// after the resolve and the composite.
const MARK_ST_BEGIN: u32 = 34;
const MARK_ST_ALPHA_END: u32 = 35;
const MARK_ST_DEPTH_END: u32 = 36;
const MARK_ST_ACCUM_END: u32 = 37;
const MARK_ST_COMPOSITE_END: u32 = 38;
/// After the volumetric clouds' compute (clouds.rs), which follow
/// `MARK_AURORA_END`; inside the terrain and sky element's range.
const MARK_CLOUDS_END: u32 = 39;
/// After the soft sun shadows, which follow the contact shadows (written
/// there when they are off); in the effects' range from `MARK_SSAO_END` to
/// `MARK_WATER_AIR_BEGIN`.
const MARK_SOFT_END: u32 = 40;
/// Aurora Weather's fog volume (fog.rs): around its compute, after the
/// clouds' and before scene pass A (both written together when it is not
/// drawn).
const MARK_FOG_BEGIN: u32 = 41;
const MARK_FOG_END: u32 = 42;
/// After the northern lights' sky map (aurora_map.rs), between
/// `MARK_DEPTH_MSAA_END` and the clouds; inside the terrain and sky
/// element's range (written right after the first when it is not drawn).
const MARK_AURORA_END: u32 = 43;
/// After the contact shadows, before the ray-traced passes (written
/// right after `MARK_SSAO_END` when the contact shadows are off): splits
/// the range up to `MARK_CONTACT_END`, which the crash report and `perf
/// summary` gave to the contact shadows alone.
const MARK_TRACE_BEGIN: u32 = 44;
/// Aurora Weather's debris (debris.rs): its canopy map and its simulation,
/// after the clouds and before the fog (`MARK_FOG_BEGIN` ends it); written
/// every frame.
const MARK_DEBRIS_BEGIN: u32 = 45;
/// Before the far terrain, the last of scene pass A (far_terrain.rs).
const MARK_FAR_BEGIN: u32 = 46;
/// The effects beyond the occlusion, the contact shadows and the soft
/// shadows (`RenderStats::gpu_effects`): the planar reflections (water, mirror), with
/// the refracted water light before them; the reflection probe face with its
/// filtering; the scene copy, with the cut-out pass and the submerged water
/// particles before it; the SSR.
const GPU_EFFECT_PARTS: [&[(u32, u32)]; 4] = [
    &[(MARK_SOFT_END, MARK_WATER_AIR_BEGIN)],
    &[(MARK_WATER_AIR_END, MARK_REFL_END)],
    &[
        (MARK_SCENE_A_END, MARK_WEATHER_MEMORY_BEGIN),
        (MARK_WEATHER_MEMORY_END, MARK_COPY_END),
    ],
    &[(MARK_COPY_END, MARK_WET_BEGIN)],
];
/// What `GpuElement::Weather` is made of (`RenderStats::gpu_weather`): the
/// shelter map, the wetness and footprints memories, the wet ground (with
/// the snow lying), the drops and flakes with the distant layers and the
/// debris drawn, the fog's volume, the debris' canopy map and simulation.
const GPU_WEATHER_PARTS: [(u32, u32); 6] = [
    (MARK_SHELTER_BEGIN, MARK_SHELTER_END),
    (MARK_WEATHER_MEMORY_BEGIN, MARK_WEATHER_MEMORY_END),
    (MARK_WET_BEGIN, MARK_SSR_END),
    (MARK_RAIN_BEGIN, MARK_RAIN_END),
    (MARK_FOG_BEGIN, MARK_FOG_END),
    (MARK_DEBRIS_BEGIN, MARK_FOG_BEGIN),
];
/// GPU time ranges `(from, to)` of each kind of element, in
/// [`GpuElement::ALL`] order; together they cover the whole frame.
const GPU_ELEMENTS: [&[(u32, u32)]; GpuElement::ALL.len()] = [
    // shadows and depth (the shelter map is the weather's)
    &[
        (0, MARK_SHELTER_BEGIN),
        (MARK_SHELTER_END, MARK_SHADOWS_END),
        GPU_DEPTH[0],
        GPU_DEPTH[1],
    ],
    // effects: SSAO, planar reflections, probes, scene copy, SSR
    &[
        (MARK_DEPTH_END, MARK_SSAO_END),
        (MARK_SSAO_END, MARK_WATER_AIR_BEGIN),
        (MARK_WATER_AIR_END, MARK_REFL_END),
        (MARK_SCENE_A_END, MARK_WEATHER_MEMORY_BEGIN),
        (MARK_WEATHER_MEMORY_END, MARK_COPY_END),
        (MARK_COPY_END, MARK_WET_BEGIN),
    ],
    // terrain and sky (the fog's volume and the debris are the weather's)
    &[
        (MARK_DEPTH_MSAA_END, MARK_DEBRIS_BEGIN),
        (MARK_FOG_END, MARK_SKY_END),
        (MARK_SKY_END, MARK_TERRAIN_END),
    ],
    // objects and avatars (opaque, masked), impostor pictures and cards
    &[
        (MARK_TERRAIN_END, MARK_OBJECTS_END),
        (MARK_REFL_END, MARK_SCENE_BEGIN),
        (MARK_OBJECTS_END, MARK_SCENE_A_END),
    ],
    // water
    &[
        (MARK_WATER_AIR_BEGIN, MARK_WATER_AIR_END),
        (MARK_SCENE_BEGIN, MARK_WATER_INTERFACE_END),
        (MARK_SSR_END, MARK_WATER_END),
    ],
    // blended faces and particles
    &[
        (MARK_GLOW_END, MARK_BLEND_END),
        (MARK_BLEND_END, MARK_RAIN_BEGIN),
        (MARK_RAIN_END, MARK_SCENE_END),
    ],
    // weather
    &GPU_WEATHER_PARTS,
    // post: glow, TAA, tonemap, SMAA and screen-space HUDs
    &[(MARK_WATER_END, MARK_GLOW_END), (MARK_SCENE_END, 1)],
];

impl GpuTimer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> GpuTimer {
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame timer"),
            ty: wgpu::QueryType::Timestamp,
            count: GPU_TIMESTAMPS,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("timestamp resolve"),
            size: GPU_TIMESTAMPS as u64 * 8,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let fg_query = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame generation timer"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let fg_resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame generation timestamp resolve"),
            size: 16,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = (0..3)
            .map(|_| {
                (
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("timestamp readback"),
                        size: crate::readback::readback_size(GPU_TIMESTAMPS as u64 * 8 + 16),
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    Arc::new(AtomicBool::new(false)),
                    false,
                )
            })
            .collect();
        GpuTimer {
            query_set,
            resolve,
            readback,
            next: 0,
            period_ns: queue.get_timestamp_period(),
            last_ms: None,
            last_pixels: 0,
            slot_pixels: Default::default(),
            last_photo_ms: None,
            slot_rounds: Default::default(),
            slot_traced: Default::default(),
            marks: device
                .features()
                .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES),
            last_elements: None,
            last_shadow_parts: None,
            last_depth: None,
            last_ssao: None,
            last_contact: None,
            last_traced: None,
            last_clouds: None,
            last_far: None,
            last_soft: None,
            last_bloom: None,
            st_sum: [0.0; 4],
            st_n: 0,
            last_st: None,
            slot_st: Default::default(),
            last_effects: None,
            last_weather: None,
            slot_prepass: Default::default(),
            compare: PrepassCompare::default(),
            fg_query,
            fg_resolve,
            slot_fg: Default::default(),
            last_fg: None,
        }
    }

    /// Collect finished readbacks.
    fn harvest(&mut self) {
        for (slot, (buf, ready, pending)) in self.readback.iter_mut().enumerate() {
            if *pending && ready.load(Ordering::Acquire) {
                if let Ok(view) = buf.get_mapped_range(..) {
                    let ts = crate::readback::u64_array::<{ GPU_TIMESTAMPS as usize }>(&view[..GPU_TIMESTAMPS as usize * 8]);
                    let ms = |a: u32, b: u32| crate::readback::elapsed_gpu_ms(&ts, a, b, self.period_ns);
                    let at = GPU_TIMESTAMPS as usize * 8;
                    self.last_fg = self.slot_fg[slot].get().then(|| {
                        let fg = crate::readback::u64_array::<2>(&view[at..at + 16]);
                        crate::readback::elapsed_gpu_ms(&fg, 0, 1, self.period_ns)
                    });
                    if ts[1] > ts[0] {
                        let all = ms(0, 1);
                        self.last_ms = Some(all);
                        self.last_pixels = self.slot_pixels[slot].get();
                        // the traced passes are in the contact shadows'
                        // range, with the levels' builds, which a photo
                        // does once: counted with them, the estimate errs
                        // slow; the whole frame without the marks
                        let round = if self.marks { ms(MARK_SSAO_END, MARK_CONTACT_END) } else { all };
                        self.last_photo_ms = Some(crate::rt_shadows::still_gpu_ms(all, round, self.slot_rounds[slot].get()));
                        if self.marks {
                            let mut e = [0.0; GpuElement::ALL.len()];
                            for (t, ranges) in e.iter_mut().zip(GPU_ELEMENTS) {
                                *t = ranges.iter().map(|&(a, b)| ms(a, b)).sum();
                            }
                            self.last_elements = Some(e);
                            let sum = |ranges: &[(u32, u32)]| ranges.iter().map(|&(a, b)| ms(a, b)).sum::<f32>();
                            self.last_shadow_parts = Some(GPU_SHADOW_PARTS.map(sum));
                            let d = GPU_DEPTH.map(|(a, b)| ms(a, b));
                            self.last_depth = Some(d);
                            self.last_ssao = Some(ms(MARK_DEPTH_END, MARK_SSAO_END));
                            self.last_contact = Some(ms(MARK_SSAO_END, MARK_TRACE_BEGIN));
                            self.last_traced = self.slot_traced[slot].get().then(|| ms(MARK_TRACE_BEGIN, MARK_CONTACT_END));
                            self.last_clouds = Some(ms(MARK_AURORA_END, MARK_CLOUDS_END));
                            self.last_far = Some(ms(MARK_FAR_BEGIN, MARK_SCENE_A_END));
                            self.last_soft = Some(ms(MARK_CONTACT_END, MARK_SOFT_END));
                            self.last_bloom = Some(ms(MARK_BLOOM_BEGIN, MARK_BLOOM_END));
                            self.last_st = None;
                            if self.slot_st[slot].get() {
                                let parts = [
                                    ms(MARK_ST_BEGIN, MARK_ST_ALPHA_END),
                                    ms(MARK_ST_ALPHA_END, MARK_ST_DEPTH_END),
                                    ms(MARK_ST_DEPTH_END, MARK_ST_ACCUM_END),
                                    ms(MARK_ST_ACCUM_END, MARK_ST_COMPOSITE_END),
                                ];
                                self.last_st = Some(parts);
                                for (sum, p) in self.st_sum.iter_mut().zip(parts) {
                                    *sum += p;
                                }
                                self.st_n += 1;
                                if self.st_n >= 120 {
                                    let n = self.st_n as f32;
                                    let p = self.st_sum.map(|v| v / n);
                                    log::info!(
                                        "oit stochastic gpu ms: alpha={:.3} depth={:.3} accum={:.3} resolve_composite={:.3} total={:.3}",
                                        p[0],
                                        p[1],
                                        p[2],
                                        p[3],
                                        p.iter().sum::<f32>()
                                    );
                                    self.st_sum = [0.0; 4];
                                    self.st_n = 0;
                                }
                            }
                            self.last_effects = Some(GPU_EFFECT_PARTS.map(sum));
                            self.last_weather = Some(GPU_WEATHER_PARTS.map(|(a, b)| ms(a, b)));
                            if msaa_prepass() == MsaaPrepass::Alternate {
                                let mut times = [0.0; COMPARE_KEYS.len()];
                                times[0] = ms(0, 1);
                                times[1..1 + e.len()].copy_from_slice(&e);
                                times[1 + e.len()..].copy_from_slice(&d);
                                self.compare.add(self.slot_prepass[slot].get(), times);
                            }
                        }
                    }
                }
                buf.unmap();
                *pending = false;
                ready.store(false, Ordering::Release);
            }
        }
    }

    /// Index of a free readback buffer for this frame, if any.
    fn slot(&mut self) -> Option<usize> {
        for i in 0..self.readback.len() {
            let idx = (self.next + i) % self.readback.len();
            if !self.readback[idx].2 {
                self.next = (idx + 1) % self.readback.len();
                return Some(idx);
            }
        }
        None
    }
}

/// AURORA_PROFILE_FRAMES: one `render profile` / `gpu profile` log line per
/// frame (~2 lines and 2 file writes per frame). AURORA_PROFILE alone keeps
/// to the viewer's once-a-second summary, which reads the same values from
/// `RenderStats`. Read once: the per-frame variable lookup is not free.
fn profile_frames() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURORA_PROFILE_FRAMES").is_some())
}

/// How the masked faces of scene pass A meet the single-sample prepass's
/// depth, without MSAA (`AURORA_MASK_DEPTH`, the A/B of the mask pipelines).
#[derive(Clone, Copy, PartialEq, Debug)]
enum MaskDepth {
    /// `write`: tested with `GreaterEqual` and written again, as before.
    Write,
    /// `test`: tested with `GreaterEqual`, not written.
    Test,
    /// The default: only the surface the prepass kept passes (`Equal`).
    Equal,
}

impl MaskDepth {
    fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("write") => Self::Write,
            Some("test") => Self::Test,
            _ => Self::Equal,
        }
    }

    /// The depth write and test of the `mask` and `mask 2s` pipelines with
    /// `samples` per pixel: with MSAA their faces are not in the depth the
    /// pass starts from (alpha to coverage), so they write it as before.
    fn state(self, samples: u32) -> (bool, wgpu::CompareFunction) {
        match self {
            _ if samples > 1 => (true, wgpu::CompareFunction::GreaterEqual),
            Self::Write => (true, wgpu::CompareFunction::GreaterEqual),
            Self::Test => (false, wgpu::CompareFunction::GreaterEqual),
            Self::Equal => (false, wgpu::CompareFunction::Equal),
        }
    }
}

fn mask_depth() -> MaskDepth {
    static MODE: std::sync::OnceLock<MaskDepth> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| MaskDepth::parse(std::env::var("AURORA_MASK_DEPTH").ok().as_deref()))
}

#[cfg(test)]
mod mask_depth_tests {
    use super::MaskDepth;
    use wgpu::CompareFunction::{Equal, GreaterEqual};

    #[test]
    fn masked_faces_pass_only_the_prepass_surface_without_msaa() {
        assert_eq!(MaskDepth::parse(None), MaskDepth::Equal);
        assert_eq!(MaskDepth::parse(Some("anything")), MaskDepth::Equal);
        assert_eq!(MaskDepth::parse(Some(" write ")), MaskDepth::Write);
        assert_eq!(MaskDepth::parse(Some("test")), MaskDepth::Test);
        assert_eq!(MaskDepth::Equal.state(1), (false, Equal));
        assert_eq!(MaskDepth::Test.state(1), (false, GreaterEqual));
        assert_eq!(MaskDepth::Write.state(1), (true, GreaterEqual));
    }

    #[test]
    fn masked_faces_write_their_depth_with_msaa_in_every_mode() {
        for mode in [MaskDepth::Equal, MaskDepth::Test, MaskDepth::Write] {
            for samples in [2, 4, 8] {
                assert_eq!(mode.state(samples), (true, GreaterEqual), "{mode:?} x{samples}");
            }
        }
    }
}

/// AURORA_REFLECT_LATE_MASK=1: the planar reflections light their faces
/// before the clip plane and the alpha mask, as before (fs_reflect's A/B).
fn reflect_late_mask() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_REFLECT_LATE_MASK").is_ok_and(|v| v.trim() == "1"))
}

/// AURORA_MSAA_PREPASS: what the scene pass starts from with MSAA.
#[derive(Clone, Copy, PartialEq)]
enum MsaaPrepass {
    /// The prepass of the multisampled depth (default).
    On,
    /// `0`: an empty depth, as before that prepass.
    Off,
    /// `alt`: one second without, two with, and the GPU times of each
    /// variant in the log (`msaa prepass alt`), to compare the two on a
    /// GPU other processes use too. Three seconds, so that work done
    /// every other second does not always fall on the same variant.
    Alternate,
}

fn msaa_prepass() -> MsaaPrepass {
    static MODE: std::sync::OnceLock<MsaaPrepass> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_MSAA_PREPASS").as_deref().map(str::trim) {
        Ok("0") => MsaaPrepass::Off,
        Ok("alt") => MsaaPrepass::Alternate,
        _ => MsaaPrepass::On,
    })
}

/// AURORA_PBR_OCCLUSION: whether a PBR face's reflection and ambient take
/// the occlusion of its material (the red of the packed map, as pbrIbl).
#[derive(Clone, Copy, PartialEq, Debug)]
enum PbrOcclusion {
    On,
    /// `0`: left out, as before.
    Off,
    /// `alt`: left out one second in three, to compare the two on screen.
    Alternate,
}

impl PbrOcclusion {
    fn parse(v: Option<&str>) -> PbrOcclusion {
        match v.map(str::trim) {
            Some("0") => PbrOcclusion::Off,
            Some("alt") => PbrOcclusion::Alternate,
            _ => PbrOcclusion::On,
        }
    }

    fn from_env() -> PbrOcclusion {
        static MODE: std::sync::OnceLock<PbrOcclusion> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| PbrOcclusion::parse(std::env::var("AURORA_PBR_OCCLUSION").ok().as_deref()))
    }

    /// Whether the frame drawn `secs` whole seconds after the start applies it.
    fn applied(self, secs: u64) -> bool {
        match self {
            PbrOcclusion::On => true,
            PbrOcclusion::Off => false,
            PbrOcclusion::Alternate => !secs.is_multiple_of(3),
        }
    }
}

/// AURORA_SPECULAR_AA: the geometric specular anti-aliasing of the objects
/// (common.wgsl `specular_aa_roughness`), forced on or off for a launch.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SpecularAa {
    /// Unset: Preferences › Graphics decides.
    Setting,
    On,
    Off,
    /// `alt`: on one second, off the next, to compare on screen.
    Alternate,
}

impl SpecularAa {
    fn parse(v: Option<&str>) -> SpecularAa {
        match v.map(str::trim) {
            Some("0") => SpecularAa::Off,
            Some("1") => SpecularAa::On,
            Some("alt") => SpecularAa::Alternate,
            _ => SpecularAa::Setting,
        }
    }

    fn from_env() -> SpecularAa {
        static MODE: std::sync::OnceLock<SpecularAa> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| SpecularAa::parse(std::env::var("AURORA_SPECULAR_AA").ok().as_deref()))
    }

    /// Whether the frame drawn `secs` whole seconds after the start applies
    /// it, the setting being `on`.
    fn applied(self, on: bool, secs: u64) -> bool {
        match self {
            SpecularAa::Setting => on,
            SpecularAa::On => true,
            SpecularAa::Off => false,
            SpecularAa::Alternate => secs.is_multiple_of(2),
        }
    }
}

fn specular_aa_now(on: bool) -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    SpecularAa::from_env().applied(on, secs)
}

fn pbr_occlusion_now() -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    PbrOcclusion::from_env().applied(secs)
}

/// Whether this frame takes GTAO's indirect light, the setting being `on`
/// (AURORA_SSIL).
fn gtao_indirect_now(on: bool) -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    crate::gtao::Indirect::from_env().applied(on, secs)
}

/// Whether this frame takes the specular occlusion of GTAO's bent normal
/// (with GTAO shown; AURORA_GTAO_SPECULAR).
fn gtao_specular_now() -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    crate::gtao::SpecularOcclusion::from_env().applied(secs)
}

/// Whether GTAO accumulates over the frames this frame
/// (AURORA_GTAO_TEMPORAL).
fn gtao_temporal_now() -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    crate::gtao::Temporal::from_env().applied(secs)
}

/// Whether GTAO reads the mesh normals this frame (AURORA_GTAO_NORMALS).
fn gtao_mesh_normals_now() -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    crate::gtao::Normals::from_env().mesh(secs)
}

/// Whether TAA reprojects with the motion vectors in the frame drawn `secs`
/// whole seconds into the session, for `AURORA_TAA_MOTION`: `0` the camera
/// alone through the depth (as before the motion vectors), `alt` one second
/// each, anything else on.
fn taa_motion_applied(v: Option<&str>, secs: u64) -> bool {
    match v.map(str::trim) {
        Some("0") | Some("off") => false,
        Some("alt") => secs.is_multiple_of(2),
        _ => true,
    }
}

fn taa_motion_now() -> bool {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    taa_motion_applied(MODE.get_or_init(|| std::env::var("AURORA_TAA_MOTION").ok()).as_deref(), secs)
}

/// AURORA_PROFILE: the summary also wants the time each step waited.
pub(crate) fn profile() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some())
}

/// Ends of the steps of a frame ([`RENDER_PHASES`]), in order: the time,
/// and with AURORA_PROFILE what the thread had run by then
/// (`thread_cpu::cycles`, a system call per mark).
struct Marks {
    cpu: bool,
    ends: Vec<(&'static str, Instant, u64)>,
}

impl Marks {
    /// `first` ended at `at`.
    fn start(first: &'static str, at: Instant) -> Self {
        let cpu = profile();
        Marks {
            cpu,
            ends: vec![(first, at, if cpu { crate::thread_cpu::cycles() } else { 0 })],
        }
    }

    /// `step` ends now.
    fn mark(&mut self, step: &'static str) {
        let cycles = if self.cpu { crate::thread_cpu::cycles() } else { 0 };
        self.ends.push((step, Instant::now(), cycles));
    }

    /// Each step after the first: its name, its time and the part of it
    /// spent off the processor (ms; 0 without the profile).
    fn steps(&self) -> impl Iterator<Item = (&'static str, f32, f32)> + '_ {
        self.ends.windows(2).map(|w| {
            let ms = (w[1].1 - w[0].1).as_secs_f32() * 1000.0;
            let waited = if self.cpu {
                crate::thread_cpu::waited_ms(ms, w[1].2.wrapping_sub(w[0].2))
            } else {
                0.0
            };
            (w[1].0, ms, waited)
        })
    }
}

fn ts_begin(t: &Option<GpuTimer>) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
    t.as_ref().map(|t| wgpu::RenderPassTimestampWrites {
        query_set: &t.query_set,
        beginning_of_pass_write_index: Some(0),
        end_of_pass_write_index: None,
    })
}

/// Dummy resources bound where a pass must not (or cannot) read the real ones.
struct Dummies {
    white: wgpu::TextureView,
    black: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// A 1^3 fog volume that lets everything through (0, 0, 0, 1).
    volume: wgpu::TextureView,
    /// A 1 x 1 fog ground (never read: `fog_look[6]` says none).
    ground: wgpu::TextureView,
}

/// Frame bind groups (group 0) for the different passes.
struct FrameGroups {
    /// Water mask generation: no reads from the targets being written.
    mask: wgpu::BindGroup,
    /// Prepass and scene pass A: no scene copy / depth reads.
    a: wgpu::BindGroup,
    /// Scene pass B: everything.
    b: wgpu::BindGroup,
    /// The blended faces that write the scene depth as they are drawn: `a`
    /// with the occlusion's depth, which their faint texels read to know
    /// whether they lie on the surface it was made for (common.wgsl
    /// `on_occlusion_surface`).
    blend: wgpu::BindGroup,
    /// Own uniforms: [0] water reflection, [1] mirror, [2] probe,
    /// [3]/[4] impostor pictures, [5] HUD, [6] drawn pick, [7] water exterior,
    /// [8] probe irradiance capture, [9] far survey.
    refl: [wgpu::BindGroup; 10],
}

/// What a frame draws into: the swapchain image, presented, or a photo's
/// own texture (`Capture::Snapshot`), read back and dropped.
/// `Backend::remake_surface`'s answer when another renderer holds the
/// window's surface (the second camera's).
const SURFACE_SHARED: &str = "the second camera holds the window";

/// How long a frame handed to sl-ngx's presenter waits for the frame
/// before it to be taken up: past it, the frame is not shown. Under Fifo
/// the presenter takes one every two refreshes (33 ms at 60 Hz).
#[cfg(all(feature = "dlss", target_os = "linux"))]
const FG_HAND_OVER_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

/// How long after sl-ngx's presenter first stalled (a frame's images not
/// released in time) it is tried once more: a stall from a moment's
/// hitch (the compositor, a hidden window) need not keep it off.
#[cfg(all(feature = "dlss", target_os = "linux"))]
const FG_STALL_RETRY: Duration = Duration::from_secs(5);

enum FrameTarget {
    Surface(wgpu::SurfaceTexture),
    Offscreen(wgpu::Texture),
}

impl FrameTarget {
    fn texture(&self) -> &wgpu::Texture {
        match self {
            FrameTarget::Surface(t) => &t.texture,
            FrameTarget::Offscreen(t) => t,
        }
    }
}

/// The passes of a frame and all they own. Lives on the render thread, or
/// in the `Renderer` itself with AURORA_RENDER_THREAD=0.
/// What the stochastic transparency is made from the first frame it is on
/// (`Backend::ensure_st`).
struct StInit {
    adapter: wgpu::Adapter,
    instance_flags: wgpu::InstanceFlags,
    /// the sample counts the colour, depth and transmittance formats take
    pass_supported: Vec<u32>,
    /// the scene's bind group layouts (frame, records, textures): the sample
    /// mask route's shader is written against them
    scene_groups: Vec<Vec<wgpu::BindGroupLayoutEntry>>,
}

pub(crate) struct Backend {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Destroyed by hand in `Drop`, unless the device is lost.
    surface: std::mem::ManuallyDrop<Arc<wgpu::Surface<'static>>>,
    /// What the window's surface is made again from, for DLSS frame
    /// generation (`renew_surface`); None off Wayland and for an external
    /// renderer.
    window: Option<crate::present::WindowHandles>,
    config: wgpu::SurfaceConfiguration,
    external: bool,
    /// Whether this renderer's drop shuts Streamline down on its device (DLSS,
    /// dlss.rs): the main renderer's, which goes with its device at exit or
    /// a switch to or from VR. Not an external one (it shares the main
    /// one's device), and not one `remake_refused` replaces or a try it
    /// refused: the device lives on, and Streamline on it holds the new
    /// renderer's feature.
    closes_ngx: bool,
    /// What the second camera's renderer is made from (second_view.rs):
    /// the window's start, kept (`seed` is let go once the start is over);
    /// None for an external renderer, or once one could not be made.
    second_seed: Option<Box<BackendInit>>,
    /// The second camera's renderer and picture, while its window is open.
    second: Option<Box<SecondView>>,
    /// What the video memory lets the second camera's picture have
    /// (`second_view::Budget`): kept through a remake, given back once the
    /// view has idled (window closed or paused).
    second_budget: crate::second_view::Budget,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    vr: Arc<crate::vr_control::Control>,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    xr_seed: Option<Box<BackendInit>>,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    xr_world: Option<Box<XrWorld>>,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    xr_finished: bool,
    /// Failed session set-ups of the current VR request, and when the next
    /// try may start (`XR_RETRIES`).
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    xr_retry: (u8, Option<std::time::Instant>),
    /// When the runtime's events were last read between VR sessions
    /// (`XR_IDLE_POLL`).
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    xr_polled: std::time::Instant,
    /// The window's size while a photo frame draws at its own size in
    /// `config` (`Capture::Snapshot`); put back by `result`.
    snapshot_window: Option<(u32, u32)>,
    /// Video memory the size-dependent render targets took when last made,
    /// and their pixels (`RenderStats::target_bytes_per_pixel`); the TAA
    /// history, made apart, in `taa_bytes`.
    target_bytes: Option<(u64, u64)>,
    taa_bytes: u64,
    surface_srgb: bool,
    egui: EguiSlot,
    ui_blur: Option<crate::ui_blur::Blur>,
    /// What a full video memory refused of the frame's targets, and when to
    /// try again (gpu_alloc.rs).
    oom: crate::gpu_alloc::Refusals,
    /// What the renderer was made from, kept until its start is over: made,
    /// then the user's settings applied by a frame, with nothing refused.
    seed: Option<Box<BackendInit>>,
    /// Video memory refused part of what the start makes outside the render
    /// targets (the placeholders, probes, shadow atlases, culling and
    /// particle buffers…, or the atlases the settings make again): the
    /// frame's bind groups hold it, so no try of the targets could bring the
    /// world back. The whole renderer is made again from `seed`, on the same
    /// device and window, at the targets' next try (`remake_refused`).
    remake: bool,
    /// The installed set is the 1x1 one that frees a refused set, made just
    /// before the next try (`rebuild_targets`): FSR's display-size part is
    /// made at that size too.
    targets_shrunk: bool,
    /// When to try the interface's blur and glass again; it goes without
    /// them until then.
    ui_targets_backoff: crate::gpu_alloc::Backoff,
    ui_glass: Option<crate::ui_glass::Glass>,
    previews: crate::preview::Cache,
    selection: Option<crate::selection::Overlay>,
    hud_selection: Option<crate::selection::Overlay>,
    prim_outlines: Option<crate::selection::PrimOutlines>,
    hud_prim_outlines: Option<crate::selection::PrimOutlines>,
    prim_outlines_idle: u32,
    hud_prim_outlines_idle: u32,
    transparent_prim_outlines: Option<crate::selection::PrimOutlines>,
    hud_transparent_prim_outlines: Option<crate::selection::PrimOutlines>,
    transparent_prim_outlines_idle: u32,
    hud_transparent_prim_outlines_idle: u32,
    /// The poser's hovered part (`part_faces`), as the selection's halo.
    part: Option<crate::selection::Overlay>,
    /// LiveMesh's Fit lab clipping map (fit_clip.rs), while it is on.
    fit_clip: Option<crate::fit_clip::FitClip>,
    /// Seeded from post depth while hovering; part faces resolve their own
    /// nearest surface here, including blended unrigged accessories.
    part_depth: Option<wgpu::TextureView>,
    /// The coverage pass of cut-out photos (cutout.rs), made on first use.
    cutout: Option<crate::cutout::Cutout>,
    /// The 360° snapshot's panorama pass (equirect.rs), made on first use.
    equirect: Option<crate::equirect::Equirect>,
    /// The faces of the 360° capture in progress, on the GPU (equirect.rs).
    cube: Option<crate::equirect::CubeTarget>,
    /// The panoramas being read back, asked in order (equirect.rs).
    equirect_reads: crate::equirect::Readbacks,
    /// The Director's film frames on their way back (film_readback.rs).
    film_reads: crate::film_readback::FilmReads,
    /// The Director's shutter (shutter.rs), made the first time a render
    /// uses it.
    shutter: Option<crate::shutter::ShutterAccum>,
    /// This frame's sub-frame of an offline frame with a shutter.
    shutter_now: Option<crate::Shutter>,
    /// Frames drawn since the last film frame (`SHUTTER_KEPT_FRAMES`).
    shutter_idle: u32,
    /// The six faces of a 360° capture are drawn one after the other: the
    /// snapshot size stays (the render targets are made once, not twice per
    /// face) from the first face to the frame after the last.
    cube_hold: bool,
    /// The frame in hand draws a face that is not the last: the hold goes on.
    cube_keep: bool,
    /// The capture camera (its step) of the face the frame in hand draws.
    cube_step: Option<usize>,
    frame_layout: wgpu::BindGroupLayout,
    records_layout: wgpu::BindGroupLayout,
    /// Layout of the scene's texture pages (textures.rs), for the pipelines.
    tex_layout: wgpu::BindGroupLayout,
    shadow_layout: wgpu::BindGroupLayout,
    post_layout: wgpu::BindGroupLayout,
    gbuf_layout: wgpu::BindGroupLayout,
    pipelines: Pipelines,
    /// Order-independent transparency (oit_stochastic.rs): made the first
    /// frame the method is on, with its pipelines for the scene's samples.
    st: Option<crate::oit_stochastic::Stochastic>,
    st_pipes: Option<crate::oit_stochastic::Pipes>,
    /// What `make_st` needs that the Backend does not keep.
    st_init: StInit,
    ssao: Ssao,
    gtao: crate::gtao::Gtao,
    water_effects: crate::water_effects::WaterGpu,
    /// The night sky's stars (stars.rs), made once.
    stars: wgpu::Buffer,
    /// The Milky Way map (stars.rs milky_way_texels), made once.
    milky_way: wgpu::TextureView,
    /// The northern lights' sky map, drawn each frame they show; made the
    /// first time they do (about 25 MB), the frame groups reading black
    /// until then.
    aurora_map: Option<crate::aurora_map::AuroraMap>,
    /// Its pipelines, while a thread of their own makes them.
    aurora_making: Option<std::sync::mpsc::Receiver<Option<crate::aurora_map::Pipelines>>>,
    /// The frames since the lights last showed, while the map is kept.
    aurora_idle: u32,
    contact: crate::contact_shadows::ContactShadows,
    /// The volumetric clouds (clouds.rs), made while the setting is on.
    clouds: Option<crate::clouds::Clouds>,
    /// This frame draws the volumetric clouds over the sky.
    clouds_now: bool,
    /// The far terrain, made when it is first drawn and let go once off.
    far_terrain: Option<crate::far_terrain::FarTerrain>,
    /// Its surveys of the land around (far_survey.rs), with it.
    far_survey: Option<crate::far_survey::Surveyor>,
    /// The ray-traced sun shadows (AURORA_RT_SHADOWS), and whether this
    /// frame traces them.
    rt: Option<crate::rt_shadows::RtShadows>,
    /// The ray tracer, or what an effect turned on needs, being made.
    rt_build: Option<RtBuild>,
    /// The worker making it stopped (a panic) or could not start: nothing is
    /// made again until ray tracing is turned off and on.
    rt_failed: bool,
    rt_now: bool,
    /// Aurora Weather's fog (fog.rs), made while it is on.
    fog: Option<crate::fog::Fog>,
    /// Aurora Weather's debris (debris.rs): made while it is on.
    debris: Option<crate::debris::Debris>,
    /// When the debris last moved, and its step this frame (s).
    debris_last: Option<Instant>,
    debris_dt: f32,
    /// This frame's fog: the height fog's terms of every view (none: no
    /// fog, or the camera under the water), and whether the main view
    /// reads the volume.
    fog_terms: Option<(crate::types::FogLook, f32)>,
    fog_volume_now: bool,
    /// The fog's volume is on: the shelter map is drawn for it.
    fog_shelter: bool,
    /// The soft sun shadows' pipelines, made with the first frame that
    /// wants them.
    soft: Option<crate::soft_shadows::SoftShadows>,
    /// This frame draws the soft shadows (`AURORA_SOFT_SHADOWS=alt`
    /// switches it each second).
    soft_now: bool,
    /// This frame draws the contact shadows (`AURORA_CONTACT_SHADOWS=alt`
    /// switches them each second).
    contact_now: bool,
    /// This frame's GTAO reads the mesh normals the depth prepass draws
    /// (`AURORA_GTAO_NORMALS=alt` switches them each second).
    gtao_normals_now: bool,
    /// This frame's depth prepass writes each pixel's motion (`motion_view`):
    /// GTAO reads the mesh normals beside it, or TAA reprojects with it.
    motion_now: bool,
    /// This frame draws the blended faces opaque to the eye into the
    /// occlusion's depth (`AURORA_BLEND_AO`).
    blend_ao_depth: bool,
    bloom: crate::bloom::Bloom,
    /// The automatic exposure of skies that are not classic (exposure.rs).
    exposure: crate::exposure::Exposure,
    /// The photo viewfinder's luminance histogram (histogram.rs).
    histogram: crate::histogram::Histogram,
    /// The small pictures of the view asked for (thumbnail.rs).
    thumbnails: crate::thumbnail::Thumbnails,
    /// The glow was drawn last frame: its image is there for the exposure.
    glow_drawn: bool,
    frame_buffer: wgpu::Buffer,
    refl_buffers: [wgpu::Buffer; 10],
    hud_depth: Option<(u32, u32, wgpu::TextureView)>,
    probes: crate::probes::Probes,
    /// Faces (bit per face) of the probe being captured that have their
    /// irradiance capture: all six, its irradiance comes from it.
    probe_irr_faces: u8,
    groups: FrameGroups,
    gbuf_group: Option<wgpu::BindGroup>,
    ssao_groups: Option<(wgpu::BindGroup, wgpu::BindGroup)>,
    dummies: Dummies,
    lin_clamp: wgpu::Sampler,
    /// The scene's records, palettes and skin bindings; rebuilt when the
    /// frame's `SceneGpu::records_key` differs from `records_key`.
    records_bind_group: wgpu::BindGroup,
    records_key: (u64, u64),
    /// Shadow atlas: one tile per cascade (see `make_shadow_atlas`).
    shadow_view: wgpu::TextureView,
    /// The shadow map of the probe being captured, its matrix for the shaders
    /// (drawn at the capture's first face, read by its six) and its group.
    probe_shadow_view: wgpu::TextureView,
    probe_shadow_vp: Mat4,
    probe_shadow_buffer: wgpu::Buffer,
    probe_shadow_group: wgpu::BindGroup,
    shadow_buffers: Vec<wgpu::Buffer>,
    shadow_bind_groups: Vec<wgpu::BindGroup>,
    shadow_size: u32,
    /// The shadow atlas's real size in texels (the shed one is small).
    shadow_dims: (u32, u32),
    shadow_count: u8,
    /// The projector map the rain's shelter takes while it is drawn
    /// (`projector_shadows::shelter_slot`): past the projectors' maps.
    shelter_slot: usize,
    /// With the shadows off, the shelter map drawn alone: its matrix and
    /// when (kept in the atlas, which nothing else draws then; drawn again
    /// when it follows the camera, or after `SHELTER_REFRESH`).
    shelter_drawn: Option<(Mat4, Instant)>,
    /// Deep snow's base map as it was last drawn: the shelter map it read,
    /// its corner, and when (drawn again after `SHELTER_REFRESH`).
    snow_base_drawn: Option<(Option<(Mat4, Instant)>, [f32; 2], Instant)>,
    /// Where the shelter map is centred (`follow_shelter`): the camera when
    /// it last went a metre from it.
    shelter_centre: Option<Vec3>,
    /// Opaque casters shared between the cascades (shadow_merge.rs).
    shadow_merge: crate::shadow_merge::ShadowMerge,
    post_buffer: wgpu::Buffer,
    post_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,
    glow: Glow,
    /// Depth of field, made the first time it is on.
    dof: Option<crate::dof::Dof>,
    /// Motion blur, made the first time it is on.
    motion_blur: Option<crate::motion_blur::MotionBlurPass>,
    /// The normals and motion target while traced lighting or motion blur reads
    /// it and neither GTAO nor TAA has one (`motion_view`); its size.
    prepass_motion: Option<((u32, u32), wgpu::TextureView)>,
    /// This frame draws the motion blur (`motion_blur_wanted`).
    blur_now: bool,
    /// The sun's and the moon's shafts, made the first time they are on.
    sun_shafts: Option<crate::sun_shafts::SunShafts>,
    /// The photo's look, made the first time one is on.
    looks: Option<crate::looks::Looks>,
    /// The photo filters' catalogue pictures, while the catalogue asks for
    /// them (look_thumbs.rs).
    look_thumbs: Option<crate::look_thumbs::LookThumbs>,
    rlva_spheres: Option<crate::rlva::Spheres>,
    /// The motion vectors' view (AURORA_DEBUG_MOTION).
    motion_debug: Option<crate::motion_debug::MotionDebug>,
    /// Frame generation (frame_gen.rs): Preferences › Graphics, or the
    /// test modes of AURORA_FG_PROTO.
    frame_gen: Option<crate::frame_gen::FrameGen>,
    /// Frame generation is not available on this device (not Vulkan).
    frame_gen_refused: bool,
    /// The last change of the window's size: frame generation pauses while
    /// it keeps changing (`frame_gen::resize_settled`).
    frame_gen_resized: Option<std::time::Instant>,
    /// Frame generation is off because video memory refused something
    /// (`frame_gen::memory_settled`), for its message.
    frame_gen_memory_full: bool,
    rlva_overlays: Option<crate::rlva::overlay::Overlays>,
    rlva_resolution_divisor: u32,
    rlva_scaled: Option<crate::rlva::resolution::Scaled>,
    smaa: Smaa,
    smaa_targets: Option<SmaaTargets>,
    targets: Targets,
    indirect: wgpu::Buffer,
    indirect_cpu: Vec<DrawIndexedIndirect>,
    occlusion: crate::occlusion::Occlusion,
    /// GPU-driven draw lists: the compute culling of the scene's face and
    /// object tables, and its bins (gpu_cull.rs).
    cull: GpuCull,
    /// The device can draw the GPU lists (and AURORA_CPU_CULL is not set).
    gpu_cull: bool,
    /// Depth under the cursor (hover without waiting, clicks).
    depth_pick: crate::pick::DepthPick,
    /// Faces drawn under a clicked pixel (drawn_pick.rs).
    drawn_pick: crate::drawn_pick::DrawnPick,
    /// The poser's part under the cursor (part_pick.rs), and this frame's
    /// pixel to read; whether the part overlay draws this frame (a part is
    /// lit: the subject's faces are also listed for the pick alone).
    part_pick: crate::part_pick::PartPick,
    part_pick_px: Option<([u32; 2], [u32; 2])>,
    part_lit: bool,
    /// Frames since a part was last lit: its overlay images go after
    /// `OVERLAY_IDLE_FRAMES`.
    part_idle: u32,
    /// Frames without the Fit lab's map: its images go after
    /// `OVERLAY_IDLE_FRAMES`, so a garment out of view a moment keeps them.
    fit_idle: u32,
    /// This frame draws the Fit lab's map: it has its parameters and faces.
    fit_lit: bool,
    /// The world's labels, drawn behind what the scene has in front of
    /// them (label_depth.rs).
    label_depth: crate::label_depth::LabelDepth,
    impostors: Impostors,
    /// Last frame's matrices for the motion vectors (motion_history.rs).
    motion_history: crate::motion_history::MotionHistory,
    /// The scene moved as a whole (`FramePacket::motion_cut`) and no frame
    /// was submitted since: the next one takes its matrices as the previous.
    motion_cut: bool,
    /// The last submitted frame kept its matrices for the next one: only
    /// while something reads the motion (`motion_now`).
    motion_kept: bool,
    cull_cpu: Vec<crate::occlusion::CullDraw>,
    particle_buffer: wgpu::Buffer,
    particle_backoff: crate::gpu_alloc::Backoff,
    timer: Option<GpuTimer>,
    /// Two threads that finish command encoders beside this one.
    finishers: Helpers<wgpu::CommandEncoder, wgpu::CommandBuffer>,
    msaa_samples: u32,
    /// The optional paths the scene's pipelines were compiled with
    /// ([`ShaderPaths`]): the soft shadows' mask is drawn and read only while
    /// they carry its path.
    shader_paths: ShaderPaths,
    /// The G-buffer the scene's pipelines were compiled for: its format,
    /// none without it (`gbuf_wanted`; with Ray Reconstruction alone asking
    /// for one, they draw its own, `gbuf_drawn`). The targets are made of
    /// it, not of the settings: a set compiling for another precision draws
    /// into the one of before until it arrives.
    gbuf_pipelines: Option<wgpu::TextureFormat>,
    /// The sample counts the device draws 16 normalized bits at, 1
    /// included: none without the format (`GBUF_WIDE`).
    gbuf_wide: Vec<u32>,
    /// The pipelines and targets draw Ray Reconstruction's guides
    /// (`rr_here` when they were built).
    rr_compiled: bool,
    /// A capture compiled super resolution's pipelines, Ray
    /// Reconstruction refused for the captures (`dlss::snapshot_rr_refused`,
    /// `snapshot_without_rr`): the window between two captures keeps them
    /// too, so that a film does not compile them again at every frame.
    /// Until no capture follows within `DLSS_ASIDE` (the run over,
    /// `end_snapshot_rr_off`); the instant is when the last capture gave
    /// the window its size back (`release_snapshot`), None while one is
    /// drawn. The captures themselves follow the refusal, which outlives
    /// the run.
    snapshot_rr_off: Option<Option<Instant>>,
    /// The pipelines being compiled for other samples, SSR, another
    /// G-buffer format or Ray Reconstruction, if any.
    pipeline_build: Option<PipelineBuild>,
    /// This frame draws a photo or film frame, or belongs to a photo drawn
    /// in parts (its whole drawn small, its tiles, the frames between
    /// them: `FrameParams::photo_job`) or a 360° capture: a
    /// `pipeline_build` done meanwhile waits, so that a tiled photo's
    /// tiles and a 360° capture's faces keep the pipelines and targets
    /// they began with. A photo waiting for the 3D drawing to resume
    /// (`PausedPart`) holds them as long; the frames meanwhile draw with
    /// the pipelines they have.
    capturing: bool,
    /// The captures' Ray Reconstruction refusal as the capture under way
    /// began with it: kept while `capturing`, so that the retry of Try
    /// again or another model meanwhile does not give its later tiles or
    /// faces Ray Reconstruction that the first ones drew without
    /// (`snapshot_rr_refused`). The model itself changes at once
    /// (`remodel_dlss`), as any setting does.
    rr_latched: bool,
    /// The settings were applied once: the first apply moves from
    /// `RenderSettings::default`, which is no change of the user's
    /// (`rr_retry` waits for a real one).
    settings_applied: bool,
    /// The pipeline workers still running, a set no longer wanted included:
    /// waited for when the renderer is dropped (`wait_pipeline_workers`).
    pipeline_workers: Vec<std::thread::JoinHandle<()>>,
    /// Development builds' shader reload (shader_reload.rs): the last
    /// request taken, and the set compiling for it.
    reload_seen: u64,
    reload_build: Option<ReloadBuild>,
    /// Rain prototype's wetness memory bookkeeping.
    rain_wet: RainWet,
    snow_trail: SnowTrail,
    vsync: bool,
    /// The surface presents under Fifo for DLSS frame generation, whatever
    /// the vsync (`set_presentation`).
    fg_paced: bool,
    /// The main thread lets frame generation run (`SurfaceState::fg_allowed`).
    fg_allowed: bool,
    /// Presentation modes of the surface, read when it was created.
    present_modes: Vec<wgpu::PresentMode>,
    settings: RenderSettings,
    taa: Option<Taa>,
    /// The TAA history (and DLSS's feature with it) is wanted but left to
    /// the render targets' remake, which makes it once at the new size:
    /// made before it, DLSS would make a feature for the old size first.
    taa_pending: bool,
    /// The last ask to try DLSS again this renderer acted on
    /// (`crate::dlss::retry_asked`, Preferences' button).
    dlss_retry: u64,
    /// The display size of this renderer's last DLSS that was not a
    /// snapshot's: a resize waits for its size to hold before DLSS is
    /// made (`crate::dlss::resizing`), each renderer its own.
    dlss_last: std::cell::Cell<Option<(u32, u32)>>,
    /// When the size a resize left has held long enough for DLSS to be
    /// made at it (`dlss_after_resize`): FSR draws until then, and no
    /// remake of the targets follows a resize that stopped.
    dlss_due: std::cell::Cell<Option<Instant>>,
    /// Apple MetalFX's scalers, made on a worker thread (metalfx.rs): FSR
    /// draws until the one for the targets' sizes is there.
    metalfx_maker: crate::metalfx::Maker,
    /// DLSS drew the last frame that reached the upscale, and in which
    /// mode (None: FSR or another anti-aliasing): what each frame's stats
    /// report, a skipped frame's too, so that a crash note written while
    /// the window is minimized names DLSS, not the setting's FSR.
    dlss_drew: Option<crate::DlssDrawing>,
    /// A DLSS set aside by a remake of the targets, with when: the
    /// window's while a snapshot draws, the snapshot's once it is over.
    /// A film's export swaps the window's targets and a frame's at every
    /// frame: each keeps its feature for the next swap (`make_taa`)
    /// instead of making both again (~35 ms each). A snapshot's left
    /// unused goes after `DLSS_ASIDE`, and any goes when the targets are
    /// refused.
    dlss_aside: Option<(crate::dlss::Dlss, Instant)>,
    /// DLSS frame generation's images while it runs (`fg_on`, dlss_fg.rs)
    fg: Option<crate::dlss_fg::FrameGen>,
    /// The size (and whether the presenter's ring) the video memory last
    /// refused frame generation's images at: off at that size, the frame
    /// presented as drawn, until the window's size changes (`make_fg`)
    fg_refused: Option<((u32, u32), bool)>,
    /// Linux: sl-ngx's presenter on the window's surface while frame
    /// generation runs (dlss.rs `Presenter`), and why it last could not
    /// run or stopped: frame generation then presents the prototype's way
    /// (two presents a frame, dlss_fg.rs) until the setting is next off
    /// (or, for the second camera, until it lets go of the surface; a
    /// first stall, `FG_STALL_RETRY` later)
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fg_presenter: Option<crate::dlss::Presenter>,
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fg_present_refused: Option<crate::dlss_fg::FgRefusal>,
    /// Linux: a presenter that could not be stopped (Streamline's lock not
    /// had, `Presenter::end`): its swapchain may still hold the window, so
    /// the window is not configured and no frame is drawn to it until a
    /// later frame stops it (`fg_presenter_left_ended`)
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fg_presenter_left: Option<crate::dlss::Presenter>,
    /// Linux: the presenter's stalls (`FgRefusal::Stalled`) since the
    /// setting was last off, and when the last one stopped it: the first
    /// is tried again once, `FG_STALL_RETRY` later
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fg_stalls: (u32, Option<Instant>),
    /// Linux: Reflex failed on the presenter that ran for it alone, which
    /// then stopped (it would only force Fifo and copy each frame): off
    /// until Reflex alone is next not wanted
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    reflex_alone_failed: bool,
    /// Linux: Reflex alone as last published (`dlss_fg::reflex_alone`);
    /// None before the window's renderer first published it, which it
    /// does at its first frame, so a renderer made anew (GPU recovery)
    /// clears what the one before it left
    reflex_alone_shown: Option<Option<crate::dlss_fg::ReflexAlone>>,
    /// frame generation's frames counted over a second, while it runs,
    /// for Preferences (`dlss_fg::status`)
    fg_meter: Option<crate::dlss_fg::Meter>,
    /// Windows' frame generation (Streamline's, at the present): the
    /// window's image before the interface and the interface alone, in
    /// its format and size
    #[cfg(windows)]
    fg_hudless: Option<crate::dlss_fg::Interface>,
    /// Windows' frame generation: frames the window's size or vsync
    /// change has waited for a present asked off, whose swapchain is not
    /// made under frame generation (DLSS-G guide §17); 0 when none waits
    #[cfg(windows)]
    fg_hold: u8,
    /// the video memory refused the image before the interface at this
    /// size: not asked again until the window changes
    #[cfg(windows)]
    fg_hudless_refused: Option<wgpu::Extent3d>,
    /// This frame's TAA jitter in pixels, y down: where it moved the image.
    taa_jitter: glam::Vec2,
    prev_view_proj: Option<Mat4>,
    /// The last frame's projection and view, without the jitter, for the
    /// motion vectors.
    prev_motion_view: Option<(Mat4, Mat4)>,
    frame_index: u64,
    /// Texture animation clock (tex_anim.rs) and its value for this frame.
    anim_clock: crate::tex_anim::AnimClock,
    /// (x, y the effects' clock, z, w the animated textures')
    anim_now: [u32; 4],
    /// `shadow_cull::path` bits of the frame being drawn.
    shadow_path: u32,
    /// Inverse view-projection the last frame's depth was drawn with, the
    /// temporal jitter included (picking).
    last_inv_vp: Mat4,
    /// The planet's curvature the last frame was drawn with (picking).
    last_curvature: Curvature,
    msaa_supported: Vec<u32>,
    /// Set by the device-lost callback: the GPU is never waited on again
    /// (device_lost.rs).
    lost: crate::device_lost::DeviceLost,
    /// Each frame's submission, read by the main thread before the next
    /// frame reads its input (pacing.rs).
    gpu_frames: std::sync::Arc<crate::pacing::GpuFrames<wgpu::SubmissionIndex>>,
    /// Where the replay of the journal stages its buffer writes.
    write_staging: crate::write_staging::WriteStaging,
    /// The texture table's slots whose texture writes could not be made
    /// since the last result (write_staging.rs `Staged::lost`).
    lost_textures: Vec<u32>,
    /// The surfaces of the interface's windows outside the viewer's
    /// (outside.rs); the window's renderer alone has any.
    outside: crate::outside::Surfaces,
}

impl Drop for Backend {
    /// After a device loss the swapchain image of the last frame never comes
    /// back: the work that holds it never finishes, and destroying the
    /// surface panics in wgpu (`release_resources`: "SwapchainAcquireSemaphore
    /// still in use by a SurfaceTexture", wgpu-hal 30). The session closing
    /// properly after a "GPU device lost" then ended with a Rust panic
    /// (#1650). A lost device only closes the viewer, so the surface is left
    /// to the process, which releases it with the driver's objects.
    fn drop(&mut self) {
        // (Preferences' line under the switch is the window renderer's:
        // never left showing frame generation's rates after it, through a
        // remake or a device loss; the next renderer measures its own)
        if self.fg_meter.take().is_some() {
            crate::dlss_fg::set_status(None);
        }
        // (and the line under Reflex, Linux's Reflex alone, the same way)
        if matches!(self.reflex_alone_shown, Some(Some(_))) {
            crate::dlss_fg::set_reflex_alone(None);
        }
        // sl-ngx's presenters before the surface they present to, the
        // running one and one a frame could not stop (`fg_presenter_left`).
        // One that cannot be ended keeps its ring (`Presenter::end`), and
        // its swapchain may still hold the window: the surface is then left
        // to the process, like a lost device's, never destroyed under it
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        let window_held = {
            let mut held = false;
            for mut presenter in [self.fg_presenter.take(), self.fg_presenter_left.take()].into_iter().flatten() {
                if !presenter.end() {
                    held = true;
                    // (its drop would only wait for the lock once more)
                    std::mem::forget(presenter);
                }
            }
            if held {
                std::mem::forget(self.fg.take());
            }
            held
        };
        #[cfg(not(all(feature = "dlss", target_os = "linux")))]
        let window_held = false;
        if self.lost.get() {
            // (DLSS's features stay with the lost device: the flag says so
            // to dlss.rs, which never calls Streamline on it again)
            log::warn!("GPU device lost: the window surface is left to the process");
            self.outside.leak();
            return;
        }
        self.wait_pipeline_workers();
        // Windows: frame generation asked off and DLSS's feature let go
        // (`Dlss::retire`: off without its memory, then freed) before the
        // swapchain Streamline's proxy holds goes with the surface
        // (DLSS-G guide §6.4, §17), its image before the interface once
        // Streamline is through with it
        #[cfg(windows)]
        {
            if let Some((dlss, _)) = self.taa.as_mut().and_then(|t| t.dlss.as_mut()) {
                dlss.fg_off();
            }
            self.taa = None;
            self.fg_hudless_drop();
        }
        if window_held {
            log::warn!("DLSS frame generation: sl-ngx's presenter still holds the window: its surface is left to the process");
        } else {
            // SAFETY: dropped once, here, and never used again: the backend
            // is being dropped.
            unsafe { std::mem::ManuallyDrop::drop(&mut self.surface) };
        }
        // the main renderer goes with its device (the viewer's exit, a
        // switch to or from VR): Streamline is shut down on it, bounded, and lets
        // go of it (an external renderer shares the main one's device)
        if self.closes_ngx {
            crate::dlss::closing(&self.device);
        }
    }
}

/// egui's renderer, made once and moved from one backend to the next by
/// `Backend::remake_refused`: egui-wgpu makes its buffers with
/// `create_buffer_init`, which panics on a buffer a full video memory
/// refused, and its textures (the fonts) are only sent once. Empty only
/// inside `remake_refused`.
struct EguiSlot(Option<egui_wgpu::Renderer>);

impl std::ops::Deref for EguiSlot {
    type Target = egui_wgpu::Renderer;

    fn deref(&self) -> &egui_wgpu::Renderer {
        self.0.as_ref().expect("egui renderer: only taken inside remake_refused")
    }
}

impl std::ops::DerefMut for EguiSlot {
    fn deref_mut(&mut self) -> &mut egui_wgpu::Renderer {
        self.0.as_mut().expect("egui renderer: only taken inside remake_refused")
    }
}

/// The second camera's renderer (second_view.rs): an external backend, as
/// an eye of VR, and the texture egui shows its picture from.
struct SecondView {
    backend: Backend,
    target: Option<crate::second_view::Target>,
    /// When to try the picture's texture again at a size it refused (a
    /// smaller size is tried at once).
    target_backoff: crate::gpu_alloc::Backoff,
    /// Frames since the last one that asked for the view.
    idle: u32,
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
struct XrWorld {
    backends: [Backend; 2],
    mirror: crate::vr_mirror::Mirror,
    grading: Option<crate::vr_mirror::HeadsetGrade>,
    session: crate::xr_frame::Session,
    runtime: openxr::Instance,
}

/// What the main thread's `Renderer` creates the backend from.
#[derive(Clone)]
pub(crate) struct BackendInit {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// None in a kept seed (`Backend::seed_of`): the window's surface of
    /// the moment is put in when a renderer is made from it, since
    /// `renew_surface` can replace it.
    pub surface: Option<Arc<wgpu::Surface<'static>>>,
    pub window: Option<crate::present::WindowHandles>,
    pub external: bool,
    pub vr: Arc<crate::vr_control::Control>,
    pub output_format: Option<wgpu::TextureFormat>,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    pub xr: Option<(openxr::Instance, openxr::SystemId)>,
    pub adapter: wgpu::Adapter,
    pub width: u32,
    pub height: u32,
    pub vsync: bool,
    /// The device has TIMESTAMP_QUERY (GPU timers).
    pub timestamps: bool,
    /// MSAA sample counts other than 4 can be used
    /// (TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES).
    pub adapter_specific: bool,
    pub gpu_cull: bool,
    pub tex_layout: wgpu::BindGroupLayout,
    /// its entries (the stochastic transparency's sample mask shader)
    pub tex_layout_entries: Vec<wgpu::BindGroupLayoutEntry>,
    /// The flags the instance was made with (the sample mask shader's debug
    /// information follows them).
    pub instance_flags: wgpu::InstanceFlags,
    /// The scene's buffers at the start (first records bind group).
    pub scene: SceneGpu,
    pub anim_clock: crate::tex_anim::AnimClock,
    pub lost: crate::device_lost::DeviceLost,
    /// Each frame's submission, for the frame pacing (pacing.rs).
    pub gpu_frames: std::sync::Arc<crate::pacing::GpuFrames<wgpu::SubmissionIndex>>,
    /// The CPU can map little video memory (`vram::SMALL_MAPPABLE_MB`):
    /// the journal's staging buffers stay small (write_staging.rs).
    pub small_mappable: bool,
}

pub(crate) fn skin_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 2] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint8x4,
            offset: 0,
            shader_location: 3,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm16x4,
            offset: 4,
            shader_location: 4,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<SkinVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRS,
    }
}

pub(crate) fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 3] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Snorm8x4,
            offset: 12,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 16,
            shader_location: 2,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRS,
    }
}

fn particle_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 11] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32,
            offset: 12,
            shader_location: 1,
        },
        // (the parent's end of a ribbon's segment)
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 48,
            shader_location: 7,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32,
            offset: 60,
            shader_location: 8,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 64,
            shader_location: 9,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: 76,
            shader_location: 10,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 16,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32,
            offset: 24,
            shader_location: 3,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: 28,
            shader_location: 4,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 32,
            shader_location: 5,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32,
            offset: 44,
            shader_location: 6,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<ParticleInstance>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Vb {
    None,
    Mesh,
    Particle,
    Sprite,
    /// Aurora Weather's footprints, one an instance (`vs_snow_print`).
    Print,
    /// Aurora Weather's debris, a particle an instance (`vs_debris`).
    Debris,
}

/// The most footprints kept (32 bytes each).
const MAX_SNOW_PRINTS: usize = 16384;

fn print_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 2] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 16,
            shader_location: 1,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: 32,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

/// Aurora Weather's debris: a particle an instance, its four vec4
/// (debris.rs `STRIDE`; `vs_debris`).
fn debris_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];
    wgpu::VertexBufferLayout {
        array_stride: crate::debris::STRIDE,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

fn sprite_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 4] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32,
            offset: 12,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 16,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 28,
            shader_location: 3,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<ImpostorSprite>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

/// The tint inside the poser's hovered part (the selection overlay's pulse,
/// held): which part reads at once, its clothing still seen through it.
const PART_TINT: f32 = 0.4;
/// The part's halo against the selection's: a little wider, a soft glow
/// around the body rather than a line (a game's hover outline on a
/// character).
const PART_HALO: f32 = 1.25;
/// Frames an unused outline or posed-part target is retained (about 4 s at 60 fps).
const OVERLAY_IDLE_FRAMES: u32 = 240;
/// Overlay depth tests against the scene's (`post_depth`): with an
/// upscaler, that depth is the nearest render pixel's at the display's size,
/// a little in front of a slanted surface's own pixels, which would fail one
/// in two (a hatched tint, holes in the pick); a bias that grows with the
/// slope covers that gap, the constant one the selection's.
const OVERLAY_DEPTH_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState {
    constant: 1,
    slope_scale: 2.0,
    clamp: 0.0,
};

// Posed-part masks and picks resolve their nearest surface in a private
// copy of the post-processing depth.
fn overlay_depth_desc(base: PipeDesc<'_>, format: wgpu::TextureFormat, write_mask: wgpu::ColorWrites) -> PipeDesc<'_> {
    PipeDesc {
        cull: None, // the fragments retain each material's sidedness
        samples: 1,
        format: Some(format),
        depth_write: true,
        write_mask,
        depth_bias: OVERLAY_DEPTH_BIAS,
        ..base
    }
}

#[path = "pipeline_batch.rs"]
mod pipeline_batch;
use pipeline_batch::Resolve as _;

#[path = "pipeline_fold.rs"]
mod pipeline_fold;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectHighlight {
    Wire,
    BarycentricWire,
    SolidMask,
    LayerMask,
}

// Native lines, then edges of filled triangles. Each has child and root colors.
type SelectionWirePipelines = [Option<[wgpu::RenderPipeline; 2]>; 2];
pub(crate) const BARYCENTRIC_WIRE_SHADER: &str = include_str!("shaders/selection_wire.wgsl");

fn object_highlight_desc(base: PipeDesc<'_>, kind: ObjectHighlight) -> PipeDesc<'_> {
    // At a grazing angle a slope bias can span a wall in a single pixel.
    // Filled triangles use the scene's own interpolation. Native lines on
    // older GPUs get a small floating-point depth allowance, independent
    // of slope, since their samples differ from a filled surface's.
    PipeDesc {
        cull: None,
        polygon_line: kind == ObjectHighlight::Wire,
        depth_write: kind == ObjectHighlight::SolidMask,
        depth_compare: wgpu::CompareFunction::GreaterEqual,
        depth_bias: wgpu::DepthBiasState {
            constant: if kind == ObjectHighlight::Wire { 64 } else { 1 },
            ..Default::default()
        },
        ..base
    }
}

/// Feed synthetic vertices to the real object highlight pipeline states.
#[cfg(test)]
pub(crate) fn object_highlight_test_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    kind: ObjectHighlight,
    fs: &str,
    format: wgpu::TextureFormat,
    write_mask: wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    let base = PipeDesc {
        label: "object highlight regression",
        vs: if matches!(kind, ObjectHighlight::Wire | ObjectHighlight::BarycentricWire) {
            "vs_wire"
        } else {
            "vs"
        },
        fs: Some(fs),
        vb: Vb::None,
        cull: None,
        blend: None,
        write_mask,
        depth_write: false,
        depth_compare: wgpu::CompareFunction::GreaterEqual,
        a2c: false,
        samples: 1,
        format: Some(format),
        gbuf: None,
        albedo: false,
        range: None,
        depth_format: Some(DEPTH_FORMAT),
        depth_bias: Default::default(),
        constants: &[],
        polygon_line: false,
        unclipped_depth: false,
    };
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    make_pipeline(device, module, &layout, object_highlight_desc(base, kind))
}

#[cfg(test)]
#[path = "part_tests.rs"]
mod part_tests;

#[derive(Clone, Copy)]
struct PipeDesc<'a> {
    label: &'a str,
    vs: &'a str,
    fs: Option<&'a str>,
    vb: Vb,
    cull: Option<wgpu::Face>,
    blend: Option<wgpu::BlendState>,
    /// Channels written to the first color target.
    write_mask: wgpu::ColorWrites,
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    a2c: bool,
    samples: u32,
    format: Option<wgpu::TextureFormat>,
    /// Second color target (G-buffer for SSR), of this format.
    gbuf: Option<wgpu::TextureFormat>,
    /// With `gbuf`, a third: the base colour, for Ray Reconstruction
    /// (`RenderSettings::rr_guides`).
    albedo: bool,
    /// Second color target of the passes of the exact blend order
    /// (`blend_exact::Lists::range`): its blend, and what is written.
    range: Option<(Option<wgpu::BlendState>, wgpu::ColorWrites)>,
    depth_format: Option<wgpu::TextureFormat>,
    depth_bias: wgpu::DepthBiasState,
    constants: &'a [(&'a str, f64)],
    /// Draw triangle edges only (POLYGON_MODE_LINE).
    polygon_line: bool,
    /// Preserve water geometry in front of the near plane.
    unclipped_depth: bool,
}

/// The main view's draws, in the order of their indirect arguments, each list
/// with what the occlusion does to it. `shaders/occlusion.wgsl` reads its table
/// by index against those arguments, so both are made from this one array. A
/// cut-out photo leaves the ground and the water out of the view (cutout.rs);
/// the reflections and the probes keep them, for the light they give.
fn main_view_lists<'a>(lists: &'a DrawLists, cutout: bool) -> [(&'a [DrawCmd], u32); 13] {
    use crate::occlusion::{KIND_NONE, KIND_PREPASS, KIND_TESTED};
    let background = |list: &'a [DrawCmd]| -> &'a [DrawCmd] { if cutout { &[] } else { list } };
    [
        (background(&lists.terrain), KIND_NONE),
        (background(&lists.terrain_pbr), KIND_NONE),
        (background(&lists.terrain_mask), KIND_NONE),
        (&lists.opaque, KIND_PREPASS),
        (&lists.opaque_two_sided, KIND_PREPASS),
        (&lists.mask, KIND_PREPASS),
        (&lists.mask_two_sided, KIND_PREPASS),
        (background(&lists.water), KIND_NONE),
        (&lists.water_exclusion, KIND_NONE),
        (&lists.blend, KIND_TESTED),
        (&lists.glow, KIND_TESTED),
        (&lists.glow_alpha, KIND_TESTED),
        (&lists.blend_under_water, KIND_TESTED),
    ]
}

/// Draws of `list` whose bounding sphere touches the view of `view_proj`
/// (side and near planes; reverse-Z infinite projections have no far plane).
fn cull_to_view(view_proj: Mat4, list: &[ShadowCaster]) -> Vec<DrawCmd> {
    let planes = crate::gpu_cull::view_planes(view_proj).map(|p| p.to_array());
    list.iter()
        .filter(|c| crate::gpu_cull::sphere_in(&planes, c.center, c.radius))
        .map(|c| c.cmd)
        .collect()
}

/// The mirror's blended faces (`DrawLists::reflection_blend`) that its view
/// of `view_proj` touches: the first `rigged` of `list` in their order, then
/// the others back to front from the mirror's camera at `eye` (its own
/// distances, not the main view's: what is near the main camera may be far in
/// the mirror). Equal distances keep their order.
fn mirror_blend_order(view_proj: Mat4, eye: Vec3, list: &[DrawCmd], rigged: usize) -> [Vec<DrawCmd>; 2] {
    let rigged = rigged.min(list.len());
    let first = cull_cmds_to_view(view_proj, &list[..rigged]);
    let mut rest = cull_cmds_to_view(view_proj, &list[rigged..]);
    let distance = |c: &DrawCmd| eye.distance_squared(Vec3::new(c.bounds[0], c.bounds[1], c.bounds[2]));
    rest.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
    [first, rest]
}

/// Draws of `list` whose `bounds` touch the view (radius 0: always kept).
fn cull_cmds_to_view(view_proj: Mat4, list: &[DrawCmd]) -> Vec<DrawCmd> {
    let planes = crate::gpu_cull::view_planes(view_proj).map(|p| p.to_array());
    list.iter()
        .filter(|c| {
            c.bounds[3] <= 0.0 || crate::gpu_cull::sphere_in(&planes, Vec3::new(c.bounds[0], c.bounds[1], c.bounds[2]), c.bounds[3])
        })
        .copied()
        .collect()
}

/// A part of scene pass B, drawing over the color of pass A. `last`: the
/// part that resolves the multisampled color (the others keep it for the
/// next part); `write_depth`: the part of the rigged blended faces, the
/// others only read the depth (also sampled through the frame group).
fn begin_scene_b<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    t: &Targets,
    label: &'static str,
    last: bool,
    write_depth: bool,
) -> wgpu::RenderPass<'a> {
    begin_scene_b_on(encoder, t, label, last, write_depth, t.depth_msaa.as_ref().unwrap_or(&t.depth_ss))
}

/// [`begin_scene_b`] on another depth attachment of the same size and
/// samples (`Targets::blend_layers`).
fn begin_scene_b_on<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    t: &Targets,
    label: &'static str,
    last: bool,
    write_depth: bool,
    depth: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    let (view, resolve) = match &t.color_msaa {
        Some(msaa) => (msaa, Some(&t.color)),
        None => (&t.color, None),
    };
    let single = resolve.is_none();
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: resolve.filter(|_| last),
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: if single || !last {
                    wgpu::StoreOp::Store
                } else {
                    wgpu::StoreOp::Discard
                },
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: write_depth.then_some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Whether the scene's pipelines carry the soft shadows' path for `s`: the
/// setting, or `AURORA_SOFT_SHADOWS` asking for the mask whatever it says.
/// Off, the shaders are compiled without it (`common_shader_for`), so a frame
/// that never reads the mask pays nothing for it.
fn soft_path(s: &RenderSettings) -> bool {
    crate::soft_shadows::Override::from_env().needed(s.soft_shadows)
}

/// Whether the scene pass draws Ray Reconstruction's guides (the G-buffer
/// with a base colour beside it): `RenderSettings::rr_guides`, Streamline has not
/// refused it on this device, and something is traced. Without a traced
/// effect RR has nothing to denoise, and super resolution draws for less
/// (the second camera never traces). Every traced effect rides on the
/// traced sun shadows: the ray tracer is made only with them
/// (`follow_ray_tracing`) and traces only on the frames that draw shadows
/// (`rt_now`), so shadows off (`shadow_resolution` 0) is nothing traced,
/// and super resolution draws with the setting kept. Checked at each
/// frame's settings: a change builds the pipelines again (`rr_compiled`).
/// Streamline is started first when it has not said yet whether it offers RR on
/// this device (`dlss::rr_probe`): a device without it never compiles
/// the guides' pipelines.
fn rr_wanted(device: &wgpu::Device, lost: &crate::device_lost::DeviceLost, external: bool, s: &RenderSettings) -> bool {
    let traced = crate::rt_shadows::traced(device, external, s.ray_tracing);
    let untraced = !(traced.shadows && s.shadow_resolution > 0);
    // (the window's: an external renderer traces nothing)
    if !external {
        RR_UNTRACED.store(untraced, std::sync::atomic::Ordering::Relaxed);
    }
    if !s.rr_guides() || untraced {
        return false;
    }
    crate::dlss::rr_probe(device, lost);
    crate::dlss::rr_ready_on(device)
}

/// Whether the soft shadows' pipelines and masks are kept: the option (or
/// `AURORA_SOFT_SHADOWS`) asks for them and the sun casts shadows. Without
/// sun shadows there is nothing to soften, and the masks take about 33 MB
/// each at 4K.
fn soft_wanted(s: &RenderSettings) -> bool {
    soft_path(s) && s.shadow_resolution > 0
}

/// The optional paths of common.wgsl the scene's pipelines are compiled
/// with ([`common_shader_for`]). A path a frame never takes still costs the
/// object shaders registers when it is compiled in: on an integrated GPU,
/// where they already spill, folding the ray tracer's and the sun shadows'
/// paths at Medium took the frame from 28.9 to 34.8 fps (Intel Arrow Lake,
/// 2026-12-03, TASKS.md "Integrated GPUs"). A change of any path builds the
/// pipelines again on their worker, as a change of MSAA samples does: the
/// frames keep the set of before until the new one is ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShaderPaths {
    /// The soft shadows' mask and the projectors' filter (`SOFT_PATH`,
    /// [`soft_path`]).
    pub soft: bool,
    /// What the ray tracer made (`TRACE_PATH`, [`traced_path`]).
    pub traced: bool,
    /// The sun's shadow maps, with the contact and projector shadows drawn
    /// only with them (`SHADOW_PATH`): the settings draw sun shadows
    /// (`shadow_resolution` above 0). The frame's own flag
    /// (`FrameParams::shadows`) comes from the same shadow quality.
    pub shadows: bool,
}

impl ShaderPaths {
    /// Every path compiled in: the source as it stands.
    #[cfg(test)]
    pub(crate) const ALL: ShaderPaths = ShaderPaths {
        soft: true,
        traced: true,
        shadows: true,
    };
    /// None of them.
    #[cfg(test)]
    pub(crate) const NONE: ShaderPaths = ShaderPaths {
        soft: false,
        traced: false,
        shadows: false,
    };

    /// The paths the frames of settings `s` take on this device.
    fn wanted(device: &wgpu::Device, external: bool, s: &RenderSettings) -> ShaderPaths {
        ShaderPaths {
            soft: soft_path(s),
            traced: traced_path(device, external, s),
            shadows: s.shadow_resolution > 0,
        }
    }
}

/// Whether the scene's pipelines carry the ray tracer's path for `s`: the
/// sun's shadows traced, on which every traced effect rides
/// (`follow_ray_tracing` makes the ray tracer only with them), and shadows
/// drawn (`rt_now` traces only then). Off, the shaders are compiled without
/// it: the traced bits of the frame (common.wgsl `traced_mode`,
/// `local_traced`, the sun's traced mask in `sun_shadow`) are never set then.
fn traced_path(device: &wgpu::Device, external: bool, s: &RenderSettings) -> bool {
    crate::rt_shadows::traced(device, external, s.ray_tracing).shadows && s.shadow_resolution > 0
}

const SOFT_PATH_ON: &str = "const SOFT_PATH: bool = true;";
const TRACE_PATH_ON: &str = "const TRACE_PATH: bool = true;";
const SHADOW_PATH_ON: &str = "const SHADOW_PATH: bool = true;";

/// The common shader with the optional `paths` compiled in, the others'
/// `const …_PATH` line set to `false`: their branches are folded away at
/// compile time.
pub(crate) fn common_shader_for(paths: ShaderPaths) -> std::borrow::Cow<'static, str> {
    let mut common = crate::common_shader_source();
    for (on, line, name) in [
        (paths.soft, SOFT_PATH_ON, "soft shadows'"),
        (paths.traced, TRACE_PATH_ON, "ray tracer's"),
        (paths.shadows, SHADOW_PATH_ON, "sun shadows'"),
    ] {
        if on {
            continue;
        }
        if !common.contains(line) {
            // (the tests fail on it; at run time the path is kept)
            log::warn!("common.wgsl has no `{line}` line: the {name} path stays compiled in");
            continue;
        }
        common = common.replace(line, &line.replace("true", "false")).into();
    }
    common
}

/// The scene's module (`Backend::make_pipelines`): common, object and env
/// without the stochastic transparency's passes, the debris (baked, a reload
/// does not read it again), and the selection's wires
/// where the device has the barycentrics.
pub(crate) fn scene_shader_source(features: wgpu::Features, paths: ShaderPaths) -> String {
    let src = format!(
        "{}\n{}\n{}\n{}",
        common_shader_for(paths),
        crate::oit_stochastic::without_st(&crate::object_shader_source(features)),
        crate::env_shader_source(features),
        include_str!("shaders/debris.wgsl")
    );
    let mut src = crate::blend_exact::scene_source(src, features);
    if features.contains(wgpu::Features::SHADER_BARYCENTRICS) {
        src.push_str(BARYCENTRIC_WIRE_SHADER);
    }
    // (the frame's switches as pipeline constants: pipeline_fold.rs)
    pipeline_fold::overridable(&src)
}

/// Rain prototype: the wetness memory's bookkeeping. The memory covers
/// a square around the camera ([`wet_extent_for`]), its corner snapped to
/// [`RAIN_WET_SNAP`] m (it moves only after the camera has; the update reads
/// the last one at the same places). `soak`: how wet a place new to it is
/// (it rises as the rain goes on, then dries); the ground is drawn wet
/// while that is above [`RAIN_WET_DRY`]. `level`: how much water is
/// standing about (the puddles' size and how soaked the ground looks). It
/// fills toward the rain's strength the longer it rains, and drains slowly
/// when the rain eases or stops, so turning the rain down does not shrink
/// the puddles at once.
#[derive(Default)]
struct RainWet {
    origin: Option<Vec2>,
    last: Option<Instant>,
    level: f32,
    soak: f32,
    /// How deep the snow lies in the open (0..1): it builds while it snows
    /// and melts after, the faster in rain (the memory's places new to it
    /// take it, as `soak`).
    snow: f32,
    /// What lies does not melt once the fall stops (ash: `RainLook::
    /// fall_melts` off); rain still washes it away.
    keeps: bool,
    uniform: [f32; 4],
    step: [f32; 4],
    snow_cover: [f32; 4],
}

/// Deep snow's grid (env.wgsl `vs_snow_mesh`, which takes it from the frame:
/// `snow_trail_step.zw`) at a weather quality and a reach set (m at High).
#[derive(Clone, Copy, Debug, PartialEq)]
struct DeepSnowMesh {
    /// Cells a side of each of its nested squares.
    cells: u32,
    /// How many squares, each twice as coarse as the one inside it, from
    /// the finest (`SNOW_MESH_FIRST`, 7.68 m across).
    levels: u32,
    /// How far it reaches from my avatar (m): this quality's share of the
    /// reach set.
    reach: f32,
}

/// Deep snow's base map's corner (m) around `centre` (my avatar): on the
/// map's own texels, 32 at a time, so that it shifts by whole texels.
fn snow_base_corner(centre: [f32; 2]) -> [f32; 2] {
    let step = crate::water_effects::SNOW_BASE_TEXEL * 32.0;
    let half = crate::water_effects::SNOW_BASE_TEXEL * crate::water_effects::SNOW_BASE_SIZE as f32 * 0.5;
    centre.map(|c| ((c - half) / step).round() * step)
}

/// The base map's texels deep snow reaches round `centre` (`reach` m, and
/// 2 m more for what its corners read on each side): x, y, width, height.
/// Only those are drawn (the whole map, 82 m a side, took 6 ms; deep snow
/// reaches 15 m by default).
fn snow_base_drawn_rect(centre: [f32; 2], corner: [f32; 2], reach: f32) -> [u32; 4] {
    let texel = crate::water_effects::SNOW_BASE_TEXEL;
    let size = crate::water_effects::SNOW_BASE_SIZE as f32;
    let half = (reach * SNOW_MESH_EDGE_END + 2.0) / texel;
    let lo = [0, 1].map(|k| ((centre[k] - corner[k]) / texel - half).floor().clamp(0.0, size));
    let hi = [0, 1].map(|k| ((centre[k] - corner[k]) / texel + half).ceil().clamp(0.0, size));
    [lo[0] as u32, lo[1] as u32, (hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32]
}

/// The finest square's side (m, env.wgsl `SNOW_MESH_FIRST`).
const SNOW_MESH_FIRST: f32 = 7.68;
/// Where deep snow has thinned to nothing toward its reach (a share of it,
/// env.wgsl `SNOW_MESH_EDGE_END`): no square has to reach past it.
const SNOW_MESH_EDGE_END: f32 = 0.98;

impl DeepSnowMesh {
    /// The grid at weather `quality` (0 Low, 1 Medium, 2 High) for a reach
    /// of `reach` m at High: Low and Medium keep less of it, and coarser
    /// cells, as before the reach could be set. As many squares as cover
    /// where the snow still shows, whichever cell the outermost is snapped
    /// to (its centre on twice its own cell: two cells of margin).
    fn new(quality: u32, reach: f32) -> Self {
        let (cells, share) = match quality {
            0 => (64u32, 10.0 / 15.0),
            1 => (96, 13.0 / 15.0),
            _ => (192, 1.0),
        };
        let reach = reach.clamp(1.0, 60.0) * share;
        let mut levels = 1u32;
        loop {
            let s = SNOW_MESH_FIRST / cells as f32 * (1u32 << (levels - 1)) as f32;
            let half = cells as f32 * 0.5 * s;
            if half - 2.0 * s >= reach * SNOW_MESH_EDGE_END || levels >= 8 {
                return Self { cells, levels, reach };
            }
            levels += 1;
        }
    }

    /// For the frame (`snow_trail_step.zw`): the reach, and the cells a
    /// side times 16 plus the levels (both exact in an f32).
    fn uniform(&self) -> [f32; 2] {
        [self.reach, (self.cells * 16 + self.levels) as f32]
    }

    /// The vertices of its draw: six a cell, every square whole (the
    /// cells another square covers, or past the reach, are dropped in the
    /// vertex stage).
    fn vertices(&self) -> u32 {
        self.levels * self.cells * self.cells * 6
    }
}

/// The wetness memory's square (m) for the weather drawn `reach` metres
/// away (`RainLook::memory_reach`): 128 m by default, 256 m or 512 m for
/// farther puddles or snow, always 4 texels a metre (512 to 2048 a side:
/// 8 to 128 MB for its two textures). Its square must reach as far as
/// what is drawn whichever way the camera looks: beyond it no puddle or
/// snow shows. Its centre is snapped to `RAIN_WET_SNAP` (`rain_wet_origin`),
/// so it reaches at least half its side less half a snap from the camera.
/// Past 252 m (the slider's last 4 m) the largest square ends just short,
/// within the last 2 % of the distance's fade, where nearly nothing shows.
fn wet_extent_for(reach: f32) -> f32 {
    [128.0, 256.0, 512.0]
        .into_iter()
        .find(|e| e * 0.5 - RAIN_WET_SNAP * 0.5 >= reach)
        .unwrap_or(512.0)
}

/// The memory's square (m) to keep: `wet_extent_for` while `busy` (rain or
/// snow falls, or the memory still holds some), the smallest while it is
/// empty, so that a far distance holds no video memory in clear weather.
fn wet_extent_wanted(reach: f32, busy: bool) -> f32 {
    if busy { wet_extent_for(reach) } else { wet_extent_for(0.0) }
}

/// The wetness memory's corner for the camera at `at`: its centre the
/// nearest multiple of `RAIN_WET_SNAP` (it moves only after the camera has),
/// so the camera is never more than half a snap off its centre.
fn rain_wet_origin(at: Vec2, extent: f32) -> Vec2 {
    (at / RAIN_WET_SNAP).round() * RAIN_WET_SNAP - Vec2::splat(extent * 0.5)
}
const RAIN_WET_TEXELS_PER_M: f32 = 4.0;
const RAIN_WET_SNAP: f32 = 8.0;
const RAIN_WET_DRY: f32 = 0.02;
/// How fast a place soaks while it rains (s, at full rain), and dries
/// after (s).
const RAIN_SOAK_SECS: f32 = 8.0;
const RAIN_DRY_SECS: f32 = 120.0;
/// How fast the standing water fills (s, at full rain) and drains (s).
const RAIN_FILL_SECS: f32 = 25.0;
const RAIN_DRAIN_SECS: f32 = 150.0;
/// How fast snow builds to a full cover (s, at full snow: a dusting in a
/// few minutes, white in about ten; as fs_rain_wet_update), and melts after
/// (s; in rain, faster).
const SNOW_FILL_SECS: f32 = 600.0;
const SNOW_MELT_SECS: f32 = 900.0;
const SNOW_RAIN_MELT_SECS: f32 = 120.0;

/// Snow footprints' bookkeeping: the trail map follows the camera, snapped
/// to a metre (the update reads the last one at the same places).
#[derive(Default)]
struct SnowTrail {
    origin: Option<Vec2>,
    last: Option<Instant>,
    uniform: [f32; 4],
    step: [f32; 4],
    /// The footprints' instances: the buffer, the generation it holds,
    /// how many.
    prints: Option<(wgpu::Buffer, u64, u32)>,
    /// What the map was last drawn from (the prints' generation, its corner
    /// and size, the shelter map it reads) and when (`redraw`).
    drawn: Option<SnowTrailDrawn>,
}

/// `SnowTrail::drawn`: the prints' generation, the map's corner and size,
/// the shelter map drawn, and when the map was drawn.
type SnowTrailDrawn = (u64, [f32; 3], Option<(Mat4, Instant)>, Instant);

/// How often the footprints' map is drawn again when nothing it is drawn
/// from changed (`SnowTrail::redraw`): for what changes slowly.
const SNOW_TRAIL_REDRAW: Duration = Duration::from_millis(500);

impl SnowTrail {
    /// One frame, `on` while footprints are kept (snow lying, the setting
    /// on). Off, the frame's `snow_trail` goes to zero (its size 0: no map,
    /// env.wgsl), so the shaders stop reading the map left from the last
    /// frame it was drawn (#4019: the trails stayed, frozen, with
    /// Footprints off, and wherever a teleport took me); on again, the map
    /// is drawn from the region's prints, as every frame.
    fn advance(&mut self, on: bool, snowing: f32, at: Vec2, fallen: f32, extent: f32) {
        if !on {
            self.origin = None;
            self.last = None;
            self.uniform = [0.0; 4];
            self.drawn = None;
            return;
        }
        let now = Instant::now();
        let mut dt = self.last.map_or(-1.0, |t| now.duration_since(t).as_secs_f32().min(1.0));
        // its corner snapped to 32 texels (an exact shift when it moves)
        let snap = extent / crate::water_effects::SNOW_TRAIL_SIZE as f32 * 32.0;
        let origin = ((at - Vec2::splat(extent * 0.5)) / snap).floor() * snap;
        // resized: started again (the old texels are another size)
        if self.uniform[2] != extent {
            dt = -1.0;
        }
        let prev = self.origin.unwrap_or(origin);
        self.uniform = [origin.x, origin.y, extent, fallen];
        self.step = [prev.x, prev.y, dt, snowing];
        self.origin = Some(origin);
        self.last = Some(now);
    }

    fn active(&self) -> bool {
        self.last.is_some()
    }

    /// Whether the map is drawn again this frame: when its prints, its
    /// square or the shelter map it reads changed (`generation`, `shelter`:
    /// what is drawn now), else every `SNOW_TRAIL_REDRAW` for what changes
    /// slowly (the snow fallen since each print, which fills it in over
    /// minutes; the memory a lying body sinks into). Drawn every frame, its
    /// prints' thousands of texels each and its 16 MB copy cost the same
    /// while everyone stood still.
    fn redraw(&mut self, generation: u64, shelter: Option<(Mat4, Instant)>) -> bool {
        let square = [self.uniform[0], self.uniform[1], self.uniform[2]];
        let due = self
            .drawn
            .is_none_or(|(g, s, sh, at)| (g, s, sh) != (generation, square, shelter) || at.elapsed() >= SNOW_TRAIL_REDRAW);
        if due {
            self.drawn = Some((generation, square, shelter, Instant::now()));
        }
        due
    }

    /// Every position moved by `by` (a border crossing): the map stays on
    /// the ground it covers.
    fn shift(&mut self, by: Vec2) {
        if let Some(o) = &mut self.origin {
            *o += by;
        }
    }
}

impl RainWet {
    fn active(&self) -> bool {
        // a fresh start (`step.z` -1: every cell new) is drawn even while
        // all is still dry: skipped, the next frame was no longer fresh and
        // read the old memory back (cleaned up in rain, the snow returned)
        (self.soak > RAIN_WET_DRY || self.level > RAIN_WET_DRY || self.snow > RAIN_WET_DRY || self.step[2] < 0.0) && self.last.is_some()
    }

    /// Every position moved by `by` (a border crossing): the memory stays
    /// on the ground it covers (left in place, it was read 256 m off).
    fn shift(&mut self, by: Vec2) {
        if let Some(o) = &mut self.origin {
            *o += by;
        }
    }

    /// Its texels start again (a new size of its square): every place is
    /// new to it, as wet and as snowed on as the open is now (`soak`, the
    /// standing water and the snow so far are kept, so the ground does
    /// not dry or melt at once).
    fn restart_texels(&mut self) {
        self.origin = None;
    }

    /// One frame of a rain of `rain` and a snow of `snow` with the camera at
    /// `at`; `ice`: puddles freeze in the snow.
    fn advance(&mut self, rain: f32, snow: f32, at: Vec2, ice: bool, deep: bool, extent: f32) {
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(1.0));
        let rain = rain.clamp(0.0, 1.0);
        // frozen: the standing water stays (no drain), as ice
        let frozen = ice && rain <= 0.0 && (snow > 0.0 || self.snow > 0.05);
        if frozen {
        } else if rain > self.level {
            self.level += (rain - self.level) * (1.0 - (-dt * (0.5 + rain) / RAIN_FILL_SECS).exp());
        } else {
            self.level += (rain - self.level) * (1.0 - (-dt / RAIN_DRAIN_SECS).exp());
        }
        if rain > 0.0 {
            self.level = self.level.max(1e-3);
            self.soak += (1.0 - self.soak) * (1.0 - (-dt * (0.5 + rain) / RAIN_SOAK_SECS).exp());
            self.soak = self.soak.max(1e-3);
        } else if !frozen {
            self.soak *= (-dt / RAIN_DRY_SECS).exp();
        }
        let snow = snow.clamp(0.0, 1.0);
        // (AURORA_SNOW_LYING reaches it as `RainLook::snow_lying`, the floor
        // set before this step: the app reads it, and drops it with "Snow
        // settles" off)
        if snow > 0.0 {
            self.snow += (1.0 - self.snow) * (1.0 - (-dt * snow / SNOW_FILL_SECS).exp());
            self.snow = self.snow.max(1e-3);
        } else if rain > 0.0 || !self.keeps {
            let melt = if rain > 0.0 { SNOW_RAIN_MELT_SECS } else { SNOW_MELT_SECS };
            self.snow *= (-dt / melt).exp();
        }
        let was = self.origin;
        let active = rain > 0.0 || snow > 0.0 || self.soak > RAIN_WET_DRY || self.level > RAIN_WET_DRY || self.snow > RAIN_WET_DRY;
        if !active {
            *self = RainWet::default();
            return;
        }
        let origin = rain_wet_origin(at, extent);
        self.origin = Some(origin);
        let fresh = was.is_none() || self.last.is_none();
        let prev = was.unwrap_or(origin);
        self.uniform = [origin.x, origin.y, extent, self.level];
        self.step = [prev.x, prev.y, if fresh { -1.0 } else { dt }, self.soak];
        // z: 1 while rain melts the snow, + 2 while puddles may freeze, + 4
        // deep snow (parallax)
        let flags = if rain > 0.0 { 1.0 } else { 0.0 } + if ice { 2.0 } else { 0.0 } + if deep { 4.0 } else { 0.0 };
        self.snow_cover = [snow, self.snow, flags, 0.0];
        self.last = Some(now);
    }
}

impl Backend {
    /// Rain prototype: the shelter map is drawn while it rains, and after,
    /// while the ground is still wet (the wetness memory fills in places new
    /// to it, where the camera goes, from it); with the shadows off too,
    /// alone in the atlas (low settings keep the rain out of the houses).
    /// Nothing of it while the 3D drawing is paused (`scene_paused`).
    fn rain_shelter(&self, f: &FrameParams) -> bool {
        !f.scene_paused
            && (rain_drops(f.rain, f.rain_look.quality) > 0
                || !f.cutout && (self.rain_wet.active() || self.fog_shelter || f.debris.is_some()))
    }

    /// How many of the frame's first lights have their projector shadows
    /// traced this frame (common.wgsl `projector_at`, `PROJECTORS_TRACED`):
    /// their shadow maps are not drawn. The faces the traced pass does not
    /// see read the maps: without them a blended face takes such a
    /// projector unshadowed, as the Legacy Viewer's (alphaF.glsl
    /// `calcPointLightOrSpotLight`, only spotLightF.glsl reads the maps),
    /// and so do the reflections. 0 while the lights are not traced.
    fn traced_projectors(&self) -> usize {
        let tuning = self.settings.rt_tuning;
        let traced = self.rt_now
            && tuning.projectors
            && self.rt.as_ref().is_some_and(|r| r.traces_lights())
            && self.targets.rt.as_ref().is_some_and(|t| t.lights.is_some());
        if traced { crate::rt_shadows::traced_count(tuning) } else { 0 }
    }

    /// The projector map the shelter is drawn into this frame, if it is,
    /// and its view-projection.
    fn rain_shelter_map(&self, f: &FrameParams) -> Option<(usize, Mat4)> {
        self.rain_shelter(f).then(|| (self.shelter_slot, self.shelter_matrix()))
    }

    /// The shelter map's view-projection this frame: around where it was
    /// last centred (`follow_shelter`), on its own texels (`shadow_size / 2`
    /// a side, as the projectors' maps). Every view of the frame reads it
    /// (reflections, probe faces), as the one map drawn.
    fn shelter_matrix(&self) -> Mat4 {
        rain_shelter_matrix(self.shelter_centre.unwrap_or(Vec3::ZERO), self.shadow_size / 2)
    }

    /// The shelter map follows the camera once it has gone a metre from
    /// where the map was centred (in any direction, height too), as it did
    /// when it was snapped to whole metres: with the shadows off it is drawn
    /// again only then (or after `SHELTER_REFRESH`). Snapped to its own
    /// texels it would move, and be drawn again, every few centimetres.
    fn follow_shelter(&mut self, camera: Vec3) {
        if let Some(c) = shelter_centre_after(self.shelter_centre, camera) {
            self.shelter_centre = Some(c);
        }
    }

    /// A border crossing (`Renderer::shift_world`, `by` m): what this
    /// renderer keeps in world positions moves with every position, once.
    fn shift_weather(&mut self, by: [f32; 2]) {
        if by == [0.0; 2] {
            return;
        }
        let by = Vec2::from(by);
        self.rain_wet.shift(by);
        self.snow_trail.shift(by);
        // (the debris is in world positions: it starts afresh, its pool and
        // pipelines kept)
        if let Some(debris) = &mut self.debris {
            debris.reset();
        }
        // (the fog's history is of the old positions: it starts afresh)
        if let Some(fog) = &mut self.fog {
            fog.skipped();
        }
        if let Some(c) = &mut self.shelter_centre {
            *c += by.extend(0.0);
        }
    }
}

impl Backend {
    /// Aurora Weather's debris this frame (debris.rs): made while it is on
    /// (again at another quality, the pool's size), gone when off, and its
    /// step; it moves (in the frame, after the shadows) while the shelter
    /// map it reads is drawn. Not in a cut-out photo.
    fn prepare_debris(&mut self, f: &FrameParams) {
        let Some(look) = f.debris.filter(|_| !f.cutout) else {
            self.debris = None;
            self.debris_last = None;
            return;
        };
        let pool = crate::debris::pool_size(look.quality);
        if self.debris.as_ref().is_some_and(|d| d.pool() != pool) {
            self.debris = None;
        }
        if self.debris.is_none() {
            self.debris = extra(&mut self.oom, &self.device, self.lost.get(), "debris", |d| {
                crate::debris::Debris::new(d, look.quality)
            });
        }
        let now = Instant::now();
        self.debris_dt = self.debris_last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        self.debris_last = Some(now);
    }

    /// Aurora Weather's fog this frame (fog.rs): made while it is on, its
    /// volume's textures while its tier has one (the frame groups bound to
    /// them again when they change). The height fog's terms of every view
    /// are kept for `frame_uniforms`. Under the water, and in a cut-out
    /// photo, none is drawn: the water's fog alone.
    fn prepare_fog(&mut self, f: &FrameParams, ground: &FogGround, camera_water_level: f32) {
        self.fog_shelter = f.fog.is_some();
        let Some(look) = f.fog.filter(|_| !f.cutout && f.camera_pos.z >= camera_water_level) else {
            self.fog_terms = None;
            self.fog_volume_now = false;
            self.fog_shelter = false;
            // off: everything goes, the frame groups lose its textures
            if f.fog.is_none() && self.fog.take().is_some() {
                self.remake_frame_groups();
            }
            return;
        };
        let made = self.fog.is_none();
        if made {
            // (its noise is made on a thread of its own the first time:
            // until it is ready, none, as below)
            if let Some(noise) = crate::fog::noise_ready() {
                let queue = &self.queue;
                self.fog = extra(&mut self.oom, &self.device, self.lost.get(), "fog", |d| {
                    crate::fog::Fog::new(d, queue, noise)
                });
            }
        }
        self.fog_volume_now = false;
        let Some(fog) = &mut self.fog else {
            // (refused or not ready yet: none at all rather than a fogged
            // ground under a clear sky)
            self.fog_terms = None;
            self.fog_shelter = false;
            return;
        };
        let level = crate::fog::ground_level_at(ground, f.camera_pos.truncate()).unwrap_or(f.water_height);
        self.fog_terms = Some((look, level));
        fog.upload_ground(&self.queue, ground);
        let changed = if look.tier == FogTier::Height {
            fog.release_targets()
        } else if !self.oom.extras_ready(Instant::now()) {
            false
        } else {
            let (made, refused) = crate::gpu_alloc::scoped(&self.device, || fog.ensure_targets(&self.device, look.quality));
            if first_use(&mut self.oom, "fog volume", false, refused && !self.lost.get()) {
                // refused: the height fog until it can be made
                fog.release_targets();
                true
            } else {
                made
            }
        };
        self.fog_volume_now = fog.volume().is_some();
        // (before the uniforms: the scene reads the flow grid where it is now)
        if self.fog_volume_now && !f.cutout {
            fog.place_flow(f.camera_pos);
        }
        // the shelter map for the fog drawn, the height fog's too (it keeps
        // the rooms clear)
        self.fog_shelter = true;
        // (made this frame: the frame groups take its ground)
        if changed || made {
            self.remake_frame_groups();
        }
    }

    /// The northern lights' sky map (aurora_map.rs): made while they show,
    /// gone a while after them (the frame groups read black without it); refused by
    /// the memory, the sky goes without.
    fn prepare_aurora(&mut self, f: &FrameParams) {
        if !crate::aurora_map::wanted(f.rain_look.aurora, f.sky.sun_dir) {
            self.aurora_idle = self.aurora_idle.saturating_add(1);
            if self.aurora_idle > crate::aurora_map::KEPT_FRAMES && self.aurora_map.take().is_some() {
                self.remake_frame_groups();
            }
            return;
        }
        self.aurora_idle = 0;
        let quality = f.rain_look.quality.min(2);
        if self.aurora_map.as_ref().is_some_and(|m| m.ready(quality)) {
            return;
        }
        let old = self.aurora_map.take();
        let had = old.is_some();
        // the pipelines first, made by a thread: no lights until they are
        // there (again after a refusal, once the memory allows)
        let mut pipelines = None;
        if !had && self.oom.extras_ready(Instant::now()) {
            use std::sync::mpsc::TryRecvError;
            let making = self
                .aurora_making
                .get_or_insert_with(|| crate::aurora_map::Pipelines::start(&self.device));
            match making.try_recv() {
                Ok(made) => {
                    self.aurora_making = None;
                    if made.is_none() && !self.lost.get() {
                        first_use(&mut self.oom, "northern lights", false, true);
                    }
                    pipelines = made;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.aurora_making = None;
                    first_use(&mut self.oom, "northern lights", false, true);
                }
            }
        }
        if had || pipelines.is_some() {
            self.aurora_map = extra(&mut self.oom, &self.device, self.lost.get(), "northern lights", |d| {
                let mut map = match (old, pipelines) {
                    (Some(map), _) => map,
                    (None, Some(p)) => crate::aurora_map::AuroraMap::new(d, p),
                    (None, None) => return None,
                };
                map.ensure(d, quality);
                Some(map)
            })
            .flatten();
        }
        if had || self.aurora_map.is_some() {
            self.remake_frame_groups();
        }
    }
}

/// How far the camera goes from the shelter map's centre before the map
/// follows it (m).
const SHELTER_FOLLOW: f32 = 1.0;

/// The shelter map's new centre for the camera at `camera`, if it moves
/// (`Backend::follow_shelter`): none yet, or the camera a metre or more away.
fn shelter_centre_after(centre: Option<Vec3>, camera: Vec3) -> Option<Vec3> {
    match centre {
        Some(c) if (camera - c).abs().max_element() < SHELTER_FOLLOW => None,
        _ => Some(camera),
    }
}

/// Rain prototype: the drops drawn for a rain of `rain` (0..1); 1, a
/// downpour, is 45,000 drops at the High weather quality.
fn rain_drops(rain: f32, quality: u32) -> u32 {
    (rain.clamp(0.0, 1.0) * 45_000.0 * rain_share(quality)) as u32
}

/// Rain prototype: the share of the drops and splashes drawn at a weather
/// quality (0 low, 1 medium, 2 high).
fn rain_share(quality: u32) -> f32 {
    match quality {
        0 => 0.45,
        1 => 0.7,
        _ => 1.0,
    }
}

/// Rain prototype: `AURORA_RAIN_DEBUG=1`, the wet pass showing the wetness
/// memory; `=snow`, why the snow lies or not (env.wgsl `snow_debug_color`);
/// `=deep`, deep snow tinted (`fs_snow_mesh`).
fn rain_constants() -> &'static [(&'static str, f64)] {
    static CONSTANTS: std::sync::OnceLock<[(&'static str, f64); 1]> = std::sync::OnceLock::new();
    CONSTANTS.get_or_init(|| {
        let debug = match std::env::var("AURORA_RAIN_DEBUG").as_deref() {
            Ok("1") => 1.0,
            Ok("snow") => 2.0,
            Ok("deep") => 3.0,
            _ => 0.0,
        };
        [("rain_debug", debug)]
    })
}

fn make_pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, d: PipeDesc) -> wgpu::RenderPipeline {
    make_pipeline_folded(device, module, None, layout, d, &[])
}

/// [`make_pipeline`], with `fold` added to the constants of the fragment
/// stage alone (pipeline_fold.rs): the vertex stage is compiled as the
/// generic pipeline's, so that the positions and the depths of the two are
/// the same. `fragment`: the module of the fragment stage where it is not
/// `module`, the one made without the code `fold` turns off
/// (`shader_prune::folded_module`).
fn make_pipeline_folded(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    fragment: Option<&wgpu::ShaderModule>,
    layout: &wgpu::PipelineLayout,
    d: PipeDesc,
    fold: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    let mesh_bufs = [Some(vertex_layout()), Some(skin_layout())];
    let part_bufs = [Some(particle_layout())];
    let sprite_bufs = [Some(sprite_layout())];
    let print_bufs = [Some(print_layout())];
    let debris_bufs = [Some(debris_layout())];
    let mut targets = Vec::new();
    if let Some(f) = d.format {
        targets.push(Some(wgpu::ColorTargetState {
            format: f,
            blend: d.blend,
            write_mask: d.write_mask,
        }));
    }
    if let Some(format) = d.gbuf {
        targets.push(Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }));
        if d.albedo {
            targets.push(Some(wgpu::ColorTargetState {
                format: ALBEDO_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }));
        }
    }
    if let Some((blend, write_mask)) = d.range {
        targets.push(Some(wgpu::ColorTargetState {
            format: crate::blend_exact::range_format(device.features()),
            blend,
            write_mask,
        }));
    }
    let options = wgpu::PipelineCompilationOptions {
        constants: d.constants,
        ..Default::default()
    };
    let fragment_constants: Vec<(&str, f64)> = d.constants.iter().chain(fold).copied().collect();
    let fragment_options = wgpu::PipelineCompilationOptions {
        constants: &fragment_constants,
        ..Default::default()
    };
    device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some(d.label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(d.vs),
            compilation_options: options,
            buffers: match d.vb {
                Vb::None => &[],
                Vb::Mesh => &mesh_bufs,
                Vb::Particle => &part_bufs,
                Vb::Sprite => &sprite_bufs,
                Vb::Print => &print_bufs,
                Vb::Debris => &debris_bufs,
            },
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: d.cull,
            unclipped_depth: d.unclipped_depth,
            polygon_mode: if d.polygon_line {
                wgpu::PolygonMode::Line
            } else {
                wgpu::PolygonMode::Fill
            },
            conservative: false,
        },
        depth_stencil: d.depth_format.map(|f| wgpu::DepthStencilState {
            format: f,
            depth_write_enabled: Some(d.depth_write),
            depth_compare: Some(d.depth_compare),
            stencil: wgpu::StencilState::default(),
            bias: d.depth_bias,
        }),
        multisample: wgpu::MultisampleState {
            count: d.samples,
            mask: !0,
            alpha_to_coverage_enabled: d.a2c,
        },
        fragment: d.fs.map(|fs| wgpu::FragmentState {
            module: fragment.unwrap_or(module),
            entry_point: Some(fs),
            compilation_options: fragment_options,
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn premultiplied() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn tex_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn tex(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(v),
    }
}

fn float_tex(binding: u32) -> wgpu::BindGroupLayoutEntry {
    tex_entry(binding, wgpu::TextureSampleType::Float { filterable: true })
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Shadows do not bind the scene frame group. Their paintmap sampler lives
/// with the light's parameters, so alpha terrain can use the same mixer.
pub(crate) fn shadow_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shadow params"),
        entries: &[
            uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

pub(crate) fn shadow_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("shadow vp"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// The outcome of a target made on first use (`refused`: the memory refused
/// it, or `AURORA_GPU_OOM_FIRST_USE`), said in the log the first time: a
/// required one stops the world as the render targets do, an extra is left
/// out for a while (`gpu_alloc::Refusals`). Returns whether it was refused.
/// A free function: the frame's encoding holds borrows of other fields.
fn first_use(oom: &mut crate::gpu_alloc::Refusals, what: &str, required: bool, refused: bool) -> bool {
    let refused = refused || crate::gpu_alloc::first_use_refused();
    let now = Instant::now();
    if required {
        if oom.first_use(refused, now) {
            log::warn!("{what}: out of video memory, the interface alone until it can be made");
        }
    } else if oom.extra(refused, now) {
        log::warn!("{what}: out of video memory, drawn without it for now");
    }
    refused
}

/// An extra made on first use with `make`, checked: `None` while refused
/// or waiting.
fn extra<T>(
    oom: &mut crate::gpu_alloc::Refusals,
    device: &wgpu::Device,
    lost: bool,
    what: &str,
    make: impl FnOnce(&wgpu::Device) -> T,
) -> Option<T> {
    if !oom.extras_ready(Instant::now()) {
        return None;
    }
    let (made, refused) = crate::gpu_alloc::scoped(device, || make(device));
    // (a lost device's refusals are the device-loss path's, `lost`)
    (!first_use(oom, what, false, refused && !lost)).then_some(made)
}

/// Whether the volumetric clouds are asked for this frame: over the sky of
/// the main view when it is drawn (not hidden by the debug filter), not
/// under the water (the sky is seen through its fog), nor in a cut-out
/// photo (no sky).
fn clouds_wanted(cutout: bool, hide_sky: bool, camera_z: f32, water_level: Option<f32>) -> bool {
    !cutout && !hide_sky && water_level.is_none_or(|height| camera_z >= height)
}

/// The clouds' size-bound targets for `size` (and a still's) are made,
/// checked: false while refused or waiting (the frame draws the Legacy
/// layer, like `dof_targets`).
fn cloud_targets(
    oom: &mut crate::gpu_alloc::Refusals,
    clouds: &mut crate::clouds::Clouds,
    device: &wgpu::Device,
    size: (u32, u32),
    still: bool,
    lost: bool,
) -> bool {
    if clouds.has_targets(size, still) {
        return true;
    }
    if !oom.extras_ready(Instant::now()) {
        return false;
    }
    let (_, refused) = crate::gpu_alloc::scoped(device, || clouds.ensure_targets(device, size, still));
    if first_use(oom, "volumetric clouds", false, refused && !lost) {
        clouds.release_targets();
        return false;
    }
    true
}

/// Whether the frame draws its motion blur: asked for, and not on a photo
/// nor an offline film's frame (drawn at their own size, a frame apart
/// from the last one the window drew), nor on a cut-out frame, whose empty
/// background keeps its coverage.
fn motion_blur_wanted(f: &FrameParams, snapshot: bool) -> bool {
    f.motion_blur.is_some_and(|m| m.scale > 0.0) && !snapshot && !f.cutout
}

/// The motion blur's targets for `size` are made, checked: false while
/// refused or waiting (the frame goes without the effect).
fn motion_blur_targets(
    oom: &mut crate::gpu_alloc::Refusals,
    blur: &mut Option<crate::motion_blur::MotionBlurPass>,
    device: &wgpu::Device,
    post: &crate::dof::PostInputs,
    size: (u32, u32),
    lost: bool,
) -> bool {
    let b = blur.get_or_insert_with(|| crate::motion_blur::MotionBlurPass::new(device, HDR_FORMAT));
    if b.has_targets(size) {
        return true;
    }
    if !oom.extras_ready(Instant::now()) {
        return false;
    }
    let (_, refused) = crate::gpu_alloc::scoped(device, || b.ensure_targets(device, size, HDR_FORMAT, post));
    if first_use(oom, "motion blur", false, refused && !lost) {
        b.release();
        return false;
    }
    true
}

/// Frames without a film frame after which the shutter's sum is let go.
const SHUTTER_KEPT_FRAMES: u32 = 600;

/// The shutter's sum for `size` is made, checked: false while refused or
/// waiting (the frame is its last sub-frame alone).
fn shutter_target(
    oom: &mut crate::gpu_alloc::Refusals,
    accum: &mut Option<crate::shutter::ShutterAccum>,
    device: &wgpu::Device,
    size: (u32, u32),
    lost: bool,
) -> bool {
    let a = accum.get_or_insert_with(|| crate::shutter::ShutterAccum::new(device));
    if a.has_target(size) {
        return true;
    }
    if !oom.extras_ready(Instant::now()) {
        return false;
    }
    let (_, refused) = crate::gpu_alloc::scoped(device, || a.ensure_target(device, size));
    if first_use(oom, "shutter", false, refused && !lost) {
        a.release();
        return false;
    }
    true
}

/// The depth of field's targets for `size` are made, checked: false while
/// refused or waiting (the frame goes without the effect).
fn dof_targets(
    oom: &mut crate::gpu_alloc::Refusals,
    dof: &mut Option<crate::dof::Dof>,
    device: &wgpu::Device,
    post: &crate::dof::PostInputs,
    size: (u32, u32),
    lost: bool,
) -> bool {
    let d = dof.get_or_insert_with(|| crate::dof::Dof::new(device, HDR_FORMAT));
    if d.has_targets(size) {
        return true;
    }
    if !oom.extras_ready(Instant::now()) {
        return false;
    }
    let (_, refused) = crate::gpu_alloc::scoped(device, || d.ensure_targets(device, size, HDR_FORMAT, post));
    if first_use(oom, "depth of field", false, refused && !lost) {
        d.release();
        return false;
    }
    true
}

/// The sun shafts' targets for `size` (sun_shafts.rs), made on first use
/// and checked as the depth of field's: refused by a full video memory, the
/// frame goes without them.
fn shafts_targets(
    oom: &mut crate::gpu_alloc::Refusals,
    shafts: &mut Option<crate::sun_shafts::SunShafts>,
    device: &wgpu::Device,
    post: &crate::dof::PostInputs,
    size: (u32, u32),
    lost: bool,
) -> bool {
    let s = shafts.get_or_insert_with(|| crate::sun_shafts::SunShafts::new(device, post.layout, HDR_FORMAT));
    if s.has_targets(size) {
        return true;
    }
    if !oom.extras_ready(Instant::now()) {
        return false;
    }
    let (_, refused) = crate::gpu_alloc::scoped(device, || s.ensure_targets(device, size, HDR_FORMAT, post));
    if first_use(oom, "sun shafts", false, refused && !lost) {
        s.release();
        return false;
    }
    true
}

pub(crate) fn make_view(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let v = t.create_view(&wgpu::TextureViewDescriptor::default());
    (t, v)
}

/// Reflection of points about the plane dot(n, p) + d = 0.
fn reflection_matrix(n: Vec3, d: f32) -> Mat4 {
    let n = n.normalize_or(Vec3::Z);
    Mat4::from_cols(
        Vec4::new(1.0 - 2.0 * n.x * n.x, -2.0 * n.x * n.y, -2.0 * n.x * n.z, 0.0),
        Vec4::new(-2.0 * n.x * n.y, 1.0 - 2.0 * n.y * n.y, -2.0 * n.y * n.z, 0.0),
        Vec4::new(-2.0 * n.x * n.z, -2.0 * n.y * n.z, 1.0 - 2.0 * n.z * n.z, 0.0),
        Vec4::new(-2.0 * d * n.x, -2.0 * d * n.y, -2.0 * d * n.z, 1.0),
    )
}

/// Impostors (LLVOAvatar impostor rendering): pictures of far avatars in an
/// atlas, drawn as cards in the scene.
struct Impostors {
    layout: wgpu::BindGroupLayout,
    atlas: wgpu::Texture,
    pages: u32,
    sprite_capacity: usize,
    bind_group: wgpu::BindGroup,
    scratch: wgpu::Texture,
    scratch_view: wgpu::TextureView,
    depth: wgpu::TextureView,
    sprites: wgpu::Buffer,
    capture_opaque: wgpu::RenderPipeline,
    capture_blend: wgpu::RenderPipeline,
    sprite: wgpu::RenderPipeline,
    /// The cards' depth alone, single sample (contact shadows, TAA).
    sprite_depth: wgpu::RenderPipeline,
    /// No motion where the cards are drawn, into Ray Reconstruction's copy
    /// of the motion (`RrInputs`); made with its guides' pipelines.
    sprite_still: Option<wgpu::RenderPipeline>,
}

/// The impostors' capture (opaque, blended) and card (colour, depth alone,
/// still) pipelines.
type ImpostorPipelines = (
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
    Option<wgpu::RenderPipeline>,
);

/// The pipelines that depend on the MSAA samples, SSR and the G-buffer's
/// format, compiled on a worker thread when one of them changes (#1722,
/// #1746). Built on the render
/// thread, the whole set stopped the frames for as long as the driver took:
/// 9 s on amdvlk, 36 s on an Intel Arc, reported as a GPU stall. The frames keep their samples and SSR meanwhile, and take the
/// new ones with their targets on the frame the set arrives.
struct PipelineBuild {
    samples: u32,
    /// The G-buffer's format, none without it (`gbuf_drawn`).
    gbuf: Option<wgpu::TextureFormat>,
    /// With Ray Reconstruction's base colour target.
    albedo: bool,
    /// Compiled with these optional paths ([`ShaderPaths`]).
    paths: ShaderPaths,
    /// The set's name in the pipeline cache, and whether the cache held it
    /// when the worker started (`pipeline_cache::set_known`).
    set: u64,
    cached: bool,
    /// Asked by a change of the settings, which the interface says
    /// (`RenderStats::shader_work`): not the start's own set, made behind
    /// the loading screen when the settings are applied for the first time.
    noticed: bool,
    started: std::time::Instant,
    done: std::sync::mpsc::Receiver<(Pipelines, ImpostorPipelines)>,
}

/// A shader reload compiling on a worker thread (shader_reload.rs), for
/// the samples, G-buffer and soft shadows the scene drew with when it started.
struct ReloadBuild {
    generation: u64,
    samples: u32,
    /// The G-buffer's format, Ray Reconstruction's base colour and the
    /// optional shader paths, as in [`PipelineBuild`].
    gbuf: Option<wgpu::TextureFormat>,
    albedo: bool,
    paths: ShaderPaths,
    /// The water textures its water shaders bind.
    water: crate::water_effects::WaterBindings,
    started: std::time::Instant,
    done: std::sync::mpsc::Receiver<Result<Reloaded, crate::shader_reload::Failure>>,
}

/// What a shader reload made.
struct Reloaded {
    scene: Pipelines,
    impostors: ImpostorPipelines,
    water: crate::water_effects::WaterShaders,
    /// The stochastic transparency's, for the samples it had.
    stochastic: Option<crate::oit_stochastic::Pipes>,
    changed: Vec<&'static str>,
}

/// What a worker thread made for ray tracing: the ray tracer, or the parts
/// of it an effect turned on later needs.
enum RtMade {
    Tracer(Box<crate::rt_shadows::RtShadows>),
    Parts(Box<crate::rt_shadows::Parts>),
}

/// The ray tracer being made on a worker thread
/// (`Backend::follow_ray_tracing`). Its compute pipelines are the driver's
/// to compile, like the scene's ([`PipelineBuild`]): made on the render
/// thread when Preferences turned ray tracing on, they held the picture.
/// The frames keep the shadow maps and the screen-space effects meanwhile.
struct RtBuild {
    /// As [`PipelineBuild`]'s.
    set: u64,
    cached: bool,
    noticed: bool,
    started: std::time::Instant,
    done: std::sync::mpsc::Receiver<RtMade>,
}

impl Impostors {
    fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        records_layout: &wgpu::BindGroupLayout,
        tex_layout: &wgpu::BindGroupLayout,
        samples: u32,
        gbuf: Option<wgpu::TextureFormat>,
        albedo: bool,
        paths: ShaderPaths,
    ) -> Impostors {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("impostor atlas"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let atlas = Self::make_atlas(device, 1);
        let bind_group = Self::bind_atlas(device, &layout, &atlas);
        let tile = wgpu::Extent3d {
            width: IMPOSTOR_TILE,
            height: IMPOSTOR_TILE,
            depth_or_array_layers: 1,
        };
        let scratch = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("impostor capture"),
            size: tile,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let scratch_view = scratch.create_view(&Default::default());
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("impostor capture depth"),
                size: tile,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let sprites = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("impostor cards"),
            size: IMPOSTOR_TILES as u64 * std::mem::size_of::<ImpostorSprite>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (capture_opaque, capture_blend, sprite, sprite_depth, sprite_still) = Self::make_pipelines(
            device,
            &layout,
            frame_layout,
            records_layout,
            tex_layout,
            samples,
            gbuf,
            albedo,
            paths,
        );
        Impostors {
            layout,
            atlas,
            pages: 1,
            sprite_capacity: IMPOSTOR_TILES as usize,
            bind_group,
            scratch,
            scratch_view,
            depth,
            sprites,
            capture_opaque,
            capture_blend,
            sprite,
            sprite_depth,
            sprite_still,
        }
    }

    fn make_atlas(device: &wgpu::Device, pages: u32) -> wgpu::Texture {
        let size = IMPOSTOR_TILE * IMPOSTOR_TILES_PER_ROW;
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("impostor atlas"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: pages,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    fn bind_atlas(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, atlas: &wgpu::Texture) -> wgpu::BindGroup {
        let view = atlas.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("impostor"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor atlas"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        })
    }

    /// Add pages only for allocated pictures, at most 128 MiB. Return the
    /// old image for a GPU copy before any pass samples the enlarged cache.
    fn prepare(&mut self, device: &wgpu::Device, lists: &DrawLists) -> Option<wgpu::Texture> {
        let tiles = lists
            .impostor_sprites
            .iter()
            .filter(|s| s.tile & IMPOSTOR_PENDING == 0)
            .map(|s| s.tile & !IMPOSTOR_FULLBRIGHT)
            .chain(lists.impostor_captures.iter().map(|c| c.tile))
            .max()
            .map_or(0, |tile| tile + 1);
        let pages = tiles
            .div_ceil(IMPOSTOR_TILES)
            .next_power_of_two()
            .clamp(1, IMPOSTOR_MAX_TILES / IMPOSTOR_TILES);
        let old = if pages > self.pages {
            let atlas = Self::make_atlas(device, pages);
            self.bind_group = Self::bind_atlas(device, &self.layout, &atlas);
            self.pages = pages;
            Some(std::mem::replace(&mut self.atlas, atlas))
        } else {
            None
        };
        if lists.impostor_sprites.len() > self.sprite_capacity {
            self.sprite_capacity = lists.impostor_sprites.len().next_power_of_two();
            self.sprites = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("impostor cards"),
                size: self.sprite_capacity as u64 * std::mem::size_of::<ImpostorSprite>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        old
    }

    fn set_pipelines(&mut self, p: ImpostorPipelines) {
        (
            self.capture_opaque,
            self.capture_blend,
            self.sprite,
            self.sprite_depth,
            self.sprite_still,
        ) = p;
    }

    /// The pictures are drawn with the scene's own shaders.
    /// `paths`: the optional paths compiled in (`common_shader_for`).
    fn shader_source(features: wgpu::Features, paths: ShaderPaths) -> String {
        format!(
            "{}\n{}\n{}",
            common_shader_for(paths),
            crate::object_shader_source(features),
            crate::env_shader_source(features)
        )
    }

    fn make_pipelines(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        frame_layout: &wgpu::BindGroupLayout,
        records_layout: &wgpu::BindGroupLayout,
        tex_layout: &wgpu::BindGroupLayout,
        samples: u32,
        gbuf: Option<wgpu::TextureFormat>,
        albedo: bool,
        paths: ShaderPaths,
    ) -> ImpostorPipelines {
        let module = crate::shader_prune::create_shader_module(device, "impostors", &Self::shader_source(device.features(), paths));
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("impostors"),
            bind_group_layouts: &[Some(frame_layout), Some(records_layout), Some(tex_layout), Some(layout)],
            immediate_size: 0,
        });
        // the pictures do not read the atlas they are copied into
        let capture_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("impostor capture"),
            bind_group_layouts: &[Some(frame_layout), Some(records_layout), Some(tex_layout)],
            immediate_size: 0,
        });
        let desc = |label: &'static str, vs: &'static str, fs: &'static str, vb: Vb, samples: u32, gbuf| PipeDesc {
            label,
            vs,
            fs: Some(fs),
            vb,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            a2c: false,
            samples,
            format: Some(HDR_FORMAT),
            gbuf,
            albedo: gbuf.is_some() && albedo,
            range: None,
            depth_format: Some(DEPTH_FORMAT),
            depth_bias: Default::default(),
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        // pictures: alpha 1 where the avatar covers the tile
        let capture_opaque = make_pipeline(
            device,
            &module,
            &capture_pl,
            desc("impostor capture", "vs_main", "fs_impostor_capture", Vb::Mesh, 1, None),
        );
        let capture_blend = make_pipeline(
            device,
            &module,
            &capture_pl,
            desc("impostor capture blend", "vs_main", "fs_impostor_capture_blend", Vb::Mesh, 1, None),
        );
        // cards in scene pass A (its sample count and SSR G-buffer); the scene
        // alpha holds the glow: color only
        let sprite = make_pipeline(
            device,
            &module,
            &pl,
            PipeDesc {
                write_mask: wgpu::ColorWrites::COLOR,
                ..desc(
                    "impostor cards",
                    "vs_impostor",
                    if gbuf.is_some() { "fs_impostor_g" } else { "fs_impostor" },
                    Vb::Sprite,
                    samples,
                    gbuf,
                )
            },
        );
        // their depth alone for the contact shadows and TAA (single sample,
        // no color)
        let sprite_depth = make_pipeline(
            device,
            &module,
            &pl,
            PipeDesc {
                format: None,
                depth_compare: wgpu::CompareFunction::Greater,
                ..desc("impostor cards depth", "vs_impostor", "fs_impostor_depth", Vb::Sprite, 1, None)
            },
        );
        // no motion of their own, into Ray Reconstruction's copy of the
        // motion, where a card is nearer than the prepass's depth (tested,
        // not written); the normal cleared too, so the motion input takes
        // those pixels for ones the prepass left (dlss_motion.wgsl)
        let sprite_still = albedo.then(|| {
            make_pipeline(
                device,
                &module,
                &pl,
                PipeDesc {
                    format: Some(crate::gtao::NORMAL_FORMAT),
                    write_mask: wgpu::ColorWrites::ALL,
                    depth_write: false,
                    ..desc("impostor cards still", "vs_impostor", "fs_impostor_still", Vb::Sprite, 1, None)
                },
            )
        });
        (capture_opaque, capture_blend, sprite, sprite_depth, sprite_still)
    }
}

/// Orthographic projection with reverse Z (1 at `near`, 0 at `far`), framing
/// a square of half size `half` (impostor pictures).
/// World point the shadow texel grid of a cascade is anchored on: its
/// center rounded down to a lattice of the cascade radius (see
/// `cascade_matrices`).
fn shadow_anchor(center: Vec3, radius: f32) -> Vec3 {
    (center / radius).floor() * radius
}

/// The projection of the whole image a frame draws with `proj`: the
/// photo's when the frame draws one of its tiles (`FrameParams::photo_tile`),
/// `proj` itself otherwise.
fn whole_proj(proj: Mat4, photo_tile: Mat4) -> Mat4 {
    if photo_tile == Mat4::IDENTITY {
        proj
    } else {
        photo_tile.inverse() * proj
    }
}

/// The part of the whole image a frame draws with `photo_tile` (see
/// [`whole_proj`]), in fractions of it: left, top, width, height (0, 0, 1,
/// 1 outside a tiled photo). The glow keeps the whole photo's 512 x 512
/// texels with it: drawn on a tile's own, its halo shrank with the tile and
/// stopped at its border, a line along every seam.
fn photo_part(photo_tile: Mat4) -> [f32; 4] {
    let (sx, sy) = (photo_tile.x_axis.x, photo_tile.y_axis.y);
    if photo_tile == Mat4::IDENTITY || sx <= 0.0 || sy <= 0.0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    // the tile's centre in normalised device coordinates (y up)
    let (cx, cy) = (-photo_tile.w_axis.x / sx, -photo_tile.w_axis.y / sy);
    let (w, h) = (1.0 / sx, 1.0 / sy);
    [(cx + 1.0) * 0.5 - w * 0.5, (1.0 - cy) * 0.5 - h * 0.5, w, h]
}

/// Whether this frame's lighting looks everything up, as before
/// (`AURORA_LIGHT_SKIP`: 0 the shortcuts, 1 none, 2 five seconds each: long
/// enough for whole `perf summary` lines, one a second, to fall in each).
/// `AURORA_DEPTH_FACE_CULL` switches the occlusion's depth the same way.
fn light_skip_off_now(mode: u8, now: std::time::SystemTime) -> bool {
    match mode {
        1 => true,
        2 => (now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 5).is_multiple_of(2),
        _ => false,
    }
}

/// Whether this frame uses the receiver bias of before
/// (`AURORA_SHADOW_BIAS`: 0 the new one, 1 the old one, 2 one second in
/// two each).
fn shadow_bias_legacy_now(mode: u8, now: std::time::SystemTime) -> bool {
    match mode {
        1 => true,
        2 => now
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
            .is_multiple_of(2),
        _ => false,
    }
}

/// How blended faces take the screen-space occlusion and indirect light
/// (`AURORA_BLEND_AO`, see the frame uniforms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlendAo {
    /// Those opaque to the eye are in the occlusion's depth and take it
    /// (#882); the fainter ones take it where they lie on a solid surface
    /// (the default).
    New,
    /// None takes it (#556).
    None,
    /// All take that of what lies behind them (before #556).
    Old,
    /// `None` and `New` one second in two each.
    Alt,
}

impl BlendAo {
    fn from_env(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("none") => Self::None,
            Some("old") => Self::Old,
            Some("alt") => Self::Alt,
            _ => Self::New,
        }
    }

    /// The mode of the frame drawn at `now`.
    fn now(self, now: std::time::SystemTime) -> Self {
        match self {
            Self::Alt if shadow_bias_legacy_now(2, now) => Self::None,
            Self::Alt => Self::New,
            mode => mode,
        }
    }
}

/// The receiver bias `cascade_shadow` (common.wgsl) subtracts from a
/// cascade's stored depth, in that depth's units: two texels of the
/// cascade, in metres along the light, times the depth per metre of the
/// cascade's matrix. `texel` is a texel of the tile in tile coordinates.
#[cfg(test)]
fn shadow_receiver_bias(m: Mat4, texel: f32, radius: f32) -> f32 {
    let depth_per_metre = Vec3::new(m.x_axis.z, m.y_axis.z, m.z_axis.z).length();
    2.0 * texel * radius * 2.0 * depth_per_metre
}

fn ortho_reverse_z(half: f32, near: f32, far: f32) -> Mat4 {
    let d = (far - near).max(1e-3);
    Mat4::from_cols(
        Vec4::new(1.0 / half, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / half, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0 / d, 0.0),
        Vec4::new(0.0, 0.0, far / d, 1.0),
    )
}

/// Four screen-disjoint layers fit in one RGBA pass. Each layer has two
/// contiguous indirect ranges so its root and child labels can differ.
struct OutlineLayer {
    roles: [(u64, u32); 2],
    scissor: [u32; 4],
}

fn queue_outline_layers(
    prims: &crate::OutlinePrims,
    view_proj: Mat4,
    size: [u32; 2],
    curvature: [f32; 4],
    mut append: impl FnMut(&[DrawCmd]) -> (u64, u32),
) -> Vec<OutlineLayer> {
    crate::selection::outline_batches::pack(&prims.prims, view_proj, size, curvature)
        .into_iter()
        .map(|batch| {
            let roles = [true, false].map(|root| {
                let mut range = (0, 0);
                for &idx in &batch.prims {
                    let prim = &prims.prims[idx];
                    if prim.root == root {
                        let (start, count) = append(&prims.draws[prim.draws.clone()]);
                        if range.1 == 0 {
                            range.0 = start;
                        }
                        range.1 += count;
                    }
                }
                range
            });
            OutlineLayer {
                roles,
                scissor: batch.scissor,
            }
        })
        .collect()
}

/// Index ranges of the draw lists inside the indirect buffer.
#[derive(Default, Clone, Copy)]
struct Ranges {
    terrain: (u64, u32),
    terrain_pbr: (u64, u32),
    terrain_mask: (u64, u32),
    opaque: (u64, u32),
    opaque_2s: (u64, u32),
    mask: (u64, u32),
    mask_2s: (u64, u32),
    water: (u64, u32),
    water_exclusion: (u64, u32),
    blend: (u64, u32),
    /// `DrawLists::blend_under_water`.
    blend_under: (u64, u32),
    glow: (u64, u32),
    glow_alpha: (u64, u32),
    debug_red: (u64, u32),
    land_overlay: (u64, u32),
    debug_blue: (u64, u32),
    debug_green: (u64, u32),
    debug_yellow: (u64, u32),
    select_root: (u64, u32),
    creation_preview: (u64, u32),
    physics_shapes: (u64, u32),
    select_child: (u64, u32),
    select_faces: (u64, u32),
    select_outline_root: (u64, u32),
    select_outline_child: (u64, u32),
    select_pattern: (u64, u32),
    part_faces: (u64, u32),
    fit_garment: (u64, u32),
    fit_body: (u64, u32),
    refl_water: (u64, u32),
    water_air: (u64, u32),
    water_air_terrain: (u64, u32),
    water_air_terrain_pbr: (u64, u32),
    refl_mirror: (u64, u32),
    /// The mirror's blended faces: the rigged, then the others back to front.
    refl_mirror_blend: [(u64, u32); 2],
    refl_terrain_water: (u64, u32),
    refl_terrain_mirror: (u64, u32),
    refl_terrain_probe: (u64, u32),
    refl_terrain_pbr_water: (u64, u32),
    refl_terrain_pbr_mirror: (u64, u32),
    refl_terrain_pbr_probe: (u64, u32),
    probe: (u64, u32),
    /// CPU casters of each cascade drawn depth only, then those drawn with
    /// the alpha test.
    shadow: [(u64, u32); CASCADES],
    shadow_alpha: [(u64, u32); CASCADES],
    /// Terrain casters of each cascade drawn with the terrain's alpha test.
    shadow_terrain: [(u64, u32); CASCADES],
    probe_shadow: (u64, u32),
    probe_shadow_terrain: (u64, u32),
    /// Casters of the CPU lists in each projector shadow map.
    spot: [(u64, u32); SPOT_SHADOWS],
    spot_terrain: [(u64, u32); SPOT_SHADOWS],
}

impl Backend {
    /// The device-lost callback said the device is gone (device_lost.rs):
    /// the backend is then dropped through `drop_guarded` (render_thread.rs).
    pub(crate) fn device_lost(&self) -> bool {
        self.lost.get()
    }

    /// Surface configuration, pipelines, targets and per-frame buffers.
    ///
    /// Made in one error scope: a full video memory that refuses any of it
    /// outside the render targets (those have their own scope and retry)
    /// leaves the renderer showing the interface alone, with the "Video
    /// memory full" notice, until `remake_refused` can make it whole.
    pub fn new(init: BackendInit) -> Result<Backend, RenderError> {
        Self::new_with(init, false)
    }

    /// `egui_later`: made without egui's renderer, which the backend this
    /// one replaces hands over once it has come through whole.
    fn new_with(init: BackendInit, egui_later: bool) -> Result<Backend, RenderError> {
        let seed = Self::seed_of(&init);
        let device = init.device.clone();
        let lost = init.lost.clone();
        let (made, oom, invalid) = crate::gpu_alloc::scoped_apart(&device, || Self::make(init, egui_later));
        let mut backend = made?;
        // (AURORA_GPU_OOM_START's own refusal is a usage error, which the
        // scope does not read as memory)
        let oom = oom || crate::gpu_alloc::start_refused();
        backend.seed = Some(seed);
        if crate::gpu_alloc::start_remade(oom, invalid, backend.oom.targets, lost.get()) {
            backend.refused_at_start();
        }
        Ok(backend)
    }

    /// What a later renderer is made from: `init` without the window's
    /// surface, which would otherwise outlive a renewed one
    /// (`renew_surface`); each use puts in the surface of the moment.
    fn seed_of(init: &BackendInit) -> Box<BackendInit> {
        let mut seed = init.clone();
        seed.surface = None;
        Box::new(seed)
    }

    /// The interface alone, with the notice, until `remake_refused` makes
    /// the renderer whole.
    fn refused_at_start(&mut self) {
        log::warn!("renderer: out of video memory while it was made, made again once memory is freed");
        if !self.oom.targets {
            self.oom.targets_failed(Instant::now());
        }
        self.remake = true;
    }

    /// The settings a frame asks for. Until the start is over, applied in
    /// an error scope: the shadow atlas and the probes they make again
    /// belong to the start, and a refused one is remade with the rest.
    fn apply_frame_settings(&mut self, settings: RenderSettings) {
        if self.seed.is_none() {
            self.apply_settings(settings);
            return;
        }
        let device = self.device.clone();
        let ((), oom, invalid) = crate::gpu_alloc::scoped_apart(&device, || self.apply_settings(settings));
        if !self.remake && crate::gpu_alloc::start_remade(oom, invalid, self.oom.targets, self.lost.get()) {
            self.refused_at_start();
        }
    }

    fn make(init: BackendInit, egui_later: bool) -> Result<Backend, RenderError> {
        // (before any module: a reload that lands meanwhile is made again)
        let reload_seen = crate::shader_reload::promoted();
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        let xr_seed = init.xr.as_ref().map(|_| Self::seed_of(&init));
        let second_seed = (!init.external).then(|| Self::seed_of(&init));
        let BackendInit {
            device,
            queue,
            surface,
            window,
            external,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            vr,
            #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
                vr: _,
            output_format,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
                xr: _,
            adapter,
            width,
            height,
            vsync,
            timestamps,
            adapter_specific,
            gpu_cull,
            tex_layout,
            tex_layout_entries,
            instance_flags,
            scene,
            anim_clock,
            lost,
            gpu_frames,
            small_mappable,
        } = init;
        let surface = surface.ok_or_else(|| RenderError::Surface("no window surface given".into()))?;
        let caps = surface.get_capabilities(&adapter);
        let format = output_format
            .or_else(|| {
                caps.formats
                    .iter()
                    .copied()
                    .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
                    .or_else(|| caps.formats.first().copied())
            })
            .ok_or_else(|| RenderError::Surface("no surface formats".into()))?;
        let surface_srgb = format.is_srgb();
        // one rule for the creation and for later vsync switches (present.rs)
        let present_modes = caps.present_modes.clone();
        let present_mode = crate::present::choose(&present_modes, vsync, crate::present::forced());
        log::info!(
            "presentation: {} (vsync {}, surface supports {:?})",
            crate::present::name(present_mode),
            if vsync { "on" } else { "off" },
            present_modes
        );
        let mut surface_usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            surface_usage |= wgpu::TextureUsages::COPY_SRC;
        } else if cfg!(windows) {
            // Windows' frame generation copies the window's image before
            // the interface: without the copy it stays off
            log::info!("presentation: the window's images cannot be copied: no DLSS frame generation");
        }
        // frame generation's pacing thread copies its frames into the swapchain
        // images on a queue of its own (frame_gen_present.rs)
        if crate::frame_gen_present::opened() && caps.usages.contains(wgpu::TextureUsages::COPY_DST) {
            surface_usage |= wgpu::TextureUsages::COPY_DST;
        }
        let config = wgpu::SurfaceConfiguration {
            usage: surface_usage,
            format,
            color_space: Default::default(),
            width: width.max(1),
            height: height.max(1),
            present_mode,
            // frame generation presents two images a drawn frame: more
            // images, so that the pacing thread does not wait for the
            // compositor to give one back (`AURORA_FG_SWAPCHAIN_LATENCY`)
            desired_maximum_frame_latency: if crate::frame_gen_present::opened() {
                std::env::var("AURORA_FG_SWAPCHAIN_LATENCY")
                    .ok()
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(4)
            } else {
                2
            },
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
        };
        if !external {
            crate::present::configure_main(&surface, &device, &config);
        }
        // egui's renderer first, while the most video memory is free: its
        // buffers come from wgpu's `create_buffer_init`, which panics on one
        // the memory refused (egui-wgpu's `Renderer::new`, #3867), and the
        // notice of a full memory is drawn with it. A card too full even for
        // those: the start stops with that message instead of the panic.
        let egui = if egui_later {
            EguiSlot(None)
        } else {
            if let Some(refused) = crate::gpu_alloc::mapped_buffer_refused(&device) {
                return Err(refused);
            }
            EguiSlot(Some(egui_wgpu::Renderer::new(
                &device,
                format,
                egui_wgpu::RendererOptions::default(),
            )))
        };

        // ---- layouts
        // (the entries kept: the stochastic transparency's sample mask shader
        // is written against them, oit_stochastic.rs)
        let frame_entries = vec![
            // snow footprints: how deep the snow is pressed down
            wgpu::BindGroupLayoutEntry {
                binding: 28,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // what deep snow lies on
            wgpu::BindGroupLayoutEntry {
                binding: 39,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // deep snow's grid points this frame
            wgpu::BindGroupLayoutEntry {
                binding: 40,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // the ground under them
            wgpu::BindGroupLayoutEntry {
                binding: 41,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // and its triangles judged
            wgpu::BindGroupLayoutEntry {
                binding: 42,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // its points' pillows
            wgpu::BindGroupLayoutEntry {
                binding: 43,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // and banks
            wgpu::BindGroupLayoutEntry {
                binding: 44,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // rain prototype: the wetness memory
            wgpu::BindGroupLayoutEntry {
                binding: 27,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // rain prototype: the terrain's heights around the camera
            wgpu::BindGroupLayoutEntry {
                binding: 26,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                // the vertex stage too: the rain prototype's splashes
                // read where they land in the shelter map
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 15,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 16,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            uniform_entry(17, wgpu::ShaderStages::VERTEX_FRAGMENT),
            wgpu::BindGroupLayoutEntry {
                binding: 18,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            float_tex(19),
            float_tex(21),
            float_tex(23),
            wgpu::BindGroupLayoutEntry {
                binding: 22,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 20,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            float_tex(3),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            float_tex(5),
            float_tex(6),
            float_tex(7),
            tex_entry(8, wgpu::TextureSampleType::Depth),
            // the solid surfaces of the depth the occlusion and the contact
            // shadows were made from (common.wgsl `solid_depth`)
            tex_entry(29, wgpu::TextureSampleType::Depth),
            wgpu::BindGroupLayoutEntry {
                binding: 9,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::CubeArray,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 12,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::CubeArray,
                    multisampled: false,
                },
                count: None,
            },
            // the contact shadows' mask (contact_shadows.rs)
            float_tex(13),
            // what the glass leaves of the traced sun's red, green and blue
            // (rt_shadows.wgsl, common.wgsl `sun_glass`)
            float_tex(31),
            tex_entry(36, wgpu::TextureSampleType::Uint),
            // GTAO's screen-space indirect light (gtao.rs)
            float_tex(14),
            // what the shading reads of the translucent layer before each
            // traced pixel (rt_gi.wgsl `sky_layer_store`, common.wgsl
            // `sky_at_layer`); in the reflection passes, how open the place
            // they are drawn from is (`gi_points`)
            float_tex(32),
            // what each pixel's reflection sees of the place (rt_gi.wgsl
            // `cs_gi_filter`, common.wgsl `screen_open`)
            float_tex(38),
            // the night sky's stars (stars.rs)
            wgpu::BindGroupLayoutEntry {
                binding: 24,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            // the Milky Way map (stars.rs milky_way_texels)
            wgpu::BindGroupLayoutEntry {
                binding: 25,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // the northern lights' sky map (aurora_map.rs)
            wgpu::BindGroupLayoutEntry {
                binding: 37,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // the soft shadows' mask (soft_shadows.rs)
            wgpu::BindGroupLayoutEntry {
                binding: 30,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // Aurora Weather's fog volume (fog.rs; 31 and 32 are the sun
            // glass and the GI's openness, of the lighting's group)
            wgpu::BindGroupLayoutEntry {
                binding: 33,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
                count: None,
            },
            // its flow grid (fog.rs `Flow`): how open the air is
            wgpu::BindGroupLayoutEntry {
                binding: 34,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
                count: None,
            },
            // the ground it pools on (fog.rs `upload_ground`)
            wgpu::BindGroupLayoutEntry {
                binding: 35,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ];
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &frame_entries,
        });
        let records_entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            // the last frame's palettes and model matrices
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ];
        let records_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("records"),
            entries: &records_entries,
        });
        let shadow_layout = shadow_layout(&device);
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                float_tex(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
                float_tex(3),
            ],
        });
        // the G-buffer, and the traced reflections ssr.wgsl's `fs_ssr_rt`
        // reads: the mirror ray's, the glossy ones and the metals' base
        // colour (black textures without them)
        let gbuf_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gbuffer"),
            entries: &[float_tex(0), float_tex(1), float_tex(2), float_tex(3)],
        });

        let mk_frame_buffer = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<FrameU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let frame_buffer = mk_frame_buffer("frame uniforms");
        let refl_buffers = [
            mk_frame_buffer("water reflection uniforms"),
            mk_frame_buffer("mirror uniforms"),
            mk_frame_buffer("probe capture uniforms"),
            mk_frame_buffer("impostor uniforms 0"),
            mk_frame_buffer("impostor uniforms 1"),
            mk_frame_buffer("HUD uniforms"),
            mk_frame_buffer("drawn pick uniforms"),
            mk_frame_buffer("water exterior uniforms"),
            mk_frame_buffer("probe irradiance capture uniforms"),
            mk_frame_buffer("far survey uniforms"),
        ];
        let probes = crate::probes::Probes::new(&device, RenderSettings::default().probe_slots);

        let shadow_size = 2048u32;
        let shadow_view = Self::make_shadow_atlas(&device, shadow_size, crate::projector_shadows::atlas_maps(2, 2));
        let probe_shadow_view = Self::make_shadow_atlas(&device, crate::probes::SHADOW_SIZE, 0);
        let shadow_merge = crate::shadow_merge::ShadowMerge::new(&device, &shadow_view, shadow_size, SHADOW_FORMAT);
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 0.0,
            compare: Some(wgpu::CompareFunction::LessEqual),
            anisotropy_clamp: 1,
            border_color: None,
        });
        let lin_clamp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // one per cascade, then one per projector shadow map
        let shadow_buffers: Vec<wgpu::Buffer> = (0..CASCADES + SPOT_SHADOWS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("shadow vp"),
                    size: std::mem::size_of::<ShadowU>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let shadow_bind_groups = shadow_buffers
            .iter()
            .map(|b| shadow_bind_group(&device, &shadow_layout, b, &lin_clamp))
            .collect();
        let probe_shadow_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe shadow vp"),
            size: std::mem::size_of::<ShadowU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let probe_shadow_group = shadow_bind_group(&device, &shadow_layout, &probe_shadow_buffer, &lin_clamp);
        let records_bind_group = Self::make_records_bg(&device, &records_layout, &scene);

        let post_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post"),
            size: std::mem::size_of::<PostU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let dummies = {
            // AURORA_GPU_OOM_START: refused as by a full card (no usage)
            let refuse = crate::gpu_alloc::start_refused();
            let usage = crate::gpu_alloc::start_usage(wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, refuse);
            let (wt, white) = make_view(&device, "dummy white", 1, 1, wgpu::TextureFormat::Rgba8Unorm, 1, usage);
            let (_, black) = make_view(&device, "dummy black", 1, 1, HDR_FORMAT, 1, usage);
            let (_, depth) = make_view(
                &device,
                "dummy depth",
                1,
                1,
                DEPTH_FORMAT,
                1,
                crate::gpu_alloc::start_usage(
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    refuse,
                ),
            );
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &wt,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &[255u8; 4],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            let volume_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("dummy fog volume"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            // (half floats 0, 0, 0, 1)
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &volume_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&[0u16, 0, 0, 0x3c00]),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(8),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            let volume = volume_tex.create_view(&Default::default());
            let ground = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("dummy fog ground"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rg32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            Dummies {
                white,
                black,
                depth,
                volume,
                ground,
            }
        };

        let fmt_features = adapter.get_texture_format_features(HDR_FORMAT);
        let depth_features = adapter.get_texture_format_features(DEPTH_FORMAT);
        // (the anti-aliasing choices are those of the Standard G-buffer: a
        // sample count the 16 normalized bits lack takes 16-bit floats,
        // `gbuf_format`, and stays offered)
        let gbuf_features = adapter.get_texture_format_features(GBUF_STANDARD);
        let msaa_supported: Vec<u32> = [2u32, 4, 8]
            .into_iter()
            .filter(|n| *n == 4 || adapter_specific)
            .filter(|n| {
                fmt_features.flags.sample_count_supported(*n)
                    && depth_features.flags.sample_count_supported(*n)
                    && gbuf_features.flags.sample_count_supported(*n)
            })
            .collect();
        let msaa_samples = if msaa_supported.contains(&4) { 4 } else { 1 };
        let settings = RenderSettings::default();
        let shader_paths = ShaderPaths::wanted(&device, external, &settings);
        let gbuf_wide: Vec<u32> = if device.features().contains(GBUF_WIDE) {
            let wide = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Unorm).flags;
            [1u32, 2, 4, 8].into_iter().filter(|n| wide.sample_count_supported(*n)).collect()
        } else {
            Vec::new()
        };
        let gbuf_pipelines = gbuf_wanted(&device, external, &gbuf_wide, &settings, msaa_samples);
        let bloom = crate::bloom::Bloom::new(&device, &post_layout);
        // what the stochastic transparency is made from, the first frame the
        // method is on (`make_st`): nothing of it exists before
        let st_init = {
            // the stochastic passes' own sample count (oit_stochastic.rs
            // `pass_samples`): the colour, depth and transmittance (R16Float)
            // formats all, 2 and 8 needing the adapter's own format
            // features as the scene's
            let r16_features = adapter.get_texture_format_features(wgpu::TextureFormat::R16Float);
            let pass_supported: Vec<u32> = [2u32, 4, 8]
                .into_iter()
                .filter(|n| *n == 4 || adapter_specific)
                .filter(|n| {
                    fmt_features.flags.sample_count_supported(*n)
                        && depth_features.flags.sample_count_supported(*n)
                        && r16_features.flags.sample_count_supported(*n)
                })
                .collect();
            StInit {
                adapter: adapter.clone(),
                instance_flags,
                pass_supported,
                scene_groups: vec![frame_entries.clone(), records_entries.clone(), tex_layout_entries.clone()],
            }
        };
        let rr = rr_wanted(&device, &lost, external, &settings);
        let pipelines = Self::make_pipelines(
            &device,
            &frame_layout,
            &records_layout,
            &tex_layout,
            &shadow_layout,
            [&post_layout, &bloom.post_layout],
            &gbuf_layout,
            msaa_samples,
            format,
            gbuf_drawn(gbuf_pipelines, rr),
            rr,
            shader_paths,
        );
        let ssao = Self::make_ssao(&device);
        let gtao = crate::gtao::Gtao::new(&device);
        lost_at_start(&lost, &surface)?;
        let water_effects = crate::water_effects::WaterGpu::new(&device, 1);
        let contact = crate::contact_shadows::ContactShadows::new(&device, &adapter.get_info());
        // (made when the settings turn ray tracing on: `follow_ray_tracing`)
        let rt = None;
        lost_at_start(&lost, &surface)?;
        let glow = Glow::new(&device, &post_layout);
        let smaa = Smaa::new(&device, &queue, [&post_layout, &bloom.post_layout], format);
        let refuse = crate::gpu_alloc::targets_refused();
        let ((targets, rr_refused), refused) = crate::gpu_alloc::scoped(&device, || {
            Self::make_targets(
                &device,
                &post_layout,
                &post_sampler,
                &post_buffer,
                &glow.views[1],
                &gtao,
                &contact,
                None,
                &shadow_view,
                crate::projector_shadows::atlas_size(shadow_size, crate::projector_shadows::atlas_maps(2, 2)),
                config.width,
                config.height,
                msaa_samples,
                gbuf_pipelines,
                &settings,
                rr,
                external,
                refuse,
            )
        });
        let mut oom = crate::gpu_alloc::Refusals::default();
        // (Ray Reconstruction's own targets refused: the set is tried
        // again without them, `make_targets`)
        if rr_refused && !lost.get() {
            crate::dlss::rr_targets_refused(!external);
        }
        // (a device lost meanwhile ends the start at the next
        // `lost_at_start`, not as video memory full)
        if ((refused || rr_refused) && !lost.get()) || refuse {
            log::warn!("render targets: out of video memory, the interface alone until they can be made");
            oom.targets_failed(Instant::now());
        }
        let mut exposure = crate::exposure::Exposure::new(&device);
        exposure.bind(&device, &targets.color, &targets.depth_ss, &glow.views[1]);
        let mut histogram = crate::histogram::Histogram::new(&device);
        histogram.bind(&device, &targets.color);
        lost_at_start(&lost, &surface)?;
        let stars = crate::gpu_alloc::buffer_init(
            &device,
            "night sky stars",
            &crate::stars::buffer_contents(),
            wgpu::BufferUsages::STORAGE,
        );
        let milky_way = {
            use crate::stars::{MILKY_WAY_HEIGHT, MILKY_WAY_WIDTH};
            let (texture, view) = make_view(
                &device,
                "milky way map",
                MILKY_WAY_WIDTH,
                MILKY_WAY_HEIGHT,
                wgpu::TextureFormat::R32Uint,
                1,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            );
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&crate::stars::milky_way_texels()),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(MILKY_WAY_WIDTH * 4),
                    rows_per_image: Some(MILKY_WAY_HEIGHT),
                },
                wgpu::Extent3d {
                    width: MILKY_WAY_WIDTH,
                    height: MILKY_WAY_HEIGHT,
                    depth_or_array_layers: 1,
                },
            );
            view
        };
        let groups = Self::make_frame_groups(
            &device,
            &frame_layout,
            &frame_buffer,
            &refl_buffers,
            &shadow_view,
            &probe_shadow_view,
            &shadow_sampler,
            &lin_clamp,
            &dummies,
            &targets,
            &probes,
            &water_effects,
            &stars,
            &milky_way,
            None,
            None,
            None,
        );
        let indirect = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("indirect"),
            size: 64 * 1024 * std::mem::size_of::<DrawIndexedIndirect>() as u64,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let depth_pick = crate::pick::DepthPick::new(&device);
        let drawn_pick = crate::drawn_pick::DrawnPick::new(&device, DEPTH_FORMAT);
        let part_pick = crate::part_pick::PartPick::new(&device);
        let label_depth = crate::label_depth::LabelDepth::new(&device, format);
        lost_at_start(&lost, &surface)?;
        let occlusion = crate::occlusion::Occlusion::new(&device);
        let cull = GpuCull::new(&device);
        let motion_history = crate::motion_history::MotionHistory::new(&device);
        let motion_debug = crate::motion_debug::asked().then(|| crate::motion_debug::MotionDebug::new(&device, config.format));
        // (the test modes from the start; the setting's when it is first on)
        let frame_gen =
            crate::frame_gen::mode().map(|mode| crate::frame_gen::FrameGen::new(&device, &queue, mode, crate::frame_gen::presents()));
        let impostors = Impostors::new(
            &device,
            &frame_layout,
            &records_layout,
            &tex_layout,
            msaa_samples,
            gbuf_drawn(gbuf_pipelines, rr),
            rr,
            shader_paths,
        );
        let particle_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size: 4096 * std::mem::size_of::<ParticleInstance>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let timer = timestamps.then(|| GpuTimer::new(&device, &queue));

        let mut r = Backend {
            device,
            queue,
            surface: std::mem::ManuallyDrop::new(surface),
            window: window.filter(|_| !external),
            config,
            external,
            closes_ngx: !external,
            second_seed,
            second: None,
            second_budget: Default::default(),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            vr,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            xr_seed,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            xr_world: None,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            xr_finished: false,
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            xr_retry: (0, None),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            xr_polled: std::time::Instant::now(),
            snapshot_window: None,
            target_bytes: None,
            taa_bytes: 0,
            surface_srgb,
            egui,
            ui_blur: None,
            oom,
            seed: None,
            remake: false,
            targets_shrunk: false,
            ui_targets_backoff: crate::gpu_alloc::Backoff::default(),
            ui_glass: None,
            previews: crate::preview::Cache::new(settings.aa),
            selection: None,
            cutout: None,
            equirect: None,
            cube: None,
            equirect_reads: Default::default(),
            film_reads: Default::default(),
            shutter: None,
            shutter_now: None,
            shutter_idle: 0,
            cube_hold: false,
            cube_keep: false,
            cube_step: None,
            hud_selection: None,
            prim_outlines: None,
            hud_prim_outlines: None,
            prim_outlines_idle: 0,
            hud_prim_outlines_idle: 0,
            transparent_prim_outlines: None,
            hud_transparent_prim_outlines: None,
            transparent_prim_outlines_idle: 0,
            hud_transparent_prim_outlines_idle: 0,
            part: None,
            fit_clip: None,
            part_depth: None,
            frame_layout,
            records_layout,
            tex_layout,
            shadow_layout,
            post_layout,
            gbuf_layout,
            pipelines,
            st: None,
            st_pipes: None,
            st_init,
            ssao,
            gtao,
            water_effects,
            stars,
            milky_way,
            aurora_map: None,
            aurora_making: None,
            aurora_idle: 0,
            contact,
            clouds: None,
            clouds_now: false,
            far_terrain: None,
            far_survey: None,
            rt,
            rt_build: None,
            rt_failed: false,
            rt_now: false,
            fog: None,
            debris: None,
            debris_last: None,
            debris_dt: 0.0,
            fog_terms: None,
            fog_volume_now: false,
            fog_shelter: false,
            soft: None,
            soft_now: false,
            contact_now: false,
            gtao_normals_now: false,
            motion_now: false,
            blend_ao_depth: true,
            bloom,
            exposure,
            histogram,
            thumbnails: crate::thumbnail::Thumbnails::new(),
            glow_drawn: false,
            frame_buffer,
            refl_buffers,
            hud_depth: None,
            probes,
            probe_irr_faces: 0,
            groups,
            gbuf_group: None,
            ssao_groups: None,
            dummies,
            lin_clamp,
            records_bind_group,
            records_key: scene.records_key,
            shadow_view,
            shadow_buffers,
            probe_shadow_view,
            probe_shadow_vp: Mat4::IDENTITY,
            probe_shadow_buffer,
            probe_shadow_group,
            shadow_bind_groups,
            shadow_size,
            shadow_dims: crate::projector_shadows::atlas_size(shadow_size, crate::projector_shadows::atlas_maps(2, 2)),
            shadow_count: 2,
            shelter_slot: 2,
            shelter_drawn: None,
            snow_base_drawn: None,
            shelter_centre: None,
            shadow_merge,
            post_buffer,
            post_sampler,
            shadow_sampler,
            glow,
            dof: None,
            motion_blur: None,
            prepass_motion: None,
            blur_now: false,
            sun_shafts: None,
            looks: None,
            look_thumbs: None,
            rlva_spheres: None,
            motion_debug,
            frame_gen,
            frame_gen_refused: false,
            frame_gen_resized: None,
            frame_gen_memory_full: false,
            rlva_overlays: None,
            rlva_resolution_divisor: 1,
            rlva_scaled: None,
            smaa,
            smaa_targets: None,
            targets,
            indirect,
            indirect_cpu: Vec::new(),
            occlusion,
            cull,
            gpu_cull,
            depth_pick,
            drawn_pick,
            part_pick,
            part_pick_px: None,
            part_lit: false,
            part_idle: 0,
            fit_idle: 0,
            fit_lit: false,
            label_depth,
            impostors,
            motion_history,
            motion_cut: true,
            motion_kept: false,
            cull_cpu: Vec::new(),
            particle_buffer,
            particle_backoff: crate::gpu_alloc::Backoff::default(),
            timer,
            finishers: Helpers::new(2, "aurora-render-finish", finish_encoder),
            msaa_samples,
            pipeline_build: None,
            capturing: false,
            rr_latched: false,
            settings_applied: false,
            shader_paths,
            gbuf_pipelines,
            gbuf_wide,
            rr_compiled: rr,
            snapshot_rr_off: None,
            pipeline_workers: Vec::new(),
            reload_seen,
            reload_build: None,
            rain_wet: RainWet::default(),
            snow_trail: SnowTrail::default(),
            vsync,
            fg_paced: false,
            fg_allowed: true,
            present_modes,
            settings,
            taa: None,
            taa_pending: false,
            // (asks made before this renderer are no news to it)
            dlss_retry: {
                let mut seen = 0;
                crate::dlss::retry_asked(&mut seen);
                seen
            },
            dlss_last: std::cell::Cell::new(None),
            dlss_due: std::cell::Cell::new(None),
            metalfx_maker: Default::default(),
            dlss_drew: None,
            dlss_aside: None,
            fg: None,
            fg_refused: None,
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            fg_presenter: None,
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            fg_present_refused: None,
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            fg_presenter_left: None,
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            fg_stalls: (0, None),
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            reflex_alone_failed: false,
            reflex_alone_shown: None,
            fg_meter: None,
            #[cfg(windows)]
            fg_hudless: None,
            #[cfg(windows)]
            fg_hold: 0,
            #[cfg(windows)]
            fg_hudless_refused: None,
            taa_jitter: glam::Vec2::ZERO,
            prev_view_proj: None,
            prev_motion_view: None,
            frame_index: 0,
            anim_clock,
            anim_now: [0; 4],
            shadow_path: crate::shadow_cull::path::NEW,
            last_inv_vp: Mat4::IDENTITY,
            last_curvature: Curvature::FLAT,
            msaa_supported,
            lost,
            gpu_frames,
            write_staging: {
                let mut staging = crate::write_staging::WriteStaging::default();
                staging.set_small_mappable(small_mappable);
                staging
            },
            lost_textures: Vec::new(),
            outside: Default::default(),
        };
        r.rebuild_bind_groups();
        Ok(r)
    }

    /// Shadow atlas, two cascade tiles wide (cascade i at (i % 2, i / 2)),
    /// all rendered in one pass: the bindless texture group, which wgpu checks
    /// element by element for every pass binding it, is bound once instead of
    /// once per cascade. Half-size projector maps fill the fourth tile, then
    /// additional rows below it (projector_shadows.rs).
    fn make_shadow_atlas(device: &wgpu::Device, size: u32, count: u8) -> wgpu::TextureView {
        let (width, height) = crate::projector_shadows::atlas_size(size, count);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow atlas"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        tex.create_view(&wgpu::TextureViewDescriptor::default())
    }

    fn make_records_bg(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, scene: &SceneGpu) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("records"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene.records.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: scene.palettes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: scene.skin_binds.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: scene.prev_palettes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: scene.prev_models.as_entire_binding(),
                },
            ],
        })
    }

    /// The stochastic transparency's own: made the first frame the method is
    /// on (`ensure_st`), never while it is off. `Stochastic` (layouts,
    /// buffers, the resolve's module) once, its pipelines for each count of
    /// the scene's samples. False when the passes cannot run here.
    #[allow(clippy::too_many_arguments)]
    fn ensure_st(
        st: &mut Option<crate::oit_stochastic::Stochastic>,
        st_pipes: &mut Option<crate::oit_stochastic::Pipes>,
        init: &StInit,
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        records_layout: &wgpu::BindGroupLayout,
        tex_layout: &wgpu::BindGroupLayout,
        samples: u32,
    ) -> bool {
        if st.is_none() {
            let masks = crate::spirv_fix::SampleMaskShaders::new(&init.adapter, device, init.instance_flags);
            *st = Some(crate::oit_stochastic::Stochastic::new(
                device,
                HDR_FORMAT,
                DEPTH_FORMAT,
                init.pass_supported.clone(),
                masks,
                init.scene_groups.clone(),
            ));
        }
        let Some(st) = st.as_ref() else { return false };
        if st.shared().pass_samples(samples) < 2 {
            return false;
        }
        if st_pipes.as_ref().is_none_or(|p| p.samples != samples) {
            let started = std::time::Instant::now();
            *st_pipes = Some(Self::make_st_pipes(
                device,
                frame_layout,
                records_layout,
                tex_layout,
                st.shared(),
                samples,
            ));
            log::info!(
                "oit stochastic: pipelines for {samples} sample(s) made in {:.0} ms",
                started.elapsed().as_secs_f32() * 1000.0
            );
        }
        true
    }

    /// Depth-based stochastic transparency's pipelines (oit_stochastic.rs):
    /// the total alpha (the transmittance product, Zero / OneMinusSrcAlpha),
    /// the stochastic depth (depth only, by route) and the accumulation
    /// (fs_blend added into the samples at or in front of that depth), the
    /// glow, and the resolve. From a scene module of their own, with the
    /// passes in (`st_scene_source`); the sample mask route's module is
    /// checked by a validation scope, and the index route replaces it when
    /// the pipelines are refused.
    fn make_st_pipes(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        records_layout: &wgpu::BindGroupLayout,
        tex_layout: &wgpu::BindGroupLayout,
        st: &crate::oit_stochastic::Shared,
        samples: u32,
    ) -> crate::oit_stochastic::Pipes {
        let src = crate::oit_stochastic::st_scene_source(device);
        let module = crate::shader_prune::create_shader_module(device, "scene stochastic", &src);
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene stochastic"),
            bind_group_layouts: &[Some(frame_layout), Some(records_layout), Some(tex_layout)],
            immediate_size: 0,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene stochastic faces"),
            bind_group_layouts: &[Some(frame_layout), Some(records_layout), Some(tex_layout), Some(&st.face_layout)],
            immediate_size: 0,
        });
        let base = |label: &'static str, vs: &'static str, fs: &'static str| PipeDesc {
            label,
            vs,
            fs: Some(fs),
            vb: Vb::Mesh,
            cull: Some(wgpu::Face::Back),
            blend: None,
            write_mask: wgpu::ColorWrites::COLOR,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            a2c: false,
            samples,
            format: Some(HDR_FORMAT),
            range: None,
            gbuf: None,
            albedo: false,
            depth_format: Some(DEPTH_FORMAT),
            depth_bias: Default::default(),
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        // the stochastic depth and the accumulation at the passes' own
        // count (oit_stochastic.rs `pass_samples`), the total alpha at the
        // scene's
        let pass_samples = st.pass_samples(samples);
        let alpha_samples = samples;
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let transmittance = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        // The faces of rigged meshes (the first `n_depth` of the blended
        // range) test against the opaque depth with Greater, the others with
        // GreaterEqual like the sorted order (#3059, #3070: a decal at the
        // depth of the surface under it stays).
        let compare = |rigged: usize| {
            if rigged == 0 {
                wgpu::CompareFunction::Greater
            } else {
                wgpu::CompareFunction::GreaterEqual
            }
        };
        let build = |mask_module: Option<&wgpu::ShaderModule>| {
            let (depth_module, route_fs, depth_constants): (&wgpu::ShaderModule, &str, &[(&str, f64)]) = match mask_module {
                Some(m) => (m, "fs_st_depth_mask", &[]),
                None => (&module, "fs_st_depth_index", &[("WATER_CLIP", 1.0)]),
            };
            let alpha = std::array::from_fn(|rigged| {
                std::array::from_fn(|side| {
                    make_pipeline(
                        device,
                        &module,
                        &layout,
                        PipeDesc {
                            cull: blend_cull(side != 0),
                            format: Some(wgpu::TextureFormat::R16Float),
                            blend: Some(transmittance),
                            write_mask: wgpu::ColorWrites::ALL,
                            depth_write: false,
                            depth_compare: compare(rigged),
                            constants: &[("WATER_CLIP", 1.0)],
                            samples: alpha_samples,
                            ..base("stochastic total alpha", "vs_main", "fs_st_alpha")
                        },
                    )
                })
            });
            let depth = std::array::from_fn(|rigged| {
                std::array::from_fn(|side| {
                    make_pipeline(
                        device,
                        depth_module,
                        &layout,
                        PipeDesc {
                            cull: blend_cull(side != 0),
                            format: None,
                            blend: None,
                            write_mask: wgpu::ColorWrites::empty(),
                            depth_write: true,
                            depth_compare: compare(rigged),
                            constants: depth_constants,
                            samples: pass_samples,
                            ..base("stochastic depth", "vs_main", route_fs)
                        },
                    )
                })
            });
            let accum = std::array::from_fn(|side| {
                make_pipeline(
                    device,
                    &module,
                    &scene_layout,
                    PipeDesc {
                        cull: blend_cull(side != 0),
                        blend: Some(additive),
                        write_mask: wgpu::ColorWrites::ALL,
                        depth_write: false,
                        depth_compare: wgpu::CompareFunction::GreaterEqual,
                        constants: &[("BLEND_EARLY_DISCARD", 1.0), ("WATER_CLIP", 1.0)],
                        samples: pass_samples,
                        ..base("stochastic accumulation", "vs_main", "fs_blend")
                    },
                )
            });
            // the glowing faces' glow, accumulated as their colour (as
            // `glow_water`: no culling, fs_glow tests the backs; clipped to
            // the camera's side of the water)
            let glow = make_pipeline(
                device,
                &module,
                &scene_layout,
                PipeDesc {
                    cull: None,
                    format: Some(wgpu::TextureFormat::R16Float),
                    blend: Some(additive),
                    write_mask: wgpu::ColorWrites::RED,
                    depth_write: false,
                    depth_compare: wgpu::CompareFunction::GreaterEqual,
                    constants: &[("WATER_CLIP", 1.0)],
                    samples: pass_samples,
                    ..base("stochastic glow", "vs_main", "fs_st_glow")
                },
            );
            crate::oit_stochastic::ScenePipes { alpha, depth, accum, glow }
        };
        // the sample mask route (the default): its own module without
        // overrides, through spirv_fix (oit_stochastic.rs `mask_module`);
        // the sample index route when that cannot be made, or when its
        // pipelines are refused
        let mask_module = st.mask_module(device, &src, &[("WATER_CLIP", "1u"), ("BLEND_EARLY_DISCARD", "true")]);
        // (whatever the index route meets is the caller's to see)
        let scene = match &mask_module {
            Some(mask) => match crate::gpu_alloc::scoped_error(device, || build(Some(mask))) {
                (scene, None) => {
                    log::info!("oit stochastic: the sample mask route");
                    scene
                }
                (_, Some(_)) => {
                    log::warn!("oit stochastic: the sample mask pipelines were refused: the sample index route");
                    build(None)
                }
            },
            None => {
                log::info!("oit stochastic: the sample index route");
                build(None)
            }
        };
        crate::oit_stochastic::Pipes {
            samples,
            scene,
            resolve: crate::oit_stochastic::make_resolve(device, st, samples),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_pipelines(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        records_layout: &wgpu::BindGroupLayout,
        tex_layout: &wgpu::BindGroupLayout,
        shadow_layout: &wgpu::BindGroupLayout,
        post_layouts: [&wgpu::BindGroupLayout; 2],
        gbuf_layout: &wgpu::BindGroupLayout,
        samples: u32,
        surface_format: wgpu::TextureFormat,
        gbuf: Option<wgpu::TextureFormat>,
        albedo: bool,
        paths: ShaderPaths,
    ) -> Pipelines {
        let ssr = gbuf.is_some();
        // (without the stochastic transparency's passes: its own module,
        // `make_st`, when the method is first on)
        let src = scene_shader_source(device.features(), paths);
        let barycentric_wire = device.features().contains(wgpu::Features::SHADER_BARYCENTRICS);
        // (without the code the paths compiled out leave dead; `read`: for
        // the folded sets' own fragment modules)
        let (module, read) = crate::shader_prune::create_shader_module_read(device, "scene", &src);
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(frame_layout), Some(records_layout), Some(tex_layout)],
            immediate_size: 0,
        });
        let shadow_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow"),
            bind_group_layouts: &[None, Some(records_layout), Some(tex_layout), Some(shadow_layout)],
            immediate_size: 0,
        });
        let a2c = [("ALPHA_TO_COVERAGE", if samples > 1 { 1.0 } else { 0.0 })];
        // pass A (G-buffer variants when SSR is on)
        let base = |label: &'static str, vs: &'static str, fs: &'static str| PipeDesc {
            label,
            vs,
            fs: Some(fs),
            vb: Vb::Mesh,
            cull: Some(wgpu::Face::Back),
            blend: None,
            // the scene alpha holds the glow amount (LL: color mask off on
            // alpha, glow pass writes alpha only)
            write_mask: wgpu::ColorWrites::COLOR,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            a2c: false,
            samples,
            format: Some(HDR_FORMAT),
            gbuf: None,
            albedo: false,
            range: None,
            depth_format: Some(DEPTH_FORMAT),
            depth_bias: Default::default(),
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        let g = |fs: &'static str, fs_g: &'static str| if ssr { fs_g } else { fs };
        // compiled together once every one is described (pipeline_batch.rs)
        let batch = pipeline_batch::Batch::default();
        let pipe = |d: PipeDesc| batch.add(&module, &scene_layout, d);
        // the main view's heaviest pipelines, described once more for the
        // sets compiled for the frame's switches (pipeline_fold.rs)
        let fold = pipeline_fold::Recorder::default();
        let fold_pipe = |slot, d: PipeDesc| {
            fold.note(slot, &module, &scene_layout, d);
            pipe(d)
        };
        let hud_constants = [("HUD_SRGB_TARGET", if surface_format.is_srgb() { 1.0 } else { 0.0 })];
        let hud_desc = |label, blend, depth_write| PipeDesc {
            format: Some(surface_format),
            samples: 1,
            gbuf: None,
            albedo: false,
            range: None,
            cull: None,
            blend,
            depth_write,
            write_mask: wgpu::ColorWrites::ALL,
            constants: &hud_constants,
            ..base(label, "vs_main", "fs_hud")
        };
        let hud_opaque = pipe(hud_desc("HUD opaque", None, true));
        let hud_blend = pipe(hud_desc("HUD blended", Some(wgpu::BlendState::ALPHA_BLENDING), false));
        let hud_debug = |label, constants| {
            pipe(PipeDesc {
                fs: Some("fs_hud_debug"),
                constants,
                ..hud_desc(label, Some(wgpu::BlendState::ALPHA_BLENDING), false)
            })
        };
        let hud_debug_red = hud_debug(
            "HUD transparency red",
            &[("debug_r", 1.0), ("debug_g", 0.0), ("debug_b", 0.0), ("debug_a", 0.35)],
        );
        let hud_debug_blue = hud_debug(
            "HUD transparency blue",
            &[("debug_r", 0.0), ("debug_g", 0.2), ("debug_b", 1.0), ("debug_a", 0.35)],
        );
        let sky = fold_pipe(
            pipeline_fold::Slot::Sky,
            PipeDesc {
                vb: Vb::None,
                cull: None,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                gbuf,
                albedo,
                ..base("sky", "vs_sky", g("fs_sky", "fs_sky_g"))
            },
        );
        let clouds_weather = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            depth_format: None,
            write_mask: wgpu::ColorWrites::ALL,
            ..base("cloud weather", "vs_sky", "fs_cloud_weather")
        });
        let terrain = fold_pipe(
            pipeline_fold::Slot::Terrain,
            PipeDesc {
                gbuf,
                albedo,
                ..base("terrain", "vs_terrain", g("fs_terrain", "fs_terrain_g"))
            },
        );
        let terrain_pbr = fold_pipe(
            pipeline_fold::Slot::TerrainPbr,
            PipeDesc {
                gbuf,
                albedo,
                ..base("terrain pbr", "vs_terrain_pbr", g("fs_terrain_pbr", "fs_terrain_pbr_g"))
            },
        );
        let opaque = fold_pipe(
            pipeline_fold::Slot::Opaque,
            PipeDesc {
                gbuf,
                albedo,
                ..base("opaque", "vs_main", g("fs_opaque", "fs_opaque_g"))
            },
        );
        let creation_preview = pipe(PipeDesc {
            depth_write: false,
            ..base("creation hologram", "vs_main", "fs_opaque")
        });
        let opaque_2s = fold_pipe(
            pipeline_fold::Slot::Opaque2s,
            PipeDesc {
                cull: None,
                gbuf,
                albedo,
                ..base("opaque 2s", "vs_main", g("fs_opaque", "fs_opaque_g"))
            },
        );
        // Without MSAA, scene pass A starts from the single-sample prepass,
        // which already holds the masked faces' depth (fs_depth_mask, the
        // same alpha test, the same vs_main): only the surface it kept
        // passes an `Equal` test, before the shader runs. A layer of grass,
        // hair or lace behind a nearer one, and every empty texel of a layer
        // in front of what shows through it, is then rejected before
        // eval_material and the lights, so each pixel is shaded once, as
        // Firestorm's deferred pass lights it once (#1696, #3442).
        // Written again, the depth turned that early test off (a shader that
        // can discard and writes depth is tested after it runs), and each
        // layer was lit in turn. With MSAA the masked faces are not in that
        // depth (alpha to coverage) and write it as before.
        // AURORA_MASK_DEPTH=write|test restores the old states for A/B.
        let (mask_depth_write, mask_depth_compare) = mask_depth().state(samples);
        let mask = fold_pipe(
            pipeline_fold::Slot::Mask,
            PipeDesc {
                a2c: samples > 1,
                depth_write: mask_depth_write,
                depth_compare: mask_depth_compare,
                gbuf,
                albedo,
                constants: &a2c,
                ..base("mask", "vs_main", g("fs_mask", "fs_mask_g"))
            },
        );
        let mask_2s = fold_pipe(
            pipeline_fold::Slot::Mask2s,
            PipeDesc {
                a2c: samples > 1,
                depth_write: mask_depth_write,
                depth_compare: mask_depth_compare,
                cull: None,
                gbuf,
                albedo,
                constants: &a2c,
                ..base("mask 2s", "vs_main", g("fs_mask", "fs_mask_g"))
            },
        );
        // pass B
        let hardware_water_depth = device.features().contains(wgpu::Features::DEPTH_CLIP_CONTROL);
        log::info!(
            "water interface depth clamp: {}",
            if hardware_water_depth { "hardware" } else { "portable" }
        );
        let water = pipe(PipeDesc {
            cull: None,
            blend: Some(premultiplied()),
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            unclipped_depth: hardware_water_depth,
            ..base("water", "vs_water", "fs_water")
        });
        let water_unclipped = (!hardware_water_depth).then(|| {
            pipe(PipeDesc {
                cull: None,
                blend: Some(premultiplied()),
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Greater,
                ..base("portable water depth clamp", "vs_water_unclipped", "fs_water_unclipped")
            })
        });
        // LLDrawPoolWaterExclusion::render: water wins until a nearer,
        // front-facing exclusion surface replaces it. Independent of scene depth.
        let water_mask = pipe(PipeDesc {
            format: Some(wgpu::TextureFormat::R8Unorm),
            samples: 1,
            cull: None,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("water mask", "vs_water_unclipped", "fs_water_mask")
        });
        let water_exclusion = pipe(PipeDesc {
            format: Some(wgpu::TextureFormat::R8Unorm),
            samples: 1,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("water exclusion", "vs_main", "fs_water_exclusion")
        });
        // LLDrawPoolAlpha "glow suppression": blended faces scale the glow
        // behind them by (1 - alpha)
        let suppress = wgpu::BlendState {
            color: premultiplied().color,
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let blend_discard = BlendDiscard::from_env();
        // LLDrawPoolAlpha::renderAlpha disables culling for double-sided
        // glTF materials. Only those runs select the unculled twin; ordinary
        // hair/clothing keeps hardware culling instead of discarding its backs.
        let sided_pipe = |desc: PipeDesc| {
            std::array::from_fn(|side| {
                pipe(PipeDesc {
                    cull: blend_cull(side != 0),
                    ..desc
                })
            })
        };
        let blend_pipe = |label: &'static str, early: bool, depth_write: bool, clip: f64, depth_compare| {
            sided_pipe(PipeDesc {
                blend: Some(suppress),
                write_mask: wgpu::ColorWrites::ALL,
                depth_write,
                depth_compare,
                constants: &[("BLEND_EARLY_DISCARD", if early { 1.0 } else { 0.0 }), ("WATER_CLIP", clip)],
                ..base(label, "vs_main", "fs_blend")
            })
        };
        // The blended faces of static objects pass equal depths, as the
        // Legacy Viewer's alpha pass (LLDrawPoolAlpha::renderAlpha,
        // LLGLDepthTest's GL_LEQUAL): a blended face lying exactly on an
        // opaque face of the same mesh (a dirt track over a road's grass
        // base, a decal) shows over it (#3059). The same vertex shader
        // (`@invariant` position) gives both the very same depth.
        let static_compare = wgpu::CompareFunction::GreaterEqual;
        let blend = blend_pipe("blend", blend_discard != BlendDiscard::Late, false, 1.0, static_compare);
        let blend_late =
            (blend_discard == BlendDiscard::Alternate).then(|| blend_pipe("blend late discard", false, false, 1.0, static_compare));
        // LLDrawPoolAlpha::forwardRender(true): rigged alpha writes depth
        // (fragments under 1/255 of alpha are dropped, as minimum_alpha)
        let blend_depth = blend_pipe("blend rigged", true, true, 1.0, wgpu::CompareFunction::Greater);
        // POOL_ALPHA_PRE_WATER: the blended faces under the water, before it,
        // their part on the far side of the surface. The Legacy Viewer
        // writes their depth as it draws them ("needed for accurate water
        // fog", lldrawpoolalpha.cpp), so a faint layer sorted behind the
        // ones it covers (two sheets crossing each other, a wide one over
        // small ones) cuts them out along its triangles. Here the colour
        // writes no depth and every layer blends; the depth the water's
        // refraction and fog need is written once they are all drawn
        // (`blend_under_depth_ss`, `blend_under_depth_msaa`)
        let blend_under = blend_pipe("blend under water", true, false, 2.0, static_compare);
        // The rigged faces' depth only where at least half covered
        // (fs_depth_contact): a soft fringe no longer hides the glass behind
        // it (#556). Before their colour with `RiggedBlendDepth::HalfCovered`
        // (blend_depth_color, depth tested, nothing written), after it with
        // `Layered` (#935)
        let blend_depth_mask = sided_pipe(PipeDesc {
            fs: Some("fs_depth_contact"),
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
            depth_write: true,
            depth_compare: wgpu::CompareFunction::Greater,
            constants: &[("WATER_CLIP", 1.0)],
            ..base("blend rigged depth", "vs_main", "fs_blend")
        });
        // `RiggedBlendDepth::Runs`: their depth where nearly opaque
        // (fs_depth_opaque), before any of their colour (#935)
        let blend_depth_opaque = sided_pipe(PipeDesc {
            fs: Some("fs_depth_opaque"),
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
            depth_write: true,
            depth_compare: wgpu::CompareFunction::Greater,
            constants: &[("WATER_CLIP", 1.0)],
            ..base("blend rigged opaque depth", "vs_main", "fs_blend")
        });
        let blend_depth_color = sided_pipe(PipeDesc {
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            constants: &[("BLEND_EARLY_DISCARD", 1.0), ("WATER_CLIP", 1.0)],
            ..base("blend rigged colour", "vs_main", "fs_blend")
        });
        // `RiggedBlendDepth::Split` (#935): first the texels at least half
        // covered, each writing its depth as it is drawn, as the Legacy
        // Viewer's rigged alpha pass does from 1/255 (LLDrawPoolAlpha::
        // forwardRender(true), LEQUAL); then the fainter ones over them,
        // depth tested, writing nothing
        let blend_depth_solid = sided_pipe(PipeDesc {
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            constants: &[("BLEND_EARLY_DISCARD", 1.0), ("BLEND_SPLIT", 1.0), ("WATER_CLIP", 1.0)],
            ..base("blend rigged solid", "vs_main", "fs_blend")
        });
        let blend_depth_fringe = sided_pipe(PipeDesc {
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            constants: &[("BLEND_EARLY_DISCARD", 1.0), ("BLEND_SPLIT", 2.0), ("WATER_CLIP", 1.0)],
            ..base("blend rigged fringe", "vs_main", "fs_blend")
        });
        // `RiggedBlendDepth::Layers` (#1300): after an object's fringes,
        // their depth from 1/255 (MINIMUM_ALPHA), so that what is drawn
        // after them and behind them is hidden, as in the Legacy Viewer
        let blend_depth_fringe_depth = sided_pipe(PipeDesc {
            fs: Some("fs_depth_contact"),
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
            depth_write: true,
            depth_compare: wgpu::CompareFunction::Greater,
            constants: &[("DEPTH_CONTACT_ALPHA", 0.004), ("WATER_CLIP", 1.0)],
            ..base("blend rigged fringe depth", "vs_main", "fs_blend")
        });
        // `RiggedBlendDepth::Exact` (blend_exact.rs): the fronts of the
        // blended fragments in group 3, written by the first pass and read
        // by the second. Both pass equal depths and write none, as `blend`.
        let order_layouts = crate::blend_exact::layouts(device);
        let [vis_layout, exact_layout] = order_layouts.each_ref().map(|lists| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("scene with the blend order fronts"),
                bind_group_layouts: &[Some(frame_layout), Some(records_layout), Some(tex_layout), Some(lists)],
                immediate_size: 0,
            })
        });
        let order_sided = |desc: PipeDesc| -> [pipeline_batch::Slot; 2] {
            std::array::from_fn(|side| {
                batch.add(
                    &module,
                    &vis_layout,
                    PipeDesc {
                        cull: blend_cull(side != 0),
                        ..desc
                    },
                )
            })
        };
        // a sum
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let haze_blend = crate::blend_exact::once_blend();
        let once = PipeDesc {
            blend: Some(haze_blend),
            write_mask: wgpu::ColorWrites::ALL,
            format: Some(crate::blend_exact::HAZE_FORMAT),
            range: Some((Some(crate::blend_exact::range_blend()), wgpu::ColorWrites::ALL)),
            samples: 1,
            depth_write: false,
            depth_compare: static_compare,
            constants: &[("WATER_CLIP", 1.0)],
            ..base("blend once", "vs_main", "fs_blend_once")
        };
        let blend_once = order_sided(once);
        for (side, slot) in [pipeline_fold::Slot::BlendOnce, pipeline_fold::Slot::BlendOnce2s]
            .into_iter()
            .enumerate()
        {
            let sided = PipeDesc {
                cull: blend_cull(side != 0),
                ..once
            };
            fold.note(slot, &module, &vis_layout, sided);
        }
        let blend_cut = batch.add(
            &module,
            &vis_layout,
            PipeDesc {
                vb: Vb::None,
                cull: None,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
                format: Some(crate::blend_exact::HAZE_FORMAT),
                range: Some((None, wgpu::ColorWrites::empty())),
                samples: 1,
                depth_write: true,
                depth_compare: wgpu::CompareFunction::Greater,
                ..base("blend cut", "vs_sky", "fs_blend_cut")
            },
        );
        // over the screen, whatever the depth
        let screen = |label: &'static str, fs: &'static str, blend: wgpu::BlendState, write_mask: wgpu::ColorWrites| {
            batch.add(
                &module,
                &exact_layout,
                PipeDesc {
                    vb: Vb::None,
                    cull: None,
                    blend: Some(blend),
                    write_mask,
                    depth_write: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    ..base(label, "vs_sky", fs)
                },
            )
        };
        // the light of the blended fragments over what is drawn so far,
        // colour and glow, which they dim by what they stop (the alpha)
        let over = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let blend_over = screen("blend over", "fs_blend_over", over, wgpu::ColorWrites::ALL);
        let summed = wgpu::BlendState { color: add, alpha: add };
        let blend_glow = screen("blend glow", "fs_blend_glow", summed, wgpu::ColorWrites::ALPHA);
        let blend_both = device.features().contains(crate::blend_exact::TWO_SOURCES).then(|| {
            screen(
                "blend both",
                "fs_blend_both",
                crate::blend_exact::both_blend(),
                wgpu::ColorWrites::ALL,
            )
        });
        let particles = pipe(PipeDesc {
            vb: Vb::Particle,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("particles", "vs_particle", "fs_particle")
        });
        let water_particles = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("water droplets and bubbles", "vs_water_particle", "fs_water_particle")
        });
        let water_particles_under = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("submerged water particles", "vs_water_particle", "fs_water_particle_under")
        });
        let rain = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            constants: rain_constants(),
            ..base("rain", "vs_rain", "fs_rain")
        });
        let debris = pipe(PipeDesc {
            vb: Vb::Debris,
            cull: None,
            write_mask: wgpu::ColorWrites::COLOR,
            // (drawn with the rain, whose pass reads the depth only: sparse
            // cards, rarely over each other)
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("debris", "vs_debris", "fs_debris")
        });
        let rain_splash = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("rain splashes", "vs_rain_splash", "fs_rain_splash")
        });
        let snow_mesh = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::Greater,
            constants: rain_constants(),
            ..base("deep snow", "vs_snow_mesh", "fs_snow_mesh")
        });
        let rain_wet_update = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba32Float),
            depth_format: None,
            ..base("rain wetness", "vs_rain_wet", "fs_rain_wet_update")
        });
        // the footprints, each its quad, the deepest kept where they meet
        let deepest = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let snow_trail_update = pipe(PipeDesc {
            vb: Vb::Print,
            cull: None,
            blend: Some(wgpu::BlendState {
                color: deepest,
                alpha: deepest,
            }),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rg16Float),
            depth_format: None,
            ..base("snow footprints", "vs_snow_print", "fs_snow_print")
        });
        let snow_base = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba32Float),
            depth_format: None,
            ..base("snow base", "vs_rain_wet", "fs_snow_base")
        });
        let snow_points = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba32Float),
            gbuf: Some(wgpu::TextureFormat::Rgba32Float),
            depth_format: None,
            ..base("snow points", "vs_rain_wet", "fs_snow_points")
        });
        let snow_cells = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba32Float),
            depth_format: None,
            ..base("snow cells", "vs_rain_wet", "fs_snow_cells")
        });
        let snow_point_shape = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            samples: 1,
            format: Some(wgpu::TextureFormat::Rgba32Float),
            gbuf: Some(wgpu::TextureFormat::Rgba32Float),
            depth_format: None,
            ..base("snow point shape", "vs_rain_wet", "fs_snow_point_shape")
        });
        let rain_far = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            ..base("distant rain", "vs_rain_wet", "fs_rain_far")
        });
        let rain_wet = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            blend: Some(suppress),
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            constants: rain_constants(),
            ..base("rain wet ground", "vs_rain_wet", "fs_rain_wet")
        });
        // the same reading the screen-space reflections' G-buffer (group 3),
        // and the bindless textures (group 2: the lying snow's detail; the
        // pipeline is invalid without them, and every frame that sets it
        // fails)
        let rain_wet_g = ssr.then(|| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("rain wet ground (G-buffer)"),
                bind_group_layouts: &[Some(frame_layout), None, Some(tex_layout), Some(gbuf_layout)],
                immediate_size: 0,
            });
            make_pipeline(
                device,
                &module,
                &pl,
                PipeDesc {
                    vb: Vb::None,
                    cull: None,
                    blend: Some(suppress),
                    write_mask: wgpu::ColorWrites::ALL,
                    depth_write: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    constants: rain_constants(),
                    ..base("rain wet ground (G-buffer)", "vs_rain_wet", "fs_rain_wet_g")
                },
            )
        });
        // LLDrawPoolGlow: glow faces again, adding texture alpha x glow to
        // the scene alpha only (depth tested, pulled toward the camera)
        let glow_desc = |label: &'static str, constants: &'static [(&'static str, f64)]| PipeDesc {
            cull: None,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            write_mask: wgpu::ColorWrites::ALPHA,
            depth_write: false,
            // same vertex shader as the scene pass: equal depths pass without
            // the polygon offset LL needs, which let layered clothes 1-2 mm
            // under the visible one add their glow too
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            constants,
            ..base(label, "vs_main", "fs_glow")
        };
        let glow = pipe(glow_desc("glow", &[]));
        // the blended faces drawn after the water: their glow clipped to the
        // camera's side like their colour (`blend_pipe`, WATER_CLIP 1)
        let glow_water = pipe(glow_desc("glow above water", &[("WATER_CLIP", 1.0)]));
        // opaque glowing faces: mesh bodies stack coplanar layers that all pass
        // the depth test; keep the strongest glow instead of their sum
        let glow_max = pipe(PipeDesc {
            cull: None,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Max,
                },
            }),
            write_mask: wgpu::ColorWrites::ALPHA,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            ..base("glow max", "vs_main", "fs_glow")
        });
        let glow_suppress = pipe(PipeDesc {
            cull: None,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            write_mask: wgpu::ColorWrites::ALPHA,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            ..base("glow suppress", "vs_main", "fs_glow_suppress")
        });
        // debug overlays: flat translucent colors over the scene, depth tested
        let alpha_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let debug = |label: &'static str, constants: &'static [(&'static str, f64)], line: bool| {
            pipe(PipeDesc {
                cull: None,
                blend: Some(alpha_blend),
                write_mask: wgpu::ColorWrites::COLOR,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::GreaterEqual,
                constants,
                polygon_line: line,
                unclipped_depth: false,
                ..base(label, "vs_main", "fs_debug_flat")
            })
        };
        let land_overlay = pipe(PipeDesc {
            cull: None,
            blend: Some(alpha_blend),
            write_mask: wgpu::ColorWrites::COLOR,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            ..base("parcel overlays", "vs_land_overlay", "fs_land_overlay")
        });
        let debug_red = debug(
            "debug red",
            &[("debug_r", 1.0), ("debug_g", 0.0), ("debug_b", 0.0), ("debug_a", 0.35)],
            false,
        );
        let debug_blue = debug(
            "debug blue",
            &[("debug_r", 0.0), ("debug_g", 0.2), ("debug_b", 1.0), ("debug_a", 0.35)],
            false,
        );
        // Dev Toolbox R3 (pass per face): opaque faces and hidden ones
        let debug_green = debug(
            "debug green",
            &[("debug_r", 0.1), ("debug_g", 0.85), ("debug_b", 0.3), ("debug_a", 0.3)],
            false,
        );
        let debug_yellow = debug(
            "debug yellow",
            &[("debug_r", 1.0), ("debug_g", 0.85), ("debug_b", 0.1), ("debug_a", 0.45)],
            false,
        );
        let debug_wire = device.features().contains(wgpu::Features::POLYGON_MODE_LINE).then(|| {
            debug(
                "debug wire",
                &[("debug_r", 0.37), ("debug_g", 0.92), ("debug_b", 0.83), ("debug_a", 0.55)],
                true,
            )
        });
        let line_mode = device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
        let physics_fill = pipe(PipeDesc {
            cull: Some(wgpu::Face::Back),
            blend: Some(alpha_blend),
            write_mask: wgpu::ColorWrites::COLOR,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            depth_bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.0,
                clamp: 0.0,
            },
            constants: &[("debug_r", 0.15), ("debug_g", 0.8), ("debug_b", 0.35), ("debug_a", 0.5)],
            ..base("selected physics shape", "vs_main", "fs_debug_flat")
        });
        let physics_wire = line_mode.then(|| {
            debug(
                "selected physics triangles",
                &[("debug_r", 0.05), ("debug_g", 0.3), ("debug_b", 0.1), ("debug_a", 0.8)],
                true,
            )
        });
        let selection_wire = |format, samples| {
            [
                (line_mode, ObjectHighlight::Wire, "fs_debug_flat"),
                (barycentric_wire, ObjectHighlight::BarycentricWire, "fs_selection_wire"),
            ]
            .map(|(supported, kind, fragment)| {
                supported.then(|| {
                    [
                        (
                            "select child wire",
                            &[("debug_r", 0.3), ("debug_g", 0.6), ("debug_b", 0.9), ("debug_a", 0.4)][..],
                        ),
                        (
                            "select root wire",
                            &[("debug_r", 1.0), ("debug_g", 1.0), ("debug_b", 0.0), ("debug_a", 0.4)][..],
                        ),
                    ]
                    .map(|(label, constants)| {
                        pipe(object_highlight_desc(
                            PipeDesc {
                                format: Some(format),
                                samples,
                                blend: Some(alpha_blend),
                                constants,
                                ..base(label, "vs_main", fragment)
                            },
                            kind,
                        ))
                    })
                })
            })
        };
        let select_wire = selection_wire(HDR_FORMAT, samples);
        let hud_select_wire = selection_wire(surface_format, 1);
        // Coverage of the selected material faces, including closed and
        // disconnected surfaces, drawn with the same posed vertices as depth.
        let selection_mask = pipe(PipeDesc {
            cull: None,
            samples: 1,
            format: Some(wgpu::TextureFormat::R8Unorm),
            depth_write: false,
            write_mask: wgpu::ColorWrites::RED,
            depth_bias: wgpu::DepthBiasState {
                constant: 1,
                slope_scale: 0.0,
                clamp: 0.0,
            },
            ..base("selected face coverage", "vs_main", "fs_selection_mask")
        });
        let outline_ids = |label, fs, format, write_mask, kind| {
            pipe(object_highlight_desc(
                PipeDesc {
                    samples: 1,
                    format: Some(format),
                    write_mask,
                    ..base(label, "vs_main", fs)
                },
                kind,
            ))
        };
        let prim_outline_root = outline_ids(
            "selected root prim ID",
            "fs_prim_outline_root",
            wgpu::TextureFormat::R32Uint,
            wgpu::ColorWrites::RED,
            ObjectHighlight::SolidMask,
        );
        let prim_outline_child = outline_ids(
            "selected child prim ID",
            "fs_prim_outline_child",
            wgpu::TextureFormat::R32Uint,
            wgpu::ColorWrites::RED,
            ObjectHighlight::SolidMask,
        );
        let transparent_prim_outlines = [
            wgpu::ColorWrites::RED,
            wgpu::ColorWrites::GREEN,
            wgpu::ColorWrites::BLUE,
            wgpu::ColorWrites::ALPHA,
        ]
        .map(|channel| {
            ["fs_prim_outline_transparent_root", "fs_prim_outline_transparent_child"].map(|fs| {
                outline_ids(
                    "transparent selected prim",
                    fs,
                    wgpu::TextureFormat::Rgba8Uint,
                    channel,
                    ObjectHighlight::LayerMask,
                )
            })
        });
        // The face-select pattern (LLPipeline::renderSelectedFaces) of the
        // world's faces: blended into the HDR scene like the debug overlays,
        // before exposure, tone mapping and gamma, as LL's renderHighlights
        // runs in renderGeomPostDeferred, before renderFinalize. The scene
        // alpha (the glow) is left alone.
        let selection_pattern_hdr = pipe(PipeDesc {
            cull: None,
            blend: Some(alpha_blend),
            write_mask: wgpu::ColorWrites::COLOR,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            ..base("selected face pattern", "vs_main", "fs_selection_pattern_hdr")
        });
        // The HUDs' pattern: blended over the finished HUD image in the
        // surface format (LL draws the HUDs after renderFinalize), with the
        // coverage pass's depth state.
        let selection_pattern = pipe(PipeDesc {
            cull: None,
            samples: 1,
            format: Some(surface_format),
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            depth_bias: wgpu::DepthBiasState {
                constant: 1,
                slope_scale: 0.0,
                clamp: 0.0,
            },
            constants: &hud_constants,
            ..base("selected HUD face pattern", "vs_main", "fs_selection_pattern")
        });
        // The poser's hovered part: the subject's skinned faces kept where
        // their weights are the part's joints (`vs_part_mask`)
        let part_mask = pipe(overlay_depth_desc(
            base("poser part coverage", "vs_part_mask", "fs_part_mask"),
            wgpu::TextureFormat::Rg8Unorm,
            wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN,
        ));
        let part_pick = pipe(overlay_depth_desc(
            base("poser part pick", "vs_part_pick", "fs_part_pick"),
            crate::part_pick::FORMAT,
            wgpu::ColorWrites::RED,
        ));
        // LiveMesh's Fit lab (fit_clip.rs), on the main pass's posed
        // vertices: the garment's nearest outer surface in a depth of its
        // own, then the body where it is the scene's visible surface (the
        // scene's depth read only, with the part passes' bias)
        let fit_garment = pipe(PipeDesc {
            cull: None,
            samples: 1,
            format: None,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("fit lab garment depth", "vs_part_mask", "fs_fit_garment")
        });
        let fit_body = pipe(PipeDesc {
            cull: None,
            samples: 1,
            format: Some(wgpu::TextureFormat::R8Unorm),
            depth_write: false,
            write_mask: wgpu::ColorWrites::RED,
            depth_bias: OVERLAY_DEPTH_BIAS,
            ..base("fit lab body coverage", "vs_part_mask", "fs_fit_body")
        });
        let ssr_pipes = ssr.then(|| {
            let src = format!("{}\n{}", common_shader_for(paths), include_str!("shaders/ssr.wgsl"));
            let m = crate::shader_prune::create_shader_module(device, "ssr", &src);
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("ssr"),
                bind_group_layouts: &[Some(frame_layout), None, None, Some(gbuf_layout)],
                immediate_size: 0,
            });
            let composite = |label: &'static str, fs: &'static str| {
                make_pipeline(
                    device,
                    &m,
                    &pl,
                    PipeDesc {
                        vb: Vb::None,
                        cull: None,
                        blend: Some(premultiplied()),
                        depth_write: false,
                        depth_compare: wgpu::CompareFunction::Always,
                        ..base(label, "vs_ssr", fs)
                    },
                )
            };
            // (on a device that can trace: the option is turned on at any
            // time)
            let traced = device
                .features()
                .contains(crate::rt_shadows::FEATURES)
                .then(|| composite("ssr traced", "fs_ssr_rt"));
            (composite("ssr", "fs_ssr"), traced)
        });
        let (ssr_pipe, ssr_rt) = match ssr_pipes {
            Some((a, b)) => (Some(a), b),
            None => (None, None),
        };
        // depth prepass (single sample)
        let pre = |label: &'static str, vs: &'static str, fs: Option<&'static str>, cull: Option<wgpu::Face>| {
            pipe(PipeDesc {
                label,
                vs,
                fs,
                cull,
                samples: 1,
                format: None,
                depth_compare: wgpu::CompareFunction::Greater,
                ..base(label, vs, "fs_opaque")
            })
        };
        let pre_opaque = pre("prepass", "vs_depth", None, Some(wgpu::Face::Back));
        let pre_opaque_2s = pre("prepass 2s", "vs_depth", None, None);
        let pre_portal = pre("prepass portal", "vs_depth", Some("fs_depth_portal"), Some(wgpu::Face::Back));
        let pre_portal_2s = pre("prepass portal 2s", "vs_depth", Some("fs_depth_portal"), None);
        let pre_mask = pre("prepass mask", "vs_main", Some("fs_depth_mask"), Some(wgpu::Face::Back));
        let pre_mask_2s = pre("prepass mask 2s", "vs_main", Some("fs_depth_mask"), None);
        let pre_terrain = pre("terrain depth", "vs_terrain_pbr", Some("fs_terrain_depth"), Some(wgpu::Face::Back));
        let pre_terrain_msaa = (samples > 1).then(|| {
            pipe(PipeDesc {
                format: None,
                depth_compare: wgpu::CompareFunction::Greater,
                ..base("terrain msaa depth", "vs_terrain_pbr", "fs_terrain_depth")
            })
        });
        // both sides: a double-sided blended face casts either way, the
        // nearer one keeps the depth. (DEPTH_FACE_CULL, here and in the
        // three pipelines of the occlusion's depth below: the faces too
        // faint for any of their texels to be written are left out before
        // they are rasterized, object.wgsl `depth_contact_none`.)
        let pre_contact = std::array::from_fn(|side| {
            pipe(PipeDesc {
                fs: Some("fs_depth_occlusion"),
                cull: blend_cull(side != 0),
                samples: 1,
                format: None,
                depth_compare: wgpu::CompareFunction::Greater,
                constants: &[("DEPTH_FACE_CULL", 1.0)],
                ..base("prepass contact", "vs_main", "fs_opaque")
            })
        });
        let pre_solid = std::array::from_fn(|side| {
            pipe(PipeDesc {
                fs: Some("fs_depth_contact"),
                cull: blend_cull(side != 0),
                samples: 1,
                format: None,
                depth_compare: wgpu::CompareFunction::Greater,
                constants: &[
                    ("DEPTH_CONTACT_ALPHA", SCREEN_SOLID_ALPHA),
                    ("TRACE_RECEIVER_PASS", 1.0),
                    ("DEPTH_FACE_CULL", 1.0),
                ],
                ..base("prepass solid", "vs_main", "fs_opaque")
            })
        });
        // the depth of the blended faces under the water, drawn after their
        // colour: into the single-sampled scene depth the water samples for
        // its refraction and its shallow-water fade, and with MSAA into the
        // multisampled one too, which what is drawn after the water tests
        // (culled as their colour pass: a face seen from behind, which draws
        // no colour, must not give the water a depth either). Only where a
        // face is at least half covered (DEPTH_CONTACT_ALPHA's default), not
        // from 1/255 as LLDrawPoolAlpha::forwardRender writes it
        // (indra/newview/lldrawpoolalpha.cpp, "needed for accurate water
        // fog"): the fog no longer reads this depth (common.wgsl
        // water_fogs_source), and a faint sheet just under the surface,
        // foam or a caustic, would take the water's reflection away over
        // its whole shape (waterF.glsl's `fade`), which showed its triangles
        // wherever it crossed the water plane
        let under_depth = |label: &'static str, samples: u32| {
            sided_pipe(PipeDesc {
                fs: Some("fs_depth_contact"),
                samples,
                format: None,
                depth_compare: wgpu::CompareFunction::Greater,
                constants: &[("WATER_CLIP", 2.0)],
                ..base(label, "vs_main", "fs_opaque")
            })
        };
        let blend_under_depth_ss = under_depth("blend under water depth", 1);
        let blend_under_depth_msaa = (samples > 1).then(|| under_depth("blend under water msaa depth", samples));
        // the same with GTAO's mesh normals (gtao.rs)
        let pre_n = |label: &'static str, vs: &'static str, fs: &'static str, cull: Option<wgpu::Face>| {
            pipe(PipeDesc {
                cull,
                samples: 1,
                format: Some(crate::gtao::NORMAL_FORMAT),
                write_mask: wgpu::ColorWrites::ALL,
                depth_compare: wgpu::CompareFunction::Greater,
                ..base(label, vs, fs)
            })
        };
        let pre_normal = [
            pre_n("prepass normals", "vs_depth_normal", "fs_depth_normal", Some(wgpu::Face::Back)),
            pre_n("prepass normals 2s", "vs_depth_normal", "fs_depth_normal", None),
            pre_n(
                "prepass mask normals",
                "vs_depth_mask_normal",
                "fs_depth_mask_normal",
                Some(wgpu::Face::Back),
            ),
            pre_n("prepass mask normals 2s", "vs_depth_mask_normal", "fs_depth_mask_normal", None),
        ];
        let pre_terrain_normal = pre_n(
            "terrain depth normals",
            "vs_terrain_pbr",
            "fs_terrain_depth_normal",
            Some(wgpu::Face::Back),
        );
        let pre_normal_portal = [
            pre_n(
                "prepass portal normals",
                "vs_depth_mask_normal",
                "fs_depth_portal_normal",
                Some(wgpu::Face::Back),
            ),
            pre_n("prepass portal normals 2s", "vs_depth_mask_normal", "fs_depth_portal_normal", None),
        ];
        let pre_contact_normal = std::array::from_fn(|side| {
            pipe(PipeDesc {
                cull: blend_cull(side != 0),
                samples: 1,
                format: Some(crate::gtao::NORMAL_FORMAT),
                write_mask: wgpu::ColorWrites::ALL,
                depth_compare: wgpu::CompareFunction::Greater,
                constants: &[
                    ("DEPTH_CONTACT_ALPHA", SCREEN_BLEND_ALPHA),
                    ("TRACE_RECEIVER_PASS", 1.0),
                    ("DEPTH_FACE_CULL", 1.0),
                ],
                ..base("prepass contact normals", "vs_depth_mask_normal", "fs_depth_contact_normal")
            })
        });
        let pre_sky_layer =
            std::array::from_fn(|side| pre_n("rt sky layer", "vs_depth_mask_normal", "fs_sky_layer", blend_cull(side != 0)));
        let pre_solid_normal = std::array::from_fn(|side| {
            pipe(PipeDesc {
                cull: blend_cull(side != 0),
                samples: 1,
                format: Some(crate::gtao::NORMAL_FORMAT),
                write_mask: wgpu::ColorWrites::ALL,
                depth_compare: wgpu::CompareFunction::Greater,
                constants: &[
                    ("DEPTH_CONTACT_ALPHA", SCREEN_SOLID_ALPHA),
                    ("TRACE_RECEIVER_PASS", 1.0),
                    ("DEPTH_FACE_CULL", 1.0),
                ],
                ..base("prepass solid normals", "vs_depth_mask_normal", "fs_depth_contact_normal")
            })
        });
        let fsr_blend_normal = std::array::from_fn(|side| {
            pipe(PipeDesc {
                cull: blend_cull(side != 0),
                samples: 1,
                format: Some(crate::gtao::NORMAL_FORMAT),
                write_mask: wgpu::ColorWrites::ALL,
                depth_compare: wgpu::CompareFunction::Greater,
                constants: &[("DEPTH_CONTACT_ALPHA", FSR_BLEND_ALPHA)],
                ..base("fsr blended faces motion", "vs_depth_mask_normal", "fs_depth_contact_normal")
            })
        });
        let rr_blend = albedo.then(|| {
            std::array::from_fn(|side| {
                pipe(PipeDesc {
                    cull: blend_cull(side != 0),
                    samples: 1,
                    format: Some(crate::gtao::NORMAL_FORMAT),
                    write_mask: wgpu::ColorWrites::ALL,
                    depth_compare: wgpu::CompareFunction::Greater,
                    constants: &[("DEPTH_CONTACT_ALPHA", SCREEN_BLEND_ALPHA)],
                    ..base("dlss rr blended faces", "vs_depth_mask_normal", "fs_depth_rr_face")
                })
            })
        });
        let pre_msaa = (samples > 1).then(|| {
            let msaa = |label: &'static str, cull: Option<wgpu::Face>, clipped: bool| {
                pipe(PipeDesc {
                    fs: clipped.then_some("fs_depth_portal"),
                    cull,
                    format: None,
                    depth_compare: wgpu::CompareFunction::Greater,
                    ..base(label, "vs_depth", "fs_opaque")
                })
            };
            [
                [
                    msaa("prepass msaa", Some(wgpu::Face::Back), false),
                    msaa("prepass msaa 2s", None, false),
                ],
                [
                    msaa("prepass msaa portal", Some(wgpu::Face::Back), true),
                    msaa("prepass msaa portal 2s", None, true),
                ],
            ]
        });
        // planar reflections (single sample; mirrored winding: no culling
        // here, fs_reflect keeps the side facing the mirrored camera)
        let refl = |label: &'static str, vs: &'static str, fs: &'static str, vb: Vb| {
            pipe(PipeDesc {
                vb,
                cull: None,
                samples: 1,
                depth_compare: wgpu::CompareFunction::Greater,
                ..base(label, vs, fs)
            })
        };
        let refl_sky = pipe(PipeDesc {
            vb: Vb::None,
            cull: None,
            samples: 1,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            ..base("reflection sky", "vs_sky", "fs_sky")
        });
        let refl_terrain = refl("reflection terrain", "vs_terrain", "fs_terrain", Vb::Mesh);
        let refl_terrain_pbr = refl("reflection terrain pbr", "vs_terrain_pbr", "fs_terrain_pbr", Vb::Mesh);
        // faces drawn under a pixel: record, depth and surface coordinates
        let pick_desc = |label: &'static str, cull: Option<wgpu::Face>| PipeDesc {
            cull,
            samples: 1,
            format: Some(crate::drawn_pick::FORMAT),
            write_mask: wgpu::ColorWrites::ALL,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base(label, "vs_pick", "fs_pick")
        };
        let pick = pipe(pick_desc("drawn pick", Some(wgpu::Face::Back)));
        let pick_terrain = pipe(PipeDesc {
            vs: "vs_terrain",
            fs: Some("fs_terrain_pick"),
            ..pick_desc("terrain pick", Some(wgpu::Face::Back))
        });
        let pick_terrain_mask = pipe(PipeDesc {
            vs: "vs_terrain_pbr",
            fs: Some("fs_terrain_pick_mask"),
            ..pick_desc("terrain mask pick", Some(wgpu::Face::Back))
        });
        let pick_2s = pipe(pick_desc("drawn pick 2s", None));
        let pick_visible = pipe(PipeDesc {
            fs: Some("fs_pick_visible"),
            ..pick_desc("visible pick", Some(wgpu::Face::Back))
        });
        let pick_left = pipe(PipeDesc {
            constants: &[("WORLD_LEFT_PICK", 1.0)],
            ..pick_desc("left world pick", Some(wgpu::Face::Back))
        });
        let pick_left_visible = pipe(PipeDesc {
            fs: Some("fs_pick_visible"),
            constants: &[("WORLD_LEFT_PICK", 1.0)],
            ..pick_desc("left visible world pick", Some(wgpu::Face::Back))
        });
        let pick_left_2s = pipe(PipeDesc {
            constants: &[("WORLD_LEFT_PICK", 1.0)],
            ..pick_desc("left world pick 2s", None)
        });
        let pick_overlay = pipe(PipeDesc {
            fs: Some("fs_pick_overlay"),
            ..pick_desc("transparency overlay pick", None)
        });
        let pick_mask = pipe(PipeDesc {
            fs: Some("fs_pick_mask"),
            ..pick_desc("mask interaction pick", Some(wgpu::Face::Back))
        });
        let pick_mask_2s = pipe(PipeDesc {
            fs: Some("fs_pick_mask"),
            ..pick_desc("mask interaction pick 2s", None)
        });
        let reflect_late = [("REFLECT_LATE_MASK", if reflect_late_mask() { 1.0 } else { 0.0 })];
        let refl_obj = pipe(PipeDesc {
            constants: &reflect_late,
            vb: Vb::Mesh,
            cull: None,
            samples: 1,
            depth_compare: wgpu::CompareFunction::Greater,
            ..base("reflection objects", "vs_main", "fs_reflect")
        });
        // the mirror's blended faces, as the main view's with
        // `RiggedBlendDepth::Write` (the Legacy Viewer's rule): the rigged
        // write their depth from 1/255 as they are drawn, the others only
        // read it; the reflection's alpha stays whole
        let refl_blend_desc = |label: &'static str, depth_write: bool, depth_compare| PipeDesc {
            vb: Vb::Mesh,
            cull: None,
            samples: 1,
            blend: Some(premultiplied()),
            depth_write,
            depth_compare,
            ..base(label, "vs_main", "fs_reflect_blend")
        };
        let refl_blend_rigged = pipe(refl_blend_desc("reflection blended rigged", true, wgpu::CompareFunction::Greater));
        let refl_blend = pipe(refl_blend_desc("reflection blended", false, wgpu::CompareFunction::GreaterEqual));
        let shadow_desc = |label, fs| PipeDesc {
            label,
            vs: "vs_shadow",
            fs,
            vb: Vb::Mesh,
            cull: None,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_write: true,
            depth_compare: wgpu::CompareFunction::LessEqual,
            a2c: false,
            samples: 1,
            format: None,
            gbuf: None,
            albedo: false,
            range: None,
            depth_format: Some(SHADOW_FORMAT),
            depth_bias: wgpu::DepthBiasState {
                constant: 2,
                // (the merge of two cascades makes up for it: shadow_merge.rs)
                slope_scale: crate::shadow_cull::SLOPE_BIAS,
                clamp: 0.0,
            },
            constants: &[],
            polygon_line: false,
            unclipped_depth: false,
        };
        let shadow = batch.add(&module, &shadow_pl, shadow_desc("shadow", Some("fs_shadow")));
        // opaque casters: `fs_shadow` discards nothing of them, so the same
        // vertex shader alone writes the same depth, without a texture read
        // per fragment
        let shadow_depth = batch.add(&module, &shadow_pl, shadow_desc("shadow depth", None));
        let shadow_terrain = batch.add(
            &module,
            &shadow_pl,
            PipeDesc {
                vs: "vs_shadow_terrain",
                ..shadow_desc("shadow terrain", Some("fs_shadow_terrain"))
            },
        );
        let level = wgpu::DepthBiasState {
            constant: 0,
            slope_scale: 0.0,
            clamp: 0.0,
        };
        let shelter = batch.add(
            &module,
            &shadow_pl,
            PipeDesc {
                depth_bias: level,
                ..shadow_desc("rain shelter", Some("fs_shadow"))
            },
        );
        // Aurora Weather's debris: the canopy map (debris.rs, `fs_canopy`):
        // the topmost surface, nearest the top first
        let canopy = batch.add(
            &module,
            &shadow_pl,
            PipeDesc {
                format: Some(crate::debris::CANOPY_FORMAT),
                depth_compare: wgpu::CompareFunction::Less,
                depth_bias: level,
                ..shadow_desc("debris canopy", Some("fs_canopy"))
            },
        );
        // (depth only, as the shelter map: its terrain pipeline draws the
        // ground into the same pass)
        let canopy_floor = batch.add(
            &module,
            &shadow_pl,
            PipeDesc {
                depth_bias: level,
                ..shadow_desc("debris floor", Some("fs_canopy_floor"))
            },
        );
        let shelter_terrain = batch.add(
            &module,
            &shadow_pl,
            PipeDesc {
                vs: "vs_shadow_terrain",
                depth_bias: level,
                ..shadow_desc("rain shelter terrain", Some("fs_shadow_terrain"))
            },
        );
        // Aurora Weather's fog: the shelter map's casters drawn into the
        // flow grid's solid cells (no depth; a stand-in target, its writes discarded with the pass)
        let voxel_layout = crate::fog::voxel_layout(device);
        let voxel_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fog walls"),
            bind_group_layouts: &[None, Some(records_layout), Some(tex_layout), Some(&voxel_layout)],
            immediate_size: 0,
        });
        let fog_voxel = batch.add(
            &module,
            &voxel_pl,
            PipeDesc {
                format: Some(wgpu::TextureFormat::R8Unorm),
                // (a write to it, discarded with the pass: a fragment shader
                // with nothing to write could be left out by a driver, and
                // its storage writes with it)
                write_mask: wgpu::ColorWrites::RED,
                depth_format: None,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                depth_bias: level,
                ..shadow_desc("fog walls", Some("fs_fog_voxel"))
            },
        );
        let post_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(post_layouts[0]), Some(post_layouts[1])],
            immediate_size: 0,
        });
        let post = batch.add(
            &post_module,
            &post_pl,
            PipeDesc {
                label: "post",
                vs: "vs_post",
                fs: Some("fs_post"),
                vb: Vb::None,
                cull: None,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                a2c: false,
                samples: 1,
                format: Some(surface_format),
                gbuf: None,
                albedo: false,
                range: None,
                depth_format: None,
                depth_bias: Default::default(),
                constants: &[],
                polygon_line: false,
                unclipped_depth: false,
            },
        );
        let mut done = batch.run(device);
        Pipelines {
            fold: fold.finish(pipeline_fold::foldable(&src), read),
            creation_preview: creation_preview.resolve(&mut done),
            physics_fill: physics_fill.resolve(&mut done),
            physics_wire: physics_wire.resolve(&mut done),
            hud_opaque: hud_opaque.resolve(&mut done),
            hud_blend: hud_blend.resolve(&mut done),
            hud_debug_red: hud_debug_red.resolve(&mut done),
            hud_debug_blue: hud_debug_blue.resolve(&mut done),
            sky: sky.resolve(&mut done),
            clouds_weather: clouds_weather.resolve(&mut done),
            terrain: terrain.resolve(&mut done),
            terrain_pbr: terrain_pbr.resolve(&mut done),
            pre_terrain: pre_terrain.resolve(&mut done),
            pre_terrain_normal: pre_terrain_normal.resolve(&mut done),
            pre_terrain_msaa: pre_terrain_msaa.resolve(&mut done),
            opaque: opaque.resolve(&mut done),
            opaque_2s: opaque_2s.resolve(&mut done),
            mask: mask.resolve(&mut done),
            mask_2s: mask_2s.resolve(&mut done),
            water: water.resolve(&mut done),
            water_unclipped: water_unclipped.resolve(&mut done),
            water_mask: water_mask.resolve(&mut done),
            water_exclusion: water_exclusion.resolve(&mut done),
            blend: blend.resolve(&mut done),
            blend_late: blend_late.resolve(&mut done),
            blend_depth: blend_depth.resolve(&mut done),
            blend_depth_mask: blend_depth_mask.resolve(&mut done),
            blend_depth_color: blend_depth_color.resolve(&mut done),
            blend_depth_opaque: blend_depth_opaque.resolve(&mut done),
            blend_depth_solid: blend_depth_solid.resolve(&mut done),
            blend_depth_fringe: blend_depth_fringe.resolve(&mut done),
            blend_depth_fringe_depth: blend_depth_fringe_depth.resolve(&mut done),
            blend_once: blend_once.resolve(&mut done),
            blend_cut: blend_cut.resolve(&mut done),
            blend_over: blend_over.resolve(&mut done),
            blend_glow: blend_glow.resolve(&mut done),
            blend_both: blend_both.resolve(&mut done),
            blend_under: blend_under.resolve(&mut done),
            blend_under_depth_ss: blend_under_depth_ss.resolve(&mut done),
            blend_under_depth_msaa: blend_under_depth_msaa.resolve(&mut done),
            particles: particles.resolve(&mut done),
            water_particles: water_particles.resolve(&mut done),
            water_particles_under: water_particles_under.resolve(&mut done),
            rain: rain.resolve(&mut done),
            debris: debris.resolve(&mut done),
            rain_wet: rain_wet.resolve(&mut done),
            rain_wet_g: rain_wet_g.resolve(&mut done),
            rain_splash: rain_splash.resolve(&mut done),
            snow_mesh: snow_mesh.resolve(&mut done),
            rain_far: rain_far.resolve(&mut done),
            rain_wet_update: rain_wet_update.resolve(&mut done),
            snow_trail_update: snow_trail_update.resolve(&mut done),
            snow_base: snow_base.resolve(&mut done),
            snow_points: snow_points.resolve(&mut done),
            snow_cells: snow_cells.resolve(&mut done),
            snow_point_shape: snow_point_shape.resolve(&mut done),
            glow: glow.resolve(&mut done),
            glow_water: glow_water.resolve(&mut done),
            glow_max: glow_max.resolve(&mut done),
            glow_suppress: glow_suppress.resolve(&mut done),
            debug_red: debug_red.resolve(&mut done),
            land_overlay: land_overlay.resolve(&mut done),
            debug_blue: debug_blue.resolve(&mut done),
            debug_green: debug_green.resolve(&mut done),
            debug_yellow: debug_yellow.resolve(&mut done),
            debug_wire: debug_wire.resolve(&mut done),
            select_wire: select_wire.resolve(&mut done),
            hud_select_wire: hud_select_wire.resolve(&mut done),
            selection_mask: selection_mask.resolve(&mut done),
            prim_outline_root: prim_outline_root.resolve(&mut done),
            prim_outline_child: prim_outline_child.resolve(&mut done),
            transparent_prim_outlines: transparent_prim_outlines.resolve(&mut done),
            selection_pattern: selection_pattern.resolve(&mut done),
            selection_pattern_hdr: selection_pattern_hdr.resolve(&mut done),
            part_mask: part_mask.resolve(&mut done),
            part_pick: part_pick.resolve(&mut done),
            fit_garment: fit_garment.resolve(&mut done),
            fit_body: fit_body.resolve(&mut done),
            ssr: ssr_pipe.resolve(&mut done),
            ssr_rt: ssr_rt.resolve(&mut done),
            pre_opaque: pre_opaque.resolve(&mut done),
            pre_opaque_2s: pre_opaque_2s.resolve(&mut done),
            pre_portal: pre_portal.resolve(&mut done),
            pre_portal_2s: pre_portal_2s.resolve(&mut done),
            pre_mask: pre_mask.resolve(&mut done),
            pre_mask_2s: pre_mask_2s.resolve(&mut done),
            pre_normal: pre_normal.resolve(&mut done),
            pre_normal_portal: pre_normal_portal.resolve(&mut done),
            pre_contact: pre_contact.resolve(&mut done),
            pre_contact_normal: pre_contact_normal.resolve(&mut done),
            pre_sky_layer: pre_sky_layer.resolve(&mut done),
            pre_solid: pre_solid.resolve(&mut done),
            pre_solid_normal: pre_solid_normal.resolve(&mut done),
            fsr_blend_normal: fsr_blend_normal.resolve(&mut done),
            rr_blend: rr_blend.resolve(&mut done),
            pre_msaa: pre_msaa.resolve(&mut done),
            refl_sky: refl_sky.resolve(&mut done),
            refl_terrain: refl_terrain.resolve(&mut done),
            refl_terrain_pbr: refl_terrain_pbr.resolve(&mut done),
            refl_obj: refl_obj.resolve(&mut done),
            refl_blend_rigged: refl_blend_rigged.resolve(&mut done),
            refl_blend: refl_blend.resolve(&mut done),
            shadow: shadow.resolve(&mut done),
            shadow_depth: shadow_depth.resolve(&mut done),
            shadow_terrain: shadow_terrain.resolve(&mut done),
            shelter: shelter.resolve(&mut done),
            shelter_terrain: shelter_terrain.resolve(&mut done),
            canopy: canopy.resolve(&mut done),
            canopy_floor: canopy_floor.resolve(&mut done),
            fog_voxel: fog_voxel.resolve(&mut done),
            post: post.resolve(&mut done),
            pick: pick.resolve(&mut done),
            pick_terrain: pick_terrain.resolve(&mut done),
            pick_terrain_mask: pick_terrain_mask.resolve(&mut done),
            pick_2s: pick_2s.resolve(&mut done),
            pick_visible: pick_visible.resolve(&mut done),
            pick_left: pick_left.resolve(&mut done),
            pick_left_2s: pick_left_2s.resolve(&mut done),
            pick_mask: pick_mask.resolve(&mut done),
            pick_mask_2s: pick_mask_2s.resolve(&mut done),
            pick_left_visible: pick_left_visible.resolve(&mut done),
            pick_overlay: pick_overlay.resolve(&mut done),
        }
    }

    fn make_ssao(device: &wgpu::Device) -> Ssao {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao"),
            entries: &[
                tex_entry(0, wgpu::TextureSampleType::Depth),
                float_tex(1),
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssao"),
            source: wgpu::ShaderSource::Wgsl(crate::SSAO_SHADER.into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssao"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let mk = |label: &'static str, fs: &'static str| {
            make_pipeline(
                device,
                &module,
                &pl,
                PipeDesc {
                    label,
                    vs: "vs_fullscreen",
                    fs: Some(fs),
                    vb: Vb::None,
                    cull: None,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                    depth_write: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    a2c: false,
                    samples: 1,
                    format: Some(AO_FORMAT),
                    gbuf: None,
                    albedo: false,
                    range: None,
                    depth_format: None,
                    depth_bias: Default::default(),
                    constants: &[],
                    polygon_line: false,
                    unclipped_depth: false,
                },
            )
        };
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ssao params"),
            size: std::mem::size_of::<SsaoU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ssao {
            ssao: mk("ssao", "fs_ssao"),
            blur: mk("ssao blur", "fs_blur"),
            layout,
            buffer,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_targets(
        device: &wgpu::Device,
        post_layout: &wgpu::BindGroupLayout,
        post_sampler: &wgpu::Sampler,
        post_buffer: &wgpu::Buffer,
        glow_view: &wgpu::TextureView,
        gtao: &crate::gtao::Gtao,
        contact: &crate::contact_shadows::ContactShadows,
        soft: Option<&crate::soft_shadows::SoftShadows>,
        shadow: &wgpu::TextureView,
        atlas: (u32, u32),
        width: u32,
        height: u32,
        samples: u32,
        gbuf: Option<wgpu::TextureFormat>,
        s: &RenderSettings,
        rr: bool,
        external: bool,
        refuse: bool,
    ) -> (Targets, bool) {
        let (w, h) = (width.max(1), height.max(1));
        let att = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let sampled = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        // (AURORA_GPU_OOM_TARGETS)
        let hdr_usage = if refuse {
            wgpu::TextureUsages::empty()
        } else {
            sampled | wgpu::TextureUsages::COPY_SRC
        };
        let (color_tex, color) = make_view(device, "hdr", w, h, HDR_FORMAT, 1, hdr_usage);
        let color_msaa = (samples > 1).then(|| make_view(device, "hdr msaa", w, h, HDR_FORMAT, samples, att).1);
        let (depth_msaa_tex, depth_msaa) = match (samples > 1).then(|| {
            make_view(
                device,
                "depth msaa",
                w,
                h,
                DEPTH_FORMAT,
                samples,
                // (read by the coverage of a cut-out photo, cutout.rs)
                sampled | wgpu::TextureUsages::COPY_SRC,
            )
        }) {
            Some((tex, view)) => (Some(tex), Some(view)),
            None => (None, None),
        };

        // read by the cursor picks through a compute pass (pick.rs)
        let (depth_ss_tex, depth_ss) = make_view(
            device,
            "depth prepass",
            w,
            h,
            DEPTH_FORMAT,
            1,
            sampled | wgpu::TextureUsages::COPY_SRC,
        );
        let (scene_copy_tex, scene_copy) = make_view(
            device,
            "scene copy",
            w,
            h,
            HDR_FORMAT,
            1,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let water_interface = make_view(device, "nearest water interface", w, h, DEPTH_FORMAT, 1, sampled).1;
        let water_mask = make_view(device, "water exclusion mask", w, h, wgpu::TextureFormat::R8Unorm, 1, sampled).1;
        // (of the format the pipelines in use were compiled for)
        let gbuffer = |format: wgpu::TextureFormat| {
            (
                (samples > 1).then(|| make_view(device, "gbuffer msaa", w, h, format, samples, att).1),
                Some(make_view(device, "gbuffer", w, h, format, 1, sampled).1),
            )
        };
        let (mut gbuf_msaa, mut gbuf) = match gbuf {
            Some(format) => gbuffer(format),
            None => (None, None),
        };
        // The targets only Ray Reconstruction reads (the base colour, its
        // copies of the depth and the motion, the G-buffer when nothing
        // else wants it), checked apart: refused, Ray Reconstruction is
        // refused (`dlss::rr_targets_refused`), so the set made again once
        // the pipelines are built without it leaves them out, and super
        // resolution draws, instead of the interface alone at every try
        let mut rr_refused = false;
        let (albedo_msaa, albedo, rr_inputs) = if rr {
            let ((rr_gbuf, albedo_msaa, albedo, rr_inputs), refused) = crate::gpu_alloc::scoped(device, || {
                // (drawn into after the copy: the impostor cards and the
                // blended faces opaque to the eye)
                // (Windows: copied in turn for frame generation, dlss.rs
                // `fg_copy_inputs`)
                let copied = wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | att
                    | if cfg!(windows) {
                        wgpu::TextureUsages::COPY_SRC
                    } else {
                        wgpu::TextureUsages::empty()
                    };
                (
                    gbuf.is_none().then(|| gbuffer(GBUF_STANDARD)),
                    (samples > 1).then(|| make_view(device, "albedo msaa", w, h, ALBEDO_FORMAT, samples, att).1),
                    Some(make_view(device, "albedo", w, h, ALBEDO_FORMAT, 1, sampled).1),
                    Some(RrInputs {
                        depth: make_view(device, "dlss rr depth", w, h, DEPTH_FORMAT, 1, copied),
                        motion: make_view(device, "dlss rr motion", w, h, crate::gtao::NORMAL_FORMAT, 1, copied),
                    }),
                )
            });
            if let Some(made) = rr_gbuf {
                (gbuf_msaa, gbuf) = made;
            }
            rr_refused = refused;
            (albedo_msaa, albedo, rr_inputs)
        } else {
            (None, None, None)
        };
        let ao_override = crate::gtao::Override::from_env();
        let (legacy_ao, gtao_ao) = ao_override.needed(s.ao_method);
        let rt = crate::rt_shadows::Targets::new(
            device,
            w,
            h,
            crate::rt_shadows::traced(device, external, s.ray_tracing),
            s.rt_tuning.gi_step,
        );
        // The sun, local lights and GI need the visible receiver even with
        // AO and contact shadows off (#5004). FSR reads its depth and motion too
        // (`fsr_blend_normal`), to keep their own history.
        let ao_or_fsr_depth = (s.ssao > 0 && (legacy_ao || gtao_ao)) || matches!(s.aa, AntiAliasing::Fsr(_));
        let ao_depth_blend = ao_or_fsr_depth || rt.is_some();
        // TAA reads the blended faces' depth beside their motion (#5681):
        // with none of the above, a copy of the prepass they are drawn over
        let ao_depth = (ao_depth_blend || (s.aa == AntiAliasing::Taa && taa_blend_motion())).then(|| {
            // copied in turn for the contact shadows
            let copies = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC;
            make_view(device, "occlusion depth", w, h, DEPTH_FORMAT, 1, sampled | copies)
        });
        let ao_depth_view = ao_depth.as_ref().map_or(&depth_ss, |(_, view)| view);
        let ao = (s.ssao > 0 && legacy_ao).then(|| {
            let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
            (
                make_view(device, "ssao", hw, hh, AO_FORMAT, 1, sampled).1,
                make_view(device, "ssao blur", hw, hh, AO_FORMAT, 1, sampled).1,
                hw,
                hh,
            )
        });
        let refl = |label: &str, scale: f32, sample_depth: bool| {
            (scale > 0.0).then(|| {
                let rw = ((w as f32 * scale.min(1.0)) as u32).max(16);
                let rh = ((h as f32 * scale.min(1.0)) as u32).max(16);
                ReflTarget {
                    color: make_view(device, label, rw, rh, HDR_FORMAT, 1, sampled).1,
                    depth: make_view(device, label, rw, rh, DEPTH_FORMAT, 1, if sample_depth { sampled } else { att }).1,
                    width: rw,
                    height: rh,
                }
            })
        };
        // with the screen-space indirect light, it reads the previous frame
        // from the scene copy
        let indirect = crate::gtao::Indirect::from_env().needed(s.screen_indirect);
        let gtao = (s.ssao > 0 && gtao_ao).then(|| {
            let scene = indirect.then_some(&scene_copy);
            gtao.targets(device, ao_depth_view, scene, w, h, ao_override.level(s.ao_method))
        });
        // the method shown first; `AURORA_AO=alt` switches it each second
        let gtao_shown = gtao.is_some() && !legacy_ao;
        let contact = crate::contact_shadows::Override::from_env()
            .needed(s.contact_shadows)
            .then(|| contact.targets(device, &depth_ss, DEPTH_FORMAT, w, h));
        // the blended faces opaque enough are in the occlusion depth when it
        // holds them (`blend_in_ao_depth`)
        let soft = soft
            .filter(|_| soft_wanted(s))
            .map(|soft| soft.targets(device, &depth_ss, ao_depth_view, shadow, atlas, w, h));
        let solid_depth = (ao_or_fsr_depth || contact.is_some()).then(|| {
            make_view(
                device,
                "solid depth",
                w,
                h,
                DEPTH_FORMAT,
                1,
                sampled | wgpu::TextureUsages::COPY_DST,
            )
        });
        let water_refl = refl("water reflection", s.water_reflection_scale, false);
        let water_air = refl("water exterior", crate::water_optics::scale(s.water_effects), true);
        let mirror = refl("mirror", s.mirror_scale, false);
        let post_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: post_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(post_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: post_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(glow_view),
                },
            ],
        });
        let targets = Targets {
            color_msaa,
            color_tex,
            color,
            depth_msaa,
            depth_msaa_tex,
            blend_layers: None,
            blend_exact: None,
            depth_ss,
            water_interface,
            water_mask,
            scene_copy_tex,
            scene_copy,
            gbuf_msaa,
            gbuf,
            albedo_msaa,
            albedo,
            rr_inputs,
            ao,
            gtao,
            gtao_shown,
            ao_depth,
            ao_depth_blend,
            solid_depth,
            contact,
            rt,
            soft,
            depth_ss_tex,
            water_refl,
            water_air,
            mirror,
            post_bind_group,
        };
        (targets, rr_refused)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_frame_groups(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        frame_buffer: &wgpu::Buffer,
        refl_buffers: &[wgpu::Buffer; 10],
        shadow_view: &wgpu::TextureView,
        probe_shadow_view: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
        lin_clamp: &wgpu::Sampler,
        dummies: &Dummies,
        t: &Targets,
        probes: &crate::probes::Probes,
        water_effects: &crate::water_effects::WaterGpu,
        stars: &wgpu::Buffer,
        milky_way: &wgpu::TextureView,
        fog_volume: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        fog_ground: Option<&wgpu::TextureView>,
        aurora_map: Option<&wgpu::TextureView>,
    ) -> FrameGroups {
        let mk = |label: &str,
                  buffer: &wgpu::Buffer,
                  ao: &wgpu::TextureView,
                  water: &wgpu::TextureView,
                  mirror: &wgpu::TextureView,
                  scene: &wgpu::TextureView,
                  depth: &wgpu::TextureView,
                  occlusion: &wgpu::TextureView,
                  contact: &wgpu::TextureView,
                  glass: &wgpu::TextureView,
                  il: &wgpu::TextureView,
                  open: &wgpu::TextureView,
                  sample_water: bool,
                  sample_mask: bool,
                  soft: Option<&wgpu::TextureView>| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 23,
                        resource: wgpu::BindingResource::TextureView(if sample_mask { &t.water_mask } else { &dummies.white }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 24,
                        resource: stars.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 25,
                        resource: wgpu::BindingResource::TextureView(milky_way),
                    },
                    wgpu::BindGroupEntry {
                        binding: 37,
                        resource: wgpu::BindingResource::TextureView(aurora_map.unwrap_or(&dummies.black)),
                    },
                    // the soft shadows' mask (main view only; any texture of
                    // the format elsewhere, never read: `Frame.soft.x` is 0)
                    wgpu::BindGroupEntry {
                        binding: 30,
                        resource: wgpu::BindingResource::TextureView(soft.unwrap_or(milky_way)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 36,
                        resource: wgpu::BindingResource::TextureView(t.rt.as_ref().map_or(milky_way, |r| &r.layer.direct)),
                    },
                    // what each pixel's reflection sees of the place (rt_gi.wgsl
                    // `cs_gi_filter`, common.wgsl `screen_open`; main view
                    // only: any texture elsewhere, never read)
                    wgpu::BindGroupEntry {
                        binding: 38,
                        resource: wgpu::BindingResource::TextureView(t.rt.as_ref().and_then(|r| r.gi.as_ref()).map_or(open, |g| &g.open)),
                    },
                    // the fog volume (main view only: the others take the
                    // height fog, `fog_look[2].w`)
                    wgpu::BindGroupEntry {
                        binding: 33,
                        resource: wgpu::BindingResource::TextureView(match fog_volume {
                            Some((v, _)) if std::ptr::eq(buffer, frame_buffer) => v,
                            _ => &dummies.volume,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 34,
                        resource: wgpu::BindingResource::TextureView(match fog_volume {
                            Some((_, flow)) if std::ptr::eq(buffer, frame_buffer) => flow,
                            _ => &dummies.volume,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 35,
                        resource: wgpu::BindingResource::TextureView(fog_ground.unwrap_or(&dummies.ground)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 26,
                        resource: wgpu::BindingResource::TextureView(&water_effects.rain_ground_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 27,
                        resource: wgpu::BindingResource::TextureView(&water_effects.rain_wet_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 28,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_trail_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 39,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_base_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 40,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_points_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 41,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_ground_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 42,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_cells_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 43,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_pillow_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 44,
                        resource: wgpu::BindingResource::TextureView(&water_effects.snow_bank_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        // the captures of a probe read its own shadow map
                        resource: wgpu::BindingResource::TextureView(
                            if std::ptr::eq(buffer, &refl_buffers[2]) || std::ptr::eq(buffer, &refl_buffers[8]) {
                                probe_shadow_view
                            } else {
                                shadow_view
                            },
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(shadow_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(ao),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(lin_clamp),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(water),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(mirror),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(scene),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 29,
                        resource: wgpu::BindingResource::TextureView(occlusion),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: probes.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 10,
                        resource: wgpu::BindingResource::TextureView(&probes.array_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 11,
                        resource: wgpu::BindingResource::Sampler(&probes.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 12,
                        resource: wgpu::BindingResource::TextureView(&probes.irradiance_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 13,
                        resource: wgpu::BindingResource::TextureView(contact),
                    },
                    wgpu::BindGroupEntry {
                        binding: 31,
                        resource: wgpu::BindingResource::TextureView(glass),
                    },
                    wgpu::BindGroupEntry {
                        binding: 14,
                        resource: wgpu::BindingResource::TextureView(il),
                    },
                    wgpu::BindGroupEntry {
                        binding: 32,
                        resource: wgpu::BindingResource::TextureView(open),
                    },
                    wgpu::BindGroupEntry {
                        binding: 15,
                        resource: wgpu::BindingResource::TextureView(&water_effects.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 16,
                        resource: water_effects.events.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 17,
                        resource: water_effects.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 18,
                        resource: wgpu::BindingResource::TextureView(&water_effects.ground_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 19,
                        resource: wgpu::BindingResource::TextureView(&water_effects.caustics_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 20,
                        resource: wgpu::BindingResource::TextureView(if sample_water { &t.water_interface } else { &dummies.depth }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 21,
                        resource: wgpu::BindingResource::TextureView(if sample_water {
                            t.water_air.as_ref().map_or(&dummies.black, |t| &t.color)
                        } else {
                            &dummies.black
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 22,
                        resource: wgpu::BindingResource::TextureView(if sample_water {
                            t.water_air.as_ref().map_or(&dummies.depth, |t| &t.depth)
                        } else {
                            &dummies.depth
                        }),
                    },
                ],
            })
        };
        let ao = if t.gtao_shown {
            t.gtao.as_ref().map(|g| &g.result)
        } else {
            t.ao.as_ref().map(|a| &a.1)
        }
        .unwrap_or(&dummies.white);
        let water = t.water_refl.as_ref().map(|r| &r.color).unwrap_or(&dummies.black);
        let mirror = t.mirror.as_ref().map(|r| &r.color).unwrap_or(&dummies.black);
        // the traced mask holds the contact shadows too (rt_shadows.wgsl)
        let contact =
            t.rt.as_ref()
                .map(|r| &r.result)
                .or(t.contact.as_ref().map(|c| &c.result))
                .unwrap_or(&dummies.black);
        // the colour the glass gives the traced sun (rt_shadows.wgsl)
        let glass = t.rt.as_ref().map(|r| &r.glass).unwrap_or(&dummies.white);
        // the traced indirect light in GTAO's place (rt_gi.wgsl)
        let il =
            t.rt.as_ref()
                .and_then(|r| r.gi.as_ref())
                .map(|g| &g.result)
                .or(t.gtao.as_ref().and_then(|g| g.indirect.as_ref()).map(|i| &i.result))
                .unwrap_or(&dummies.black);
        // what the shading reads of the translucent layer before each traced
        // pixel (rt_gi.wgsl `sky_layer_store`; white: no layer)
        let open =
            t.rt.as_ref()
                .and_then(|r| r.gi.as_ref())
                .map(|g| &g.shading_sky)
                .unwrap_or(&dummies.white);
        // how open the places the reflections are drawn from are (rt_gi.wgsl
        // `gi_points`)
        let points =
            t.rt.as_ref()
                .and_then(|r| r.gi.as_ref())
                .map(|g| &g.points)
                .unwrap_or(&dummies.white);
        let soft = t.soft.as_ref().map(|s| s.result());
        // the solid surfaces of the depth the occlusion and the contact
        // shadows read (a dummy without either: nothing reads it)
        let occlusion = t.solid_depth.as_ref().map_or(&dummies.depth, |(_, view)| view);
        FrameGroups {
            mask: mk(
                "frame mask",
                frame_buffer,
                &dummies.white,
                &dummies.black,
                &dummies.black,
                &dummies.black,
                &dummies.depth,
                &dummies.depth,
                &dummies.black,
                &dummies.white,
                &dummies.black,
                &dummies.white,
                false,
                false,
                None,
            ),
            a: mk(
                "frame a",
                frame_buffer,
                ao,
                water,
                mirror,
                &dummies.black,
                &dummies.depth,
                &dummies.depth,
                contact,
                glass,
                il,
                open,
                false,
                true,
                soft,
            ),
            blend: mk(
                "frame blend",
                frame_buffer,
                ao,
                water,
                mirror,
                &dummies.black,
                &dummies.depth,
                occlusion,
                contact,
                glass,
                il,
                open,
                false,
                true,
                soft,
            ),
            b: mk(
                "frame b",
                frame_buffer,
                ao,
                water,
                mirror,
                &t.scene_copy,
                &t.depth_ss,
                occlusion,
                contact,
                glass,
                il,
                open,
                true,
                true,
                soft,
            ),
            refl: [
                mk(
                    "frame water reflection",
                    &refl_buffers[0],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame mirror",
                    &refl_buffers[1],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    points,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame probe capture",
                    &refl_buffers[2],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    points,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame impostor 0",
                    &refl_buffers[3],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame impostor 1",
                    &refl_buffers[4],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame HUD",
                    &refl_buffers[5],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame drawn pick",
                    &refl_buffers[6],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame water exterior",
                    &refl_buffers[7],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame probe irradiance capture",
                    &refl_buffers[8],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    points,
                    false,
                    false,
                    None,
                ),
                mk(
                    "frame far survey",
                    &refl_buffers[9],
                    &dummies.white,
                    &dummies.black,
                    &dummies.black,
                    &dummies.black,
                    &dummies.depth,
                    &dummies.depth,
                    &dummies.black,
                    &dummies.white,
                    &dummies.black,
                    &dummies.white,
                    false,
                    false,
                    None,
                ),
            ],
        }
    }

    /// Whether this frame draws the contact shadows: with the sun shadows
    /// and the mask ready, `AURORA_CONTACT_SHADOWS=alt` every other second.
    fn contact_on(&self, shadows: bool) -> bool {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let secs = START.get_or_init(Instant::now).elapsed().as_secs();
        shadows
            && self.targets.contact.is_some()
            && crate::contact_shadows::Override::from_env().on_now(self.settings.contact_shadows, secs)
    }

    /// Whether this frame draws the soft sun shadows: with the sun shadows,
    /// the mask ready and the cascades chosen per pixel (the mask has no
    /// vertex distances), `AURORA_SOFT_SHADOWS=alt` every other second. A
    /// softness of 0 is the shadows of before: no mask, no cost.
    fn soft_on(&self, shadows: bool, softness: f32) -> bool {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let secs = START.get_or_init(Instant::now).elapsed().as_secs();
        shadows
            && softness > 0.0
            && self.shader_paths.soft
            && self.soft.is_some()
            && self.targets.soft.is_some()
            && self.shadow_path & crate::shadow_cull::path::PIXEL_SPLITS != 0
            && crate::soft_shadows::Override::from_env().on_now(self.settings.soft_shadows, secs)
    }

    /// The occlusion method of this frame: `AURORA_AO=alt` switches it each
    /// second, which binds the other result to the frame groups.
    fn show_ao_method(&mut self) {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let secs = START.get_or_init(Instant::now).elapsed().as_secs();
        let gtao = crate::gtao::Override::from_env().gtao_now(self.settings.ao_method, secs);
        let t = &self.targets;
        let show = t.gtao.is_some() && (gtao || t.ao.is_none());
        if show != t.gtao_shown {
            self.targets.gtao_shown = show;
            self.remake_frame_groups();
        }
    }

    /// The frame groups made again, bound to the targets and memories as
    /// they are now: alone, when only one of these changed.
    fn remake_frame_groups(&mut self) {
        self.groups = Self::make_frame_groups(
            &self.device,
            &self.frame_layout,
            &self.frame_buffer,
            &self.refl_buffers,
            &self.shadow_view,
            &self.probe_shadow_view,
            &self.shadow_sampler,
            &self.lin_clamp,
            &self.dummies,
            &self.targets,
            &self.probes,
            &self.water_effects,
            &self.stars,
            &self.milky_way,
            self.fog.as_ref().and_then(|f| f.volume().map(|v| (v, f.flow_view()))),
            self.fog.as_ref().map(|f| f.ground_view()),
            self.aurora_map.as_ref().map(|m| &m.view),
        );
    }

    /// Recreate every bind group that references size- or setting-dependent targets.
    fn rebuild_bind_groups(&mut self) {
        self.remake_frame_groups();
        self.gbuf_group = self.targets.gbuf.as_ref().map(|g| {
            let traced = self.targets.rt.as_ref().and_then(|t| t.reflect.as_ref());
            let black = &self.dummies.black;
            let views = [
                g,
                traced.map_or(black, |t| &t.sharp),
                traced.map_or(black, |t| &t.gloss),
                traced.map_or(black, |t| &t.base),
            ];
            let entries = views.map(wgpu::BindingResource::TextureView);
            let entries: Vec<wgpu::BindGroupEntry<'_>> = entries
                .into_iter()
                .zip(0..)
                .map(|(resource, binding)| wgpu::BindGroupEntry { binding, resource })
                .collect();
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gbuffer"),
                layout: &self.gbuf_layout,
                entries: &entries,
            })
        });
        self.ssao_groups = self.targets.ao.as_ref().map(|(raw, _, _, _)| {
            let mk = |input: &wgpu::TextureView| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ssao"),
                    layout: &self.ssao.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(
                                self.targets.ao_depth.as_ref().map_or(&self.targets.depth_ss, |(_, view)| view),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(input),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.ssao.buffer.as_entire_binding(),
                        },
                    ],
                })
            };
            (mk(&self.dummies.white), mk(raw))
        });
        if self.taa.is_some() || std::mem::take(&mut self.taa_pending) {
            self.remake_taa();
        }
    }

    /// `rebuild_bind_groups` outside the render targets' remake, checked: it
    /// remakes the TAA history, which a full video memory can refuse; then
    /// the interface alone until the next try makes every target again.
    fn rebuild_bind_groups_checked(&mut self, what: &str) {
        let device = self.device.clone();
        let (_, refused) = crate::gpu_alloc::scoped(&device, || self.rebuild_bind_groups());
        first_use(&mut self.oom, what, true, refused && !self.lost.get());
    }

    /// The bytes of the live textures and buffers (wgpu's counters).
    fn live_bytes(&self) -> u64 {
        crate::vram::live_bytes(&self.device)
    }

    /// The TAA history at the current size, measured (`taa_bytes`). A
    /// DLSS that fits the new targets is kept (`Dlss::fits`): its bytes
    /// were not made again, so they are counted apart.
    /// The post pass's bind group reading `v`, the TAA pass's, FSR's or
    /// DLSS's output.
    fn post_taa_group(&self, v: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post taa"),
            layout: &self.post_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(v),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.post_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.glow.views[1]),
                },
            ],
        })
    }

    /// The size the TAA pass, FSR or DLSS draws at: the window's when FSR
    /// upscales (the 1x1 set that frees a refused one shrinks FSR's display
    /// size part too, rebuild_targets), else the scene's.
    fn taa_display(&self) -> (u32, u32) {
        if self.fsr_upscale().is_some() && !self.targets_shrunk {
            (self.config.width, self.config.height)
        } else {
            self.scene_size()
        }
    }

    /// DLSS made once the size a resize left has held (`dlss_due`, set by
    /// `make_taa` while the size moved): no remake of the targets follows
    /// a resize that stopped, so the feature is added to the TAA set as it
    /// stands, FSR kept for the frames DLSS fails.
    fn dlss_after_resize(&mut self) {
        if self.dlss_due.get().is_none_or(|due| Instant::now() < due) {
            return;
        }
        self.dlss_due.set(None);
        if self.snapshot_window.is_some()
            || self.targets_shrunk
            || !self.dlss_wanted()
            || crate::dlss::refused_here()
            || self.taa.as_ref().is_none_or(|t| t.fsr.is_none() || t.dlss.is_some())
        {
            return;
        }
        let display = self.taa_display();
        // one out-of-memory scope over all of it, as `make_taa` has
        // through its callers: Dlss::new checks its textures, not its
        // pipeline, buffer and bind groups, nor the post pass's group
        let device = self.device.clone();
        let (made, refused) = crate::gpu_alloc::scoped(&device, || {
            let taa = self.taa.as_ref()?;
            let motion = self.targets.gtao.as_ref().map(|g| &g.normals).or(taa.motion.as_ref())?;
            // (the same targets and pipelines as `make_taa`'s: Ray
            // Reconstruction's are kept through the resize, `rr_compiled`)
            let inputs = self.dlss_inputs(motion);
            let dlss = crate::dlss::Dlss::new(
                &self.device,
                &self.queue,
                &self.lost,
                self.scene_size(),
                display,
                (self.settings.dlss_model, self.settings.dlss_rr_model),
                &inputs,
                false,
                !self.external,
            )?;
            let group = self.post_taa_group(dlss.output());
            Some((dlss, group))
        });
        // refused: FSR keeps drawing, the DLSS made is let go (its
        // feature released once its frames are done, Dlss::retire); the
        // next remake of the targets tries again
        if refused {
            crate::dlss::refused_memory("after the resize", !self.external);
            return;
        }
        let Some((dlss, group)) = made else {
            return;
        };
        self.taa_bytes += dlss.bytes();
        if let Some(taa) = self.taa.as_mut() {
            taa.dlss = Some((dlss, group));
        }
    }

    /// Ray Reconstruction's guides drawn with `s`: `rr_wanted`, except
    /// through a run of photo or film frames drawn without them
    /// (`snapshot_rr_off`).
    fn rr_here(&self, s: &RenderSettings) -> bool {
        rr_wanted(&self.device, &self.lost, self.external, s) && self.snapshot_rr_off.is_none()
    }

    /// The run of captures `snapshot_rr_off` stands for is over: none
    /// began within `DLSS_ASIDE` of the last one's end (Try again or
    /// another model asked during it takes effect from here). The window's
    /// pipelines follow `rr_here` again (compiled on their worker, as any
    /// settings change).
    fn end_snapshot_rr_off(&mut self) {
        if self.snapshot_window.is_none()
            && self
                .snapshot_rr_off
                .is_some_and(|released| released.is_some_and(|at| at.elapsed() > DLSS_ASIDE))
        {
            self.snapshot_rr_off = None;
        }
    }

    /// The photo or film frame drawn without Ray Reconstruction: the
    /// pipelines compiled again without its guides, on this thread (the
    /// frame is drawn now), and the targets made with them. Kept through
    /// the run of captures (`snapshot_rr_off`): once per run, never per
    /// frame.
    fn snapshot_without_rr(&mut self) {
        self.snapshot_rr_off = Some(None);
        let (samples, gbuf, paths) = (self.msaa_samples, self.gbuf_pipelines, self.shader_paths);
        log::warn!("snapshot: Ray Reconstruction refused for the captures: compiling super resolution's pipelines for them");
        self.pipeline_build = None;
        let scene = Self::make_pipelines(
            &self.device,
            &self.frame_layout,
            &self.records_layout,
            &self.tex_layout,
            &self.shadow_layout,
            [&self.post_layout, &self.bloom.post_layout],
            &self.gbuf_layout,
            samples,
            self.config.format,
            gbuf,
            false,
            paths,
        );
        let impostors = Impostors::make_pipelines(
            &self.device,
            &self.impostors.layout,
            &self.frame_layout,
            &self.records_layout,
            &self.tex_layout,
            samples,
            gbuf,
            false,
            paths,
        );
        self.rr_compiled = false;
        // (makes the targets again, `rebuild_targets`)
        self.apply_settings_with(self.settings, Some((samples, gbuf, scene, impostors)));
    }

    /// Ray Reconstruction refused for the captures (`dlss::snapshot_rr_refused`),
    /// or refused when the capture under way began (`rr_latched`): the
    /// retry of Try again or another model during a tiled photo or a 360°
    /// capture waits for its end.
    fn snapshot_rr_refused(&self) -> bool {
        self.rr_latched || crate::dlss::snapshot_rr_refused()
    }

    /// What DLSS reads, for `make_taa` and `dlss_after_resize` alike. Ray
    /// Reconstruction's depth and motion are its own copies, the surface
    /// its guides describe: scene pass A's, the impostor cards and the
    /// blended faces opaque to the eye drawn over it (`RrInputs`). Super
    /// resolution keeps the occlusion's depth, with the blended faces
    /// opaque to the eye drawn over it and their motion beside. (With
    /// those targets, super resolution reads them too: a DLSS made again
    /// as super resolution after Streamline refused RR, until the pipelines
    /// without the guides are compiled, reads a depth and a motion that
    /// match, the cards included.) A photo or film frame once Ray
    /// Reconstruction was refused for the captures draws super resolution
    /// without the guides, from targets made without the copies
    /// (`make_targets_now`).
    fn dlss_inputs<'a>(&'a self, motion_read: &'a wgpu::TextureView) -> crate::dlss::Inputs<'a> {
        let rr_here = !(self.snapshot_window.is_some() && self.snapshot_rr_refused());
        let (depth, motion) = match (&self.targets.rr_inputs, &self.targets.ao_depth) {
            (Some(rr), _) => (&rr.depth.1, &rr.motion.1),
            (None, Some((_, view))) => (view, motion_read),
            (None, None) => (&self.targets.depth_ss, motion_read),
        };
        // frame generation: every blended face's depth and motion, the
        // faint ones Ray Reconstruction's copies leave out too. It takes
        // the nearer of this surface and those copies, which alone hold
        // the impostor cards (dlss.rs `FgIn`)
        let fg = match (&self.targets.rr_inputs, &self.targets.ao_depth) {
            (Some(_), Some((_, view))) => Some((view, motion_read)),
            _ => None,
        };
        crate::dlss::Inputs {
            color: &self.targets.color,
            depth,
            motion,
            fg,
            gbuf: rr_here.then_some(self.targets.gbuf.as_ref()).flatten(),
            albedo: rr_here.then_some(self.targets.albedo.as_ref()).flatten(),
        }
    }

    fn remake_taa(&mut self) {
        let before = self.live_bytes();
        let old = self.taa.as_mut().and_then(|t| t.dlss.take()).map(|(dlss, _)| dlss);
        let aside = self.dlss_aside.take().map(|(dlss, _)| dlss);
        let (taa, kept, aside) = self.make_taa(old, aside);
        self.taa_bytes = self.live_bytes().saturating_sub(before) + kept;
        self.taa = Some(taa);
        self.dlss_aside = aside.map(|dlss| (dlss, Instant::now()));
    }

    fn scene_size(&self) -> (u32, u32) {
        (self.targets.color_tex.width(), self.targets.color_tex.height())
    }

    /// With FSR, its upscale ratio: the world drawn smaller than the
    /// window, FSR drawing it at the window's size. None for a photo drawn
    /// at its own size (at its full size) and under RLVa's reduced
    /// resolution, which must stay coarse.
    fn fsr_upscale(&self) -> Option<f32> {
        match self.settings.aa {
            AntiAliasing::Fsr(q) if self.snapshot_window.is_none() && self.rlva_resolution_divisor <= 1 => Some(q.ratio()),
            _ => None,
        }
    }

    /// The render targets for the current size. Refused, frames show the
    /// interface alone and the targets are tried again later: what is
    /// installed then is invalid and drawn with by nothing. A set is made
    /// while the one it replaces still lives, so a refused set (most of its
    /// textures made, one refused) gives way to a 1x1 one before the next
    /// try: otherwise a card with room for one set but not two would refuse
    /// every try.
    fn rebuild_targets(&mut self) {
        // (FSR frame generation's pacing thread ended first: it polls the
        // device beside this work, `quiet_fsr_fg`; the next frame starts it
        // again at the targets' new size)
        self.quiet_fsr_fg();
        // (a renderer waiting for its remake draws no world: its targets
        // stay small and the notice stays, whatever asks for them)
        if self.remake {
            self.shed_world();
            return;
        }
        let device = self.device.clone();
        let refuse = crate::gpu_alloc::targets_refused();
        if self.oom.targets {
            // what a first use left refused (installed for the frame that
            // found it) is made again on its next use
            self.drop_first_use_targets();
            let _ = crate::gpu_alloc::scoped(&device, || self.make_targets_now(refuse, Some((1, 1))));
        }
        // a photo or film frame once a capture met a refusal of Ray
        // Reconstruction, whatever refused it and at whatever size: super
        // resolution's pipelines first, before any of its targets are
        // asked for again (the targets are made with them,
        // `snapshot_without_rr`)
        if self.snapshot_window.is_some() && self.rr_compiled && (self.snapshot_rr_off.is_some() || self.snapshot_rr_refused()) {
            self.snapshot_without_rr();
            return;
        }
        let (rr_refused, refused) = crate::gpu_alloc::scoped(&device, || self.make_targets_now(refuse, None));
        // a photo or film frame's: drawn again at once with super
        // resolution's pipelines and targets alone, the window's Ray
        // Reconstruction left as it was (the refused set gives way to a
        // 1x1 one first)
        if self.memory_refused(rr_refused) && self.snapshot_window.is_some() && !refuse {
            let _ = crate::gpu_alloc::scoped(&device, || self.make_targets_now(refuse, Some((1, 1))));
            self.snapshot_without_rr();
            return;
        }
        // Ray Reconstruction's own targets refused: refused like Streamline
        // refusing it, so the pipelines are built again without its guides
        // and the next try makes the set without them (`make_targets`); a
        // snapshot's is remembered for the captures alone
        // (`make_targets_now`)
        if self.memory_refused(rr_refused) && self.snapshot_window.is_none() {
            crate::dlss::rr_targets_refused(!self.external);
        }
        if self.memory_refused(refused || rr_refused) || refuse {
            // (the DLSS set aside goes first: its textures and the targets
            // it read are room for the next try)
            self.dlss_aside = None;
            if self.oom.targets_failed(Instant::now()) {
                log::warn!("render targets: out of video memory, the interface alone until they can be made");
            }
        } else {
            // the world's return is said when a frame goes through
            // (`Refusals::settle`): a required target may refuse first
            self.oom.targets_made();
        }
    }

    /// The normals and motion target for traced lighting or motion blur when neither
    /// GTAO nor TAA keeps one (`motion_view`), at the world's size; let go
    /// otherwise. Refused by a full video memory, the blur follows the
    /// camera alone.
    fn ensure_prepass_motion(&mut self) {
        let shared = self.targets.gtao.is_some() || self.taa.as_ref().is_some_and(|t| t.motion.is_some());
        if !self.motion_now || shared {
            self.prepass_motion = None;
            return;
        }
        let size = self.scene_size();
        if self.prepass_motion.as_ref().is_some_and(|(s, _)| *s == size) {
            return;
        }
        self.prepass_motion = None;
        let lost = self.lost.get();
        self.prepass_motion = extra(&mut self.oom, &self.device, lost, "prepass normals and motion", |device| {
            let view = make_view(
                device,
                "prepass normals and motion",
                size.0,
                size.1,
                crate::gtao::NORMAL_FORMAT,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            )
            .1;
            (size, view)
        });
    }

    /// The targets made on first use, let go: each is made again, checked,
    /// when next needed.
    fn drop_first_use_targets(&mut self) {
        self.targets.blend_layers = None;
        self.targets.blend_exact = None;
        self.rlva_spheres = None;
        self.rlva_scaled = None;
        self.selection = None;
        self.hud_selection = None;
        self.prim_outlines = None;
        self.hud_prim_outlines = None;
        self.transparent_prim_outlines = None;
        self.hud_transparent_prim_outlines = None;
        self.fit_clip = None;
        if let Some(dof) = &mut self.dof {
            dof.release();
        }
        if let Some(blur) = &mut self.motion_blur {
            blur.release();
        }
        self.prepass_motion = None;
        if let Some(accum) = &mut self.shutter {
            accum.release();
        }
        if let Some(looks) = &mut self.looks {
            looks.release();
        }
    }

    /// Whether a scope's refusal is the memory: a lost device leaves every
    /// object invalid too, but that is the device-loss path's to report,
    /// never "Video memory full".
    fn memory_refused(&self, refused: bool) -> bool {
        refused && !self.lost.get()
    }

    /// `size` forces a size: the 1x1 set that frees a refused one. True
    /// when the video memory refused the targets only Ray Reconstruction
    /// reads (`make_targets`).
    fn make_targets_now(&mut self, refuse: bool, size: Option<(u32, u32)>) -> bool {
        self.occlusion.invalidate();
        // the soft shadows' pipelines, made when they are wanted and freed
        // with their masks when they no longer are
        if !soft_wanted(&self.settings) {
            self.soft = None;
        } else if self.soft.is_none() {
            self.soft = Some(crate::soft_shadows::SoftShadows::new(&self.device));
        }
        self.depth_pick.scene_changed();
        let scale = if self.snapshot_window.is_some() {
            100
        } else {
            self.settings.render_scale_percent
        };
        let window = (self.config.width, self.config.height);
        let forced = size.is_some();
        let size = size.unwrap_or_else(|| match self.fsr_upscale() {
            // (DLSS takes Streamline's own size for the mode, else rounds up to its smallest, dlss.rs)
            Some(ratio) if crate::dlss::wanted(self.settings.dlss) => {
                // (a start Streamline refuses here is the device's, shown in
                // Preferences whichever view met it, dlss.rs `refused_here`)
                // the size of the feature Dlss::new will make: Ray
                // Reconstruction only while Streamline has not refused it (the
                // guides' pipelines may still be compiled after a refusal,
                // and super resolution's sizes are its own)
                let rr = self.rr_compiled && crate::dlss::rr_ready_on(&self.device);
                crate::dlss::optimal_size(&self.device, &self.lost, window, ratio, rr)
                    .unwrap_or_else(|| crate::dlss::render_size(window, ratio))
            }
            Some(ratio) => crate::fsr::render_size(window, ratio),
            None => crate::rlva::resolution::render_size(window, self.rlva_resolution_divisor, scale),
        });
        if !forced {
            log::info!(
                "world resolution: {}x{} (output {}x{}, scale {}%)",
                size.0,
                size.1,
                self.config.width,
                self.config.height,
                scale
            );
        }
        // (a snapshot once Ray Reconstruction was refused for the captures
        // has the pipelines without its guides first, `rebuild_targets`, so
        // its targets are made without them)
        let snapshot = self.snapshot_window.is_some() && !forced;
        // the new targets are made while the old ones live: the counters'
        // growth in between is what this size takes
        let before = self.live_bytes();
        let (targets, rr_refused) = Self::make_targets(
            &self.device,
            &self.post_layout,
            &self.post_sampler,
            &self.post_buffer,
            &self.glow.views[1],
            &self.gtao,
            &self.contact,
            self.soft.as_ref(),
            &self.shadow_view,
            self.shadow_dims,
            size.0,
            size.1,
            self.msaa_samples,
            self.gbuf_pipelines,
            &self.settings,
            self.rr_compiled,
            self.external,
            refuse,
        );
        // (a snapshot's Ray Reconstruction targets refused: super
        // resolution draws every capture from here, the window's left as it
        // was)
        if rr_refused && snapshot && !self.lost.get() {
            crate::dlss::snapshot_rr_targets_refused();
        }
        let smaa = (self.settings.aa == AntiAliasing::Smaa).then(|| {
            self.smaa
                .make_targets(&self.device, &self.queue, &self.dummies.white, size.0, size.1, self.surface_srgb)
        });
        let made = self.live_bytes().saturating_sub(before);
        self.target_bytes = Some((made, u64::from(size.0) * u64::from(size.1)));
        self.targets = targets;
        self.smaa_targets = smaa;
        self.exposure
            .bind(&self.device, &self.targets.color, &self.targets.depth_ss, &self.glow.views[1]);
        self.histogram.bind(&self.device, &self.targets.color);
        self.targets_shrunk = forced;
        self.rebuild_bind_groups();
        rr_refused
    }

    /// The surface can be copied from (captures).
    pub fn output_format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn can_capture(&self) -> bool {
        self.config.usage.contains(wgpu::TextureUsages::COPY_SRC)
    }
    /// Follow the window: size and vsync wanted for the frame being drawn.
    fn apply_surface(&mut self, s: SurfaceState) {
        self.fg_allowed = s.fg_allowed;
        let resize = (s.width, s.height) != (self.config.width, self.config.height);
        // Windows' frame generation presents without vsync: NVIDIA supports
        // vsync with it on Direct3D 12 only (DLSS-G guide §22.5, "Vulkan:
        // VSync with Frame Generation is only supported on D3D12")
        #[cfg(windows)]
        let vsync = s.vsync && !self.fg_on();
        #[cfg(not(windows))]
        let vsync = s.vsync;
        // Windows' frame generation, on at the last present: off for this
        // frame's, and the swapchain made again once a present asked it off
        // (`fg_hold`). Three frames at most: one whose present never comes
        // (no image from the window, a failure) asks it off itself
        #[cfg(windows)]
        {
            let change = resize || vsync != self.vsync;
            let dlss = self.taa.as_mut().and_then(|t| t.dlss.as_mut()).map(|(d, _)| d);
            if change && dlss.as_ref().is_some_and(|d| d.fg_asked()) {
                if self.fg_hold < 3 {
                    self.fg_hold += 1;
                    return;
                }
                log::warn!("DLSS frame generation: no present asked it off in 3 frames: off before the swapchain is made again");
                if let Some(d) = dlss {
                    d.fg_off();
                }
            }
            self.fg_hold = 0;
            if s.vsync && !vsync && self.vsync {
                log::info!("DLSS frame generation: the window presents without vsync while it is on (Direct3D 12 only)");
            }
        }
        self.set_vsync(vsync);
        if resize {
            self.resize(s.width, s.height);
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if (width, height) != (self.config.width, self.config.height) {
            self.frame_gen_resized = Some(std::time::Instant::now());
        }
        self.config.width = width;
        self.config.height = height;
        if !self.external {
            self.quiet_fsr_fg();
            self.configure_window();
        }
        self.rebuild_targets();
    }

    /// Supported MSAA sample counts (besides 1).
    pub fn msaa_supported(&self) -> &[u32] {
        &self.msaa_supported
    }

    /// This renderer's pipeline cache, for the render thread's scope
    /// (`render_thread::Host::new`, #5387).
    pub(crate) fn pipeline_cache(&self) -> crate::pipeline_cache::Captured {
        crate::pipeline_cache::capture(&self.device)
    }

    /// Whether the device can draw the blended faces in the exact order of
    /// their fragments (`RiggedBlendDepth::Exact`): it tests the depth
    /// before the shader that files them.
    pub fn blend_exact_supported(&self) -> bool {
        self.device.features().contains(crate::blend_exact::EARLY_TEST)
    }

    /// Apply quality settings (rebuilds pipelines / targets only when
    /// needed). The anisotropy belongs to the scene's texture table.
    pub fn apply_settings(&mut self, s: RenderSettings) {
        let samples = match s.aa {
            AntiAliasing::Msaa(n) => self.msaa_supported.iter().copied().filter(|&m| m <= n).max().unwrap_or(1),
            _ => 1,
        };
        let paths = ShaderPaths::wanted(&self.device, self.external, &s);
        let albedo = self.rr_here(&s);
        let gbuf = gbuf_wanted(&self.device, self.external, &self.gbuf_wide, &s, samples);
        if (samples, gbuf, albedo, paths) == (self.msaa_samples, self.gbuf_pipelines, self.rr_compiled, self.shader_paths) {
            // (a set still compiling for other samples is no longer wanted)
            self.pipeline_build = None;
            self.apply_settings_with(s, None);
            return;
        }
        if self
            .pipeline_build
            .as_ref()
            .is_none_or(|b| (b.samples, b.gbuf, b.albedo, b.paths) != (samples, gbuf, albedo, paths))
        {
            log::info!(
                "compiling the pipelines for {samples} sample(s), SSR {}, G-buffer {}, base colour {}, soft shadows {}, traced {}, sun shadows {}",
                if s.ssr { "on" } else { "off" },
                gbuf.map_or_else(|| "off".to_owned(), |f| format!("{f:?}")),
                if albedo { "on" } else { "off" },
                if paths.soft { "on" } else { "off" },
                if paths.traced { "on" } else { "off" },
                if paths.shadows { "on" } else { "off" }
            );
            if gbuf.is_some() && self.gbuf_pipelines.is_some() && gbuf != self.gbuf_pipelines {
                // (what `gbuf_wanted` read, when the precision changes
                // between two sets: which of them moved tells why)
                log::info!(
                    "G-buffer precision {:?}: sun shadows {} px, ray tracing asked {:?}, traced {:?}",
                    s.normal_precision,
                    s.shadow_resolution,
                    s.ray_tracing,
                    crate::rt_shadows::traced(&self.device, self.external, s.ray_tracing)
                );
            }
            let (build, worker) = self.start_pipeline_build(samples, gbuf, albedo, paths);
            self.pipeline_workers.retain(|w| !w.is_finished());
            self.pipeline_workers.extend(worker);
            self.pipeline_build = Some(build);
        }
        let Some(build) = &self.pipeline_build else {
            return;
        };
        // (a set done while a photo or film frame is drawn waits for its
        // end, `capturing`)
        let done = if self.capturing || self.snapshot_window.is_some() {
            Err(std::sync::mpsc::TryRecvError::Empty)
        } else {
            build.done.try_recv()
        };
        match done {
            Ok((scene, impostors)) => {
                log::info!(
                    "pipelines for {samples} sample(s) ready in {} ms{}",
                    build.started.elapsed().as_millis(),
                    if build.cached { ", from the pipeline cache" } else { "" }
                );
                crate::pipeline_cache::set_made(build.set);
                self.pipeline_build = None;
                self.rr_compiled = albedo;
                self.apply_settings_with(s, Some((samples, gbuf, scene, impostors)));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // the other settings now, the samples, SSR, soft shadows and
                // Ray Reconstruction with their pipelines (the sun shadows
                // and the traced light wait for theirs in the frame,
                // `shader_paths`; the soft shadows'
                // mask is made once the pipelines that read it are there; the
                // G-buffer keeps the format of the pipelines in use,
                // `gbuf_pipelines`)
                let now = RenderSettings {
                    aa: self.settings.aa,
                    ssr: self.settings.ssr,
                    dlss: self.settings.dlss,
                    dlss_rr: self.settings.dlss_rr,
                    soft_shadows: self.settings.soft_shadows,
                    rain_surfaces: self.settings.rain_surfaces,
                    ..s
                };
                if now != self.settings {
                    self.apply_settings_with(now, None);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                log::error!("the pipeline worker stopped: compiling them on the render thread");
                self.pipeline_build = None;
                let scene = Self::make_pipelines(
                    &self.device,
                    &self.frame_layout,
                    &self.records_layout,
                    &self.tex_layout,
                    &self.shadow_layout,
                    [&self.post_layout, &self.bloom.post_layout],
                    &self.gbuf_layout,
                    samples,
                    self.config.format,
                    gbuf_drawn(gbuf, albedo),
                    albedo,
                    paths,
                );
                let impostors = Impostors::make_pipelines(
                    &self.device,
                    &self.impostors.layout,
                    &self.frame_layout,
                    &self.records_layout,
                    &self.tex_layout,
                    samples,
                    gbuf_drawn(gbuf, albedo),
                    albedo,
                    paths,
                );
                self.rr_compiled = albedo;
                self.apply_settings_with(s, Some((samples, gbuf, scene, impostors)));
            }
        }
    }

    /// Compile the pipelines for `samples`, the G-buffer `gbuf` (the
    /// settings', `gbuf_wanted`), Ray Reconstruction's base colour `albedo`
    /// and the optional shader `paths` on a worker thread.
    fn start_pipeline_build(
        &self,
        samples: u32,
        gbuf: Option<wgpu::TextureFormat>,
        albedo: bool,
        paths: ShaderPaths,
    ) -> (PipelineBuild, Option<std::thread::JoinHandle<()>>) {
        let (tx, done) = std::sync::mpsc::sync_channel(1);
        let device = self.device.clone();
        let layouts = [
            self.frame_layout.clone(),
            self.records_layout.clone(),
            self.tex_layout.clone(),
            self.shadow_layout.clone(),
            self.post_layout.clone(),
            self.bloom.post_layout.clone(),
            self.gbuf_layout.clone(),
            self.impostors.layout.clone(),
        ];
        let format = self.config.format;
        // this renderer's cache, kept by the worker: one that outlives it (a
        // lost device, `Backend::drop`) never takes the next renderer's (#5387)
        let cache = crate::pipeline_cache::capture(&device);
        let spawned = std::thread::Builder::new().name("aurora-pipelines".into()).spawn(move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            let [frame, records, tex, shadow, post, bloom, gbuf_layout, impostor] = &layouts;
            let scene = Self::make_pipelines(
                &device,
                frame,
                records,
                tex,
                shadow,
                [post, bloom],
                gbuf_layout,
                samples,
                format,
                gbuf_drawn(gbuf, albedo),
                albedo,
                paths,
            );
            let impostors = Impostors::make_pipelines(
                &device,
                impostor,
                frame,
                records,
                tex,
                samples,
                gbuf_drawn(gbuf, albedo),
                albedo,
                paths,
            );
            // (refused when other settings came meanwhile: the set is dropped)
            let _ = tx.send((scene, impostors));
        });
        let worker = spawned
            .inspect_err(|e| {
                // the receiver reports the worker gone: compiled on this thread
                log::error!("cannot start the pipeline worker: {e}");
            })
            .ok();
        let set = crate::pipeline_cache::set_key(&format!("scene|{samples}|{gbuf:?}|{albedo}|{paths:?}|{format:?}"));
        let build = PipelineBuild {
            samples,
            gbuf,
            albedo,
            paths,
            set,
            cached: crate::pipeline_cache::set_known(set),
            noticed: self.settings_applied,
            started: std::time::Instant::now(),
            done,
        };
        (build, worker)
    }

    /// Development builds: starts a shader reload asked for since the last
    /// one, and swaps in what a finished one made (shader_reload.rs). The
    /// frame never waits for it: the worker reads, checks and compiles.
    fn poll_shader_reload(&mut self) {
        crate::shader_reload::watch_tick();
        let generation = crate::shader_reload::generation();
        // (a lost device makes nothing: the remade renderer reads the files)
        // (a settings change still compiling would leave it nothing to swap in)
        let idle = self.reload_build.is_none() && self.pipeline_build.is_none();
        if generation != self.reload_seen && idle && !self.lost.get() {
            self.reload_seen = generation;
            self.start_shader_reload(generation);
        }
        let Some(build) = &self.reload_build else { return };
        if self.lost.get() {
            // (its pipelines would be of a device gone)
            let generation = build.generation;
            self.reload_build = None;
            crate::shader_reload::report(
                generation,
                crate::shader_reload::Outcome::Failed(crate::shader_reload::Failure {
                    place: None,
                    message: "the GPU device was lost".into(),
                }),
            );
            return;
        }
        // (a set done while a photo or film frame is drawn waits for its
        // end, as a settings change's does, `capturing`)
        if self.capturing || self.snapshot_window.is_some() {
            return;
        }
        let result = match build.done.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(crate::shader_reload::Failure {
                place: None,
                message: "the reload's worker stopped".into(),
            }),
        };
        let Some(build) = self.reload_build.take() else { return };
        let made = match result {
            Ok(made) => made,
            Err(failure) => {
                log::error!("shader reload {}: {failure}; the shaders in use are kept", build.generation);
                crate::shader_reload::report(build.generation, crate::shader_reload::Outcome::Failed(failure));
                return;
            }
        };
        let ms = build.started.elapsed().as_millis() as u64;
        let current = (self.msaa_samples, self.gbuf_pipelines, self.rr_compiled, self.shader_paths);
        let scene = (build.samples, build.gbuf, build.albedo, build.paths) == current && self.pipeline_build.is_none();
        if scene {
            self.pipelines = made.scene;
            self.impostors.set_pipelines(made.impostors);
        }
        let water = self.water_effects.set_shaders(&build.water, made.water);
        let stochastic = match (&self.st_pipes, made.stochastic) {
            (None, _) => true,
            (Some(now), Some(p)) if now.samples == p.samples => {
                self.st_pipes = Some(p);
                true
            }
            _ => false,
        };
        let done = scene && water && stochastic;
        if !done {
            // what was made or asked meanwhile (a settings change, a resize
            // of the water) may come from the files before the reload
            self.reload_seen = 0;
        }
        log::info!(
            "shader reload {}: {} in {ms} ms ({} sample(s), G-buffer {}, soft shadows {}); changed: {}",
            build.generation,
            if done {
                "swapped in"
            } else {
                "the settings changed meanwhile, compiling again"
            },
            build.samples,
            build.gbuf.map_or_else(|| "off".to_owned(), |f| format!("{f:?}")),
            if build.paths.soft { "on" } else { "off" },
            if made.changed.is_empty() {
                "nothing".to_string()
            } else {
                made.changed.join(", ")
            },
        );
        if done {
            crate::shader_reload::report(
                build.generation,
                crate::shader_reload::Outcome::Reloaded {
                    changed: made.changed.iter().map(|f| f.to_string()).collect(),
                    ms,
                },
            );
        }
    }

    /// Reads, checks and compiles the reloadable shaders on a worker
    /// thread, for the samples, G-buffer and soft shadows drawn with now.
    fn start_shader_reload(&mut self, generation: u64) {
        let (tx, done) = std::sync::mpsc::sync_channel(1);
        let device = self.device.clone();
        let layouts = [
            self.frame_layout.clone(),
            self.records_layout.clone(),
            self.tex_layout.clone(),
            self.shadow_layout.clone(),
            self.post_layout.clone(),
            self.bloom.post_layout.clone(),
            self.gbuf_layout.clone(),
            self.impostors.layout.clone(),
        ];
        let format = self.config.format;
        let (samples, gbuf, albedo, paths) = (self.msaa_samples, self.gbuf_pipelines, self.rr_compiled, self.shader_paths);
        // (this renderer's own, `start_pipeline_build`)
        let cache = crate::pipeline_cache::capture(&device);
        let water = self.water_effects.bindings();
        let worker_water = water.clone();
        // (its pipelines made again only when it has some now)
        let stochastic = self
            .st
            .as_ref()
            .zip(self.st_pipes.as_ref())
            .map(|(st, p)| (st.shared().clone(), p.samples));
        log::info!("shader reload {generation}: compiling for {samples} sample(s)");
        let spawned = std::thread::Builder::new().name("aurora-shader-reload".into()).spawn(move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            let made = (|| {
                let candidate = crate::shader_reload::load()?;
                let made = crate::shader_reload::with_candidate(&candidate, || {
                    let features = device.features();
                    let mut modules: Vec<(&str, String)> = vec![
                        ("scene", scene_shader_source(features, paths)),
                        ("impostors", Impostors::shader_source(features, paths)),
                        ("water simulation", crate::water_effects::sim_source().into_owned()),
                        ("water caustics", crate::water_effects::caustics_source().into_owned()),
                        ("water wake", crate::water_wake::source().into_owned()),
                    ];
                    // (also those made later from the same files: SSR, the
                    // fog or the stochastic transparency turned on after)
                    modules.push(("SSR", format!("{}\n{}", common_shader_for(paths), include_str!("shaders/ssr.wgsl"))));
                    modules.push(("fog", crate::fog::shader_source()));
                    modules.push(("stochastic transparency", crate::oit_stochastic::st_scene_source(&device)));
                    for (label, source) in &modules {
                        crate::shader_reload::validate(label, source, &candidate)?;
                    }
                    // what naga lets through and the device still refuses (a
                    // binding the layouts lack, an output of another type,
                    // Metal's compiler), on this thread and on the batch's
                    // workers (pipeline_batch.rs), or memory
                    let [frame, records, tex, shadow, post, bloom, gbuf_layout, impostor] = &layouts;
                    let drawn = gbuf_drawn(gbuf, albedo);
                    let (made, refused) = crate::gpu_alloc::scoped_error(&device, || Reloaded {
                        scene: Self::make_pipelines(
                            &device,
                            frame,
                            records,
                            tex,
                            shadow,
                            [post, bloom],
                            gbuf_layout,
                            samples,
                            format,
                            drawn,
                            albedo,
                            paths,
                        ),
                        impostors: Impostors::make_pipelines(&device, impostor, frame, records, tex, samples, drawn, albedo, paths),
                        water: worker_water.shaders(&device),
                        stochastic: stochastic
                            .as_ref()
                            .map(|(shared, st_samples)| Self::make_st_pipes(&device, frame, records, tex, shared, *st_samples)),
                        changed: candidate.changed.clone(),
                    });
                    match refused {
                        Some(report) => Err(crate::shader_reload::device_failure(&report)),
                        None => Ok(made),
                    }
                })?;
                crate::shader_reload::promote(&candidate, generation);
                Ok(made)
            })();
            let _ = tx.send(made);
        });
        match spawned {
            Ok(worker) => {
                self.pipeline_workers.retain(|w| !w.is_finished());
                self.pipeline_workers.push(worker);
            }
            // (the receiver reports the worker gone)
            Err(e) => log::error!("shader reload: cannot start its worker: {e}"),
        }
        self.reload_build = Some(ReloadBuild {
            generation,
            samples,
            gbuf,
            albedo,
            paths,
            water,
            started: std::time::Instant::now(),
            done,
        });
    }

    /// Take over `other`'s pipeline workers, to wait for them when this one
    /// goes: a backend dropped while the viewer goes on (a remade renderer,
    /// the VR eyes) must not hold the frame for them.
    fn adopt_pipeline_workers(&mut self, other: &mut Backend) {
        self.pipeline_workers.retain(|w| !w.is_finished());
        self.pipeline_workers.append(&mut other.pipeline_workers);
    }

    /// The VR eye backends' workers, before the XR world is dropped.
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn adopt_eye_workers(&mut self, world: &mut XrWorld) {
        for eye in &mut world.backends {
            self.adopt_pipeline_workers(eye);
        }
    }

    /// Wait for the pipeline workers still compiling, as the renderer goes.
    /// A set still compiling when the process ran `exit` crashed it with the
    /// NVIDIA driver: the main thread in the driver's teardown
    /// (libGLX_nvidia), the `aurora-pipelines` worker segfaulting in its
    /// compiler (libnvidia-glcore). Rain starting or the ground drying starts
    /// a set, as the weather turning to the user's own at a quit did.
    /// Bounded: a driver that never returns does not hold the viewer open.
    fn wait_pipeline_workers(&mut self) {
        const LONGEST: std::time::Duration = std::time::Duration::from_secs(60);
        self.pipeline_workers.retain(|w| !w.is_finished());
        if self.pipeline_workers.is_empty() {
            return;
        }
        log::info!("waiting for {} pipeline worker(s) before closing", self.pipeline_workers.len());
        let started = Instant::now();
        while self.pipeline_workers.iter().any(|w| !w.is_finished()) {
            if started.elapsed() >= LONGEST {
                log::warn!("pipeline worker still compiling after {} s: left to the process", LONGEST.as_secs());
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        for worker in self.pipeline_workers.drain(..) {
            let _ = worker.join();
        }
        log::info!("pipeline workers done in {} ms", started.elapsed().as_millis());
    }

    /// `apply_settings` once the pipelines for `s` are known: `rebuilt` the
    /// set compiled for other samples or another G-buffer, `None` when they
    /// stay.
    fn apply_settings_with(
        &mut self,
        s: RenderSettings,
        rebuilt: Option<(u32, Option<wgpu::TextureFormat>, Pipelines, ImpostorPipelines)>,
    ) {
        let pipelines_dirty = rebuilt.is_some();
        let mut targets_dirty = pipelines_dirty
            || s.render_scale_percent != self.settings.render_scale_percent
            || fsr_ratio(s.aa) != fsr_ratio(self.settings.aa)
            || s.dlss != self.settings.dlss
            || s.metalfx != self.settings.metalfx
            || (s.aa == AntiAliasing::Smaa) != (self.settings.aa == AntiAliasing::Smaa)
            // (TAA's copy of the depth for the blended faces' motion, #5681)
            || (taa_blend_motion() && (s.aa == AntiAliasing::Taa) != (self.settings.aa == AntiAliasing::Taa))
            || s.ssao.min(1) != self.settings.ssao.min(1)
            || s.ao_method != self.settings.ao_method
            || s.screen_indirect != self.settings.screen_indirect
            || s.contact_shadows != self.settings.contact_shadows
            || crate::rt_shadows::traced(&self.device, self.external, s.ray_tracing)
                != crate::rt_shadows::traced(&self.device, self.external, self.settings.ray_tracing)
            || s.soft_shadows != self.settings.soft_shadows
            // (the traced indirect light's textures are of its grid)
            || s.rt_tuning.gi_step != self.settings.rt_tuning.gi_step
            || s.water_reflection_scale != self.settings.water_reflection_scale
            || crate::water_optics::scale(s.water_effects) != crate::water_optics::scale(self.settings.water_effects)
            || s.mirror_scale != self.settings.mirror_scale;
        let taa_was = self.taa.is_some();
        if let Some((samples, gbuf, scene, impostors)) = rebuilt {
            self.msaa_samples = samples;
            self.gbuf_pipelines = gbuf;
            self.shader_paths = ShaderPaths::wanted(&self.device, self.external, &s);
            self.pipelines = scene;
            self.impostors.set_pipelines(impostors);
        }
        let slots = crate::probes::Probes::fitted_slots(&self.device, s.probe_slots);
        let probes_dirty = slots != self.probes.slots;
        if probes_dirty {
            self.probes = crate::probes::Probes::new(&self.device, slots);
        }
        // the atlas is two tiles wide
        // (off, only the weather's shelter map is drawn in it)
        let asked = if s.shadow_resolution == 0 {
            s.shelter_resolution
        } else {
            s.shadow_resolution
        };
        let res = asked.clamp(512, 8192).min(self.device.limits().max_texture_dimension_2d / 2);
        let max_dimension = self.device.limits().max_texture_dimension_2d;
        let count = crate::projector_shadows::effective_limit(res, s.projector_shadow_limit, max_dimension);
        let shadows_dirty = (asked > 0 && res != self.shadow_size) || count != self.shadow_count;
        // (the soft shadows' mask reads the atlas)
        targets_dirty |= shadows_dirty && self.targets.soft.is_some();
        // (`AURORA_SOFT_SHADOWS=1|alt` asks for the mask whatever the setting;
        // the sun's shadows turned on or off make or free it)
        targets_dirty |= self.targets.soft.is_none() == soft_wanted(&s);
        if shadows_dirty {
            // one more map for the rain's shelter where it fits: free up to
            // three projectors (the fourth tile), a row at 4, 8 and 12
            let shelter = crate::projector_shadows::shelter_slot(res, count, max_dimension);
            let maps = crate::projector_shadows::atlas_maps(count, shelter);
            self.shadow_view = Self::make_shadow_atlas(&self.device, res, maps);
            self.shadow_dims = crate::projector_shadows::atlas_size(res, maps);
            self.shadow_size = res;
            self.shadow_count = count;
            self.shelter_slot = shelter;
            self.shelter_drawn = None;
            let (width, height) = crate::projector_shadows::atlas_size(res, maps);
            log::info!(
                "projector shadow budget: requested {}, effective {count}, shelter map {shelter}, map {} px, atlas {width}x{height} ({} MiB)",
                s.projector_shadow_limit,
                res / 2,
                u64::from(width) * u64::from(height) * 4 / (1024 * 1024)
            );
            self.shadow_merge.atlas_changed(&self.device, &self.shadow_view, res, SHADOW_FORMAT);
        }
        // (the model alone makes only the DLSS feature again, below: the
        // sizes and the targets do not change with it)
        let model_changed = (s.dlss_model, s.dlss_rr_model) != (self.settings.dlss_model, self.settings.dlss_rr_model);
        let rr_model_changed = s.dlss_rr_model != self.settings.dlss_rr_model;
        self.settings = s;
        self.previews.set_anti_aliasing(self.settings.aa);
        self.follow_ray_tracing();
        if matches!(s.aa, AntiAliasing::Taa | AntiAliasing::Fsr(_)) {
            // FSR in the place of the TAA pass, or the TAA pass again
            if !taa_was || fsr_ratio(s.aa).is_some() != self.taa.as_ref().is_some_and(|t| t.fsr.is_some()) {
                if targets_dirty {
                    // (made once by the targets' remake below, at their
                    // new size: `taa_pending`)
                    self.taa = None;
                    self.taa_bytes = 0;
                    self.taa_pending = true;
                } else {
                    let device = self.device.clone();
                    let (_, refused) = crate::gpu_alloc::scoped(&device, || self.remake_taa());
                    // (refused, the next try makes every target again, the TAA
                    // history with them)
                    first_use(&mut self.oom, "TAA history", true, refused && !self.lost.get());
                }
            }
        } else {
            self.taa = None;
            self.taa_bytes = 0;
            self.taa_pending = false;
            self.prev_view_proj = None;
            // (a DLSS set aside is let go with the rest: its expiry runs
            // only in the frames that draw FSR, which none does now)
            self.dlss_aside = None;
        }
        if targets_dirty {
            self.rebuild_targets();
        } else if shadows_dirty || probes_dirty {
            self.rebuild_bind_groups_checked("TAA history after a shadow or probe change");
        }
        // another Ray Reconstruction model asks Streamline again after a refusal
        // (the pipelines follow at the next frame, `rr_wanted`): the
        // window's renderer alone, and not at its first apply, which a
        // renderer made again or the second camera's makes from the
        // defaults, so that neither forgets a refusal that stands
        if rr_model_changed && self.settings_applied && !self.external {
            crate::dlss::rr_retry();
        }
        self.settings_applied = true;
        if model_changed && !targets_dirty && !self.taa_pending {
            self.remodel_dlss();
        }
    }

    /// FSR from the targets to the display size, and the post pass's bind
    /// group reading its image; `lean` for the frames MetalFX draws
    /// (fsr.rs `Fsr::new`). `motion` is the motion the TAA reads: GTAO's
    /// normals, or the TAA's own target.
    fn make_fsr(&self, motion: &wgpu::TextureView, lean: bool) -> (crate::fsr::Fsr, wgpu::BindGroup) {
        let fsr = crate::fsr::Fsr::new(
            &self.device,
            self.scene_size(),
            self.taa_display(),
            DEPTH_FORMAT,
            &crate::fsr::Inputs {
                color: &self.targets.color,
                // the prepass and the blended faces at least half
                // covered, whose motion the same pass wrote
                depth: self.targets.ao_depth.as_ref().map_or(&self.targets.depth_ss, |(_, view)| view),
                motion,
                opaque: &self.targets.scene_copy,
            },
            lean,
        );
        let bg = self.post_taa_group(fsr.output());
        (fsr, bg)
    }

    /// The motion the TAA and the upscalers read: GTAO's normals when its
    /// targets exist, else the TAA's own target.
    fn taa_motion(&self) -> Option<&wgpu::TextureView> {
        match &self.targets.gtao {
            Some(g) => Some(&g.normals),
            None => self.taa.as_ref().and_then(|t| t.motion.as_ref()),
        }
    }

    /// MetalFX, made or let go for this frame (`follow_metalfx_scaler`),
    /// then FSR whole again wherever MetalFX does not draw: the lean FSR
    /// made beside it cannot (`Fsr::lean`), and this runs before the
    /// frame's passes are recorded.
    fn follow_metalfx(&mut self) {
        self.follow_metalfx_scaler();
        let lean = self
            .taa
            .as_ref()
            .is_some_and(|t| t.metalfx.is_none() && t.fsr.as_ref().is_some_and(|(fsr, _)| fsr.lean()));
        if !lean {
            return;
        }
        let Some(motion) = self.taa_motion() else {
            return;
        };
        let whole = self.make_fsr(motion, false);
        if let Some(taa) = &mut self.taa {
            taa.fsr = Some(whole);
            taa.reset = true;
        }
    }

    /// Apple MetalFX takes FSR's place once its scaler for the targets'
    /// sizes is made (on its worker thread, `metalfx::Maker`): wanted with
    /// FSR on a Mac, not for a snapshot's targets (FSR at its native size,
    /// `second_view::picture_settings`), nor where DLSS draws. Built from
    /// the scaler kept, at once, when the targets are made anew at the
    /// same sizes.
    ///
    /// FSR is made again lean beside it, from the same inputs: MetalFX
    /// reads its reactive mask and the post pass its depth at the display
    /// size, nothing of its history, whose 260 MB an iPad Pro has no room
    /// for (2026-12-08: the app ended in a crowd and at a teleport). Where
    /// MetalFX stops drawing, `follow_metalfx` makes FSR whole again first.
    fn follow_metalfx_scaler(&mut self) {
        let Some(taa) = &self.taa else {
            return;
        };
        let wanted = taa.fsr.is_some()
            && taa.dlss.is_none()
            && !self.targets_shrunk
            && self.snapshot_window.is_none()
            && crate::metalfx::wanted(self.settings.metalfx);
        if !wanted {
            if let Some(taa) = &mut self.taa {
                taa.metalfx = None;
            }
            self.metalfx_maker.forget();
            return;
        }
        // (the experimental reactive mask: a scaler made with or without
        // it, so one made otherwise is let go when the setting changes, FSR
        // drawing until the new one is there)
        let reactive = crate::metalfx::reactive_wanted(self.settings.metalfx_reactive);
        match &taa.metalfx {
            Some((metalfx, _)) if metalfx.reads_reactive() == reactive => return,
            Some(_) => {
                if let Some(taa) = &mut self.taa {
                    taa.metalfx = None;
                }
            }
            None => {}
        }
        let (render, display) = (self.scene_size(), self.taa_display());
        let Some(scaler) = self.metalfx_maker.scaler(&self.device, render, display, reactive) else {
            return;
        };
        let Some((texture, view)) = self.targets.ao_depth.as_ref() else {
            self.metalfx_maker.refuse(render, display, reactive);
            return;
        };
        let Some(motion) = self.taa_motion() else {
            self.metalfx_maker.refuse(render, display, reactive);
            return;
        };
        if self.taa.as_ref().is_none_or(|t| t.fsr.is_none()) {
            return;
        }
        // (an out-of-memory scope of its own, as DLSS's: a refusal leaves
        // the whole FSR drawing)
        let ((made, lean), refused) = crate::gpu_alloc::scoped(&self.device, || {
            let lean = self.make_fsr(motion, true);
            let inputs = crate::metalfx::Inputs {
                color: &self.targets.color,
                depth: (texture, view),
                motion,
                reactive: lean.0.reactive(),
            };
            let made = crate::metalfx::MetalFx::new(&self.device, &self.queue, &self.lost, scaler, render, display, &inputs);
            (made, lean)
        });
        let made = made.filter(|_| !refused);
        if refused {
            log::warn!("MetalFX: the video memory refused its textures: FSR draws");
        }
        match made {
            Some(metalfx) => {
                let bg = self.post_taa_group(metalfx.output());
                if let Some(taa) = &mut self.taa {
                    taa.metalfx = Some((metalfx, bg));
                    taa.fsr = Some(lean);
                }
            }
            None => self.metalfx_maker.refuse(render, display, reactive),
        }
    }

    /// DLSS would be made with the targets: FSR's anti-aliasing, as
    /// `make_taa` asks it (an RLVa resolution limit included), and DLSS
    /// wanted.
    fn dlss_wanted(&self) -> bool {
        matches!(self.settings.aa, AntiAliasing::Fsr(_)) && crate::dlss::wanted(self.settings.dlss)
    }

    /// The ray tracer follows the settings: made when they turn ray
    /// tracing on, dropped with the levels it built when they turn it off
    /// (its targets go with the others, `make_targets`). It is made on a
    /// worker thread ([`RtBuild`]), as is what an effect turned on later
    /// needs: called again at each frame until the worker is done. A worker
    /// that stops without its result (a panic) leaves ray tracing as it is,
    /// the frames on the shadow maps: made again on the render thread, it
    /// would hold the picture and likely stop there too.
    fn follow_ray_tracing(&mut self) {
        let options = crate::rt_shadows::traced(&self.device, self.external, self.settings.ray_tracing);
        if !options.shadows {
            // (one still being made is dropped as its worker ends)
            self.rt_build = None;
            self.rt_failed = false;
            if self.rt.take().is_some() {
                log::info!("ray tracing off");
            }
            return;
        }
        if let Some(build) = &self.rt_build {
            match build.done.try_recv() {
                Ok(made) => {
                    let spent = build.started.elapsed().as_millis();
                    crate::pipeline_cache::set_made(build.set);
                    self.rt_build = None;
                    self.take_ray_tracing(made, spent);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    log::error!(
                        "the ray tracer's worker stopped: nothing more is made for ray tracing until it is turned off and on again"
                    );
                    self.rt_build = None;
                    self.rt_failed = true;
                }
            }
        }
        if let Some(rt) = &mut self.rt {
            rt.set_options(options);
        }
        if self.rt_build.is_some() || self.rt_failed {
            return;
        }
        let make: Box<dyn FnOnce() -> RtMade + Send> = match &self.rt {
            None => {
                let (device, queue, textures) = (self.device.clone(), self.queue.clone(), self.tex_layout.clone());
                Box::new(move || RtMade::Tracer(Box::new(crate::rt_shadows::RtShadows::new(&device, &queue, &textures, options))))
            }
            Some(rt) => match rt.parts_maker(&self.device, &self.queue, &self.tex_layout, options) {
                Some(parts) => Box::new(move || RtMade::Parts(Box::new(parts()))),
                None => return,
            },
        };
        let started = std::time::Instant::now();
        let (tx, done) = std::sync::mpsc::sync_channel(1);
        // this renderer's cache, as for `start_pipeline_build`
        let cache = crate::pipeline_cache::capture(&self.device);
        let spawned = std::thread::Builder::new().name("aurora-ray-tracer".into()).spawn(move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            // (refused when ray tracing was turned off meanwhile: dropped)
            let _ = tx.send(make());
        });
        match spawned {
            Ok(worker) => {
                self.pipeline_workers.retain(|w| !w.is_finished());
                self.pipeline_workers.push(worker);
                // (what is made depends on the options alone: a tracer made
                // for some, then its parts for others, leaves the cache what a
                // tracer made for the others at once needs)
                let set = crate::pipeline_cache::set_key(&format!("ray tracer|{options:?}"));
                let cached = crate::pipeline_cache::set_known(set);
                self.rt_build = Some(RtBuild {
                    set,
                    cached,
                    noticed: self.settings_applied,
                    started,
                    done,
                });
            }
            Err(e) => {
                log::error!("cannot start the ray tracer's worker: {e}");
                self.rt_failed = true;
            }
        }
    }

    /// What was made for ray tracing, in `spent` ms, takes its place.
    fn take_ray_tracing(&mut self, made: RtMade, spent: u128) {
        match made {
            RtMade::Tracer(rt) => {
                log::info!("ray tracer made in {spent} ms on a worker");
                self.rt = Some(*rt);
            }
            RtMade::Parts(parts) => {
                log::info!("ray tracer: the effects turned on made in {spent} ms on a worker");
                if let Some(rt) = &mut self.rt {
                    rt.take(*parts);
                }
            }
        }
    }

    /// The DLSS model changed: the feature is made again with it, keeping
    /// DLSS's textures and every target (the model is read when the
    /// feature is made, nothing else depends on it). Without a DLSS to
    /// remake (one given up is let go), the targets are made again with
    /// one, unless Streamline refused to start on this device: only Preferences'
    /// button asks that again ([`crate::dlss::retry`]).
    fn remodel_dlss(&mut self) {
        let models = (self.settings.dlss_model, self.settings.dlss_rr_model);
        if let Some(taa) = self.taa.as_mut()
            && let Some((dlss, _)) = taa.dlss.as_mut()
        {
            dlss.remodel(models);
            if dlss.failed() {
                // FSR takes the next frame from nothing: its history is of
                // the frames before DLSS
                taa.dlss = None;
                taa.reset = true;
            }
        } else if self.dlss_wanted() && !crate::dlss::refused_here() {
            self.rebuild_targets();
        }
    }

    /// Preferences asked to try DLSS again ([`crate::dlss_retry`]): the
    /// targets are made again, and DLSS with them, from Streamline's start (its
    /// render size may differ from the fallback FSR drew at). The ask waits
    /// (not taken) while DLSS would not be made: another anti-aliasing,
    /// or a snapshot's targets in place, or a capture under way
    /// (`capturing`: a tiled photo's later tiles keep what its first drew).
    fn retry_dlss_if_asked(&mut self) {
        if !self.dlss_wanted() || self.snapshot_window.is_some() || self.capturing {
            return;
        }
        if crate::dlss::retry_asked(&mut self.dlss_retry) {
            // (a failed DLSS is not kept by the remake: `fits` is false for
            // those, so a new one is made. A working super resolution kept
            // on a Ray Reconstruction retry is made again as RR once the
            // pipelines with the guides are compiled, `rr_wanted`)
            self.rebuild_targets();
        }
    }

    /// `old`: the DLSS of the TAA this one replaces, and `aside` the one
    /// set aside (`dlss_aside`); the one that fits the new targets is
    /// kept. Also returns the bytes of the DLSS kept (0 when none), and
    /// the DLSS to set aside now: the window's while a snapshot draws, a
    /// snapshot's once back at the window (the next film frame's); any
    /// other is let go.
    fn make_taa(&self, old: Option<crate::dlss::Dlss>, aside: Option<crate::dlss::Dlss>) -> (Taa, u64, Option<crate::dlss::Dlss>) {
        let device = &self.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("taa"),
            entries: &[
                float_tex(0),
                tex_entry(1, wgpu::TextureSampleType::Depth),
                float_tex(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(4, wgpu::ShaderStages::FRAGMENT),
                float_tex(5),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("taa"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/taa.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("taa"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = make_pipeline(
            device,
            &module,
            &pl,
            PipeDesc {
                label: "taa",
                vs: "vs_taa",
                fs: Some("fs_taa"),
                vb: Vb::None,
                cull: None,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                a2c: false,
                samples: 1,
                format: Some(HDR_FORMAT),
                gbuf: None,
                albedo: false,
                range: None,
                depth_format: None,
                depth_bias: Default::default(),
                constants: &[],
                polygon_line: false,
                unclipped_depth: false,
            },
        );
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("taa params"),
            size: std::mem::size_of::<TaaU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let with_fsr = matches!(self.settings.aa, AntiAliasing::Fsr(_));
        // unread under FSR, whose own history replaces it
        let history_size = if with_fsr { (1, 1) } else { self.scene_size() };
        let mk = || {
            make_view(
                device,
                "taa history",
                history_size.0,
                history_size.1,
                HDR_FORMAT,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            )
            .1
        };
        let history = [mk(), mk()];
        // GTAO's normals already carry the motion when its targets exist
        let mut motion = None;
        let motion_read: &wgpu::TextureView = match &self.targets.gtao {
            Some(g) => &g.normals,
            None => motion.insert(
                make_view(
                    device,
                    "taa motion",
                    self.scene_size().0,
                    self.scene_size().1,
                    crate::gtao::NORMAL_FORMAT,
                    1,
                    // (copied for Ray Reconstruction, `RrInputs`)
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                )
                .1,
            ),
        };
        // the prepass and the blended faces whose motion was drawn beside
        // their depth (`fsr_blend_normal`), as FSR's below: one surface for
        // the depth and the motion of a pixel
        let taa_depth = match &self.targets.ao_depth {
            Some((_, view)) if taa_blend_motion() => view,
            _ => &self.targets.depth_ss,
        };
        let bg = |read: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("taa"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.targets.color),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(taa_depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(read),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(motion_read),
                    },
                ],
            })
        };
        let bind_groups = [bg(&history[1]), bg(&history[0])];
        let post_bg = |v: &wgpu::TextureView| self.post_taa_group(v);
        let post_bgs = [post_bg(&history[0]), post_bg(&history[1])];
        let display = self.taa_display();
        // FSR first: it is what draws when DLSS cannot, so with video
        // memory for one of the two it is FSR's, and a DLSS refused its
        // textures (Dlss::new's own error scope) leaves FSR drawing
        let fsr = with_fsr.then(|| self.make_fsr(motion_read, false));
        let mut kept = 0;
        let mut set_aside = None;
        // (not asked again on a device where Streamline refused to start: the
        // textures DLSS would make and drop at every remake, each frame of
        // a window's resize, and an error line each time; Preferences'
        // button asks again, `retry_dlss_if_asked`)
        let dlss = (with_fsr && !self.targets_shrunk && crate::dlss::wanted(self.settings.dlss) && !crate::dlss::refused_here())
            .then(|| {
                let snapshot = self.snapshot_window.is_some();
                let inputs = self.dlss_inputs(motion_read);
                let models = (self.settings.dlss_model, self.settings.dlss_rr_model);
                let mut pool: Vec<crate::dlss::Dlss> = old.into_iter().chain(aside).collect();
                let fitting = pool
                    .iter()
                    .position(|dlss| dlss.fits(device, self.scene_size(), display, models, &inputs));
                let fitting = fitting.map(|at| pool.swap_remove(at));
                // the window's kept through a snapshot, the snapshot's
                // through the window's frames between two of a film
                set_aside = pool.into_iter().find(|dlss| dlss.snapshot() != snapshot);
                match fitting {
                    // the targets made again at the same size: the
                    // feature stays, only what reads the targets is new
                    Some(mut dlss) => {
                        dlss.rebind(&inputs);
                        // (one made for a snapshot's targets reports for
                        // the window again, and the reverse)
                        dlss.serving(snapshot, !self.external);
                        kept = dlss.bytes();
                        let bg = post_bg(dlss.output());
                        Some((dlss, bg))
                    }
                    // a resize in progress: nothing of DLSS until the size
                    // holds (`dlss_after_resize`)
                    None if !snapshot && let Some(due) = crate::dlss::resizing(display, &self.dlss_last) => {
                        self.dlss_due.set(Some(due));
                        None
                    }
                    None => {
                        if !snapshot {
                            self.dlss_due.set(None);
                        }
                        // an out-of-memory scope of its own, as in
                        // `dlss_after_resize`: Dlss::new checks its
                        // textures, not its pipeline, buffer and bind
                        // groups, nor the post pass's group, and a refusal
                        // there under the callers' scope would refuse the
                        // whole set of targets, not only DLSS (FSR draws)
                        let (made, refused) = crate::gpu_alloc::scoped(device, || {
                            let dlss = crate::dlss::Dlss::new(
                                device,
                                &self.queue,
                                &self.lost,
                                self.scene_size(),
                                display,
                                models,
                                &inputs,
                                snapshot,
                                // (what Preferences says of DLSS is the window's:
                                // an external renderer, the second camera's or an
                                // eye of VR, falls back to FSR alone)
                                !self.external,
                            )?;
                            let bg = post_bg(dlss.output());
                            Some((dlss, bg))
                        });
                        // (the DLSS made is let go: its feature released
                        // once its frames are done, Dlss::retire; the next
                        // remake of the targets tries again)
                        if refused {
                            // (a snapshot's targets report nothing, as Dlss::new
                            // and `serving` have it: the window's DLSS stays)
                            crate::dlss::refused_memory("for the new targets", !self.external && !snapshot);
                            None
                        } else {
                            made
                        }
                    }
                }
            })
            .flatten();
        let taa = Taa {
            pipeline,
            layout,
            buffer,
            history,
            bind_groups,
            post_bgs,
            motion,
            fsr,
            dlss,
            // (made at the next frame, `follow_metalfx`)
            metalfx: None,
            parity: 0,
            reset: true,
        };
        (taa, kept, set_aside)
    }

    fn set_vsync(&mut self, vsync: bool) {
        self.set_presentation(vsync, self.fg_paced);
    }

    /// DLSS frame generation runs on this frame's window image
    /// (`RenderSettings::frame_generation`, and a DLSS to draw it with),
    /// while the main thread allows it (`fg_allowed`: the window in front).
    /// Left running behind another workspace, the window's first images
    /// once it was in front again waited up to 1 s each, for up to 11 s.
    fn fg_on(&self) -> bool {
        self.fg_allowed && self.settings.frame_generation() && self.taa.as_ref().is_some_and(|t| t.dlss.is_some())
    }

    /// Linux: sl-ngx's presenter runs for Reflex alone, real frames only
    /// (no frame generated, the hand-over's first frame left empty): Reflex
    /// On or On + Boost (`RenderSettings::dlss_reflex`, `AURORA_DLSS_REFLEX`)
    /// without frame generation, DLSS drawing, the window in front as for
    /// frame generation (`fg_allowed`), and a device with
    /// `VK_NV_low_latency2`. sl-ngx runs Reflex on its presenter's
    /// swapchain only, which is Fifo whatever the vsync setting.
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fn reflex_alone(&self) -> bool {
        !self.fg_on()
            && self.fg_allowed
            && self.taa.as_ref().is_some_and(|t| t.dlss.is_some())
            && crate::dlss::reflex_wanted(self.settings.dlss_reflex) != crate::DlssReflex::Off
            && crate::dlss::reflex_ready()
    }

    /// The presentation mode for the vsync setting, or Fifo while Linux's
    /// frame generation runs (`fg`): its two presents a frame are paced by
    /// the screen, the drawn frames at half its rate (dlss_fg.rs).
    /// `AURORA_PRESENT_MODE` wins over both (and keeps sl-ngx's presenter,
    /// Fifo only, from starting: `sync_fg_presenter`).
    fn set_presentation(&mut self, vsync: bool, fg: bool) {
        if (vsync, fg) == (self.vsync, self.fg_paced) {
            return;
        }
        self.vsync = vsync;
        self.fg_paced = fg;
        // The rule of the creation (present.rs): switching the setting in a
        // session ends on the mode a launch with that setting presents with.
        let forced = crate::present::forced().or(fg.then_some(wgpu::PresentMode::Fifo));
        let mode = crate::present::choose(&self.present_modes, vsync, forced);
        log::info!(
            "presentation: {} (vsync {}{})",
            crate::present::name(mode),
            if vsync { "on" } else { "off" },
            if fg { ", DLSS frame generation" } else { "" }
        );
        if mode == self.config.present_mode {
            return;
        }
        let renew = crate::present::renews_surface(self.config.present_mode, mode, fg);
        self.config.present_mode = mode;
        if self.external {
            return;
        }
        // (sl-ngx's presenter's swapchain is Fifo, its own: the mode is
        // the window's again once it stops)
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        if self.fg_presenter.is_some() {
            return;
        }
        if renew && self.renew_surface() {
            return;
        }
        self.quiet_fsr_fg();
        self.configure_window();
    }

    /// FSR frame generation's pacing thread ended before the window's
    /// swapchain is made again (frame_gen_present.rs): it polls the device
    /// and presents on a queue of its own, and NVIDIA's driver faulted in a
    /// poll of it (`vkGetSemaphoreCounterValue`) while the window was
    /// maximised and its targets were made again beside it. As DLSS
    /// frame generation's presenter pauses for every wait on the whole
    /// device (dlss.rs `pause_presenter`). The next frame starts another if
    /// frame generation is to run.
    fn quiet_fsr_fg(&mut self) {
        if let Some(fg) = &mut self.frame_gen {
            fg.stop_presenting();
        }
    }

    /// The window's surface made again and configured, before DLSS frame
    /// generation presents under Fifo (`present::renews_surface`: the
    /// driver's commit timer, stale since the last Fifo, held the swapchain
    /// for as long as frame generation had been off). False, with nothing
    /// changed, when the surface cannot be let go: off Wayland, a lost
    /// device, or the renderers of a VR session or of the second camera
    /// holding it (its picture may be in this frame's interface).
    fn renew_surface(&mut self) -> bool {
        if let Err(why) = self.remake_surface() {
            if why == SURFACE_SHARED {
                log::info!("presentation: the window's surface is shared (second camera), not made again for DLSS frame generation");
            }
            return false;
        }
        crate::present::configure_main(&self.surface, &self.device, &self.config);
        log::info!("presentation: the window's surface made again for DLSS frame generation");
        true
    }

    /// The window's surface let go and made afresh, not configured. Err,
    /// with nothing changed, when it cannot be let go (`renew_surface`).
    fn remake_surface(&mut self) -> Result<(), &'static str> {
        let Some(window) = self.window.clone() else {
            return Err("not on Wayland");
        };
        if self.lost.get() {
            return Err("the device is lost");
        }
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if self.xr_world.is_some() {
            return Err("a VR session holds the window");
        }
        if Arc::strong_count(&self.surface) != 1 {
            return Err(SURFACE_SHARED);
        }
        // (its swapchain may still hold the window: `fg_presenter_left`)
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        if self.fg_presenter_left.is_some() {
            return Err("sl-ngx's presenter still holds the window");
        }
        // A panic between the take and the write below (wgpu's drop of the
        // old surface, on a device lost meanwhile) would unwind into
        // `Drop` with the field moved out: abort instead, as below.
        struct AbortOnUnwind;
        impl Drop for AbortOnUnwind {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    log::error!("presentation: the window's surface panicked while let go");
                    std::process::abort();
                }
            }
        }
        let unwind = AbortOnUnwind;
        // SAFETY: the surface is taken out once and `self.surface` is
        // written again below, on every path that does not abort (a panic
        // meanwhile aborts: `unwind`), before anything reads it or `Drop`
        // lets it go.
        let old = unsafe { std::mem::ManuallyDrop::take(&mut self.surface) };
        // (the only holder, checked above: the old Vulkan surface, with the
        // driver's fifo and commit timer of the wl_surface, is gone before
        // the new one asks for its own)
        drop(old);
        // SAFETY: this is the window's renderer (`window` is None for any
        // other), and the host keeps the window until it is dropped.
        match unsafe { window.surface() } {
            Ok(surface) => self.surface = std::mem::ManuallyDrop::new(Arc::new(surface)),
            Err(e) => {
                // A Vulkan surface on a live window fails only for want of
                // memory; with the old one gone there is nothing to present
                // to, and nothing safe to leave in the field.
                log::error!("presentation: the window's surface could not be made again: {e}");
                std::process::abort();
            }
        }
        drop(unwind);
        Ok(())
    }

    /// The window configured at `config`, or with sl-ngx's presenter
    /// running, its swapchain sized: the window is the presenter's then,
    /// and no swapchain of wgpu's may be made on it (nor while one that
    /// could not be stopped is left).
    fn configure_window(&self) {
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        if let Some(presenter) = &self.fg_presenter {
            presenter.resize(self.config.width, self.config.height);
            return;
        }
        // (a presenter that could not be stopped may still hold the window:
        // configured at `config` once a later frame stops it,
        // `fg_presenter_left_ended`)
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        if self.fg_presenter_left.is_some() {
            return;
        }
        crate::present::configure_main(&self.surface, &self.device, &self.config);
    }

    /// Linux: sl-ngx's presenter started while frame generation runs, or
    /// Reflex alone ([`Renderer::reflex_alone`]), on a window surface made
    /// afresh, and stopped when neither does; before the presentation mode
    /// is set. Once it could not run, frame generation presents the
    /// prototype's way, and Reflex alone stays off, until neither is
    /// wanted (a first stall is tried again once, `FG_STALL_RETRY` later).
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fn sync_fg_presenter(&mut self) {
        use crate::dlss_fg::FgRefusal;
        // (none started while one that could not be stopped is left)
        if !self.fg_presenter_left_ended() {
            return;
        }
        let alone = self.reflex_alone();
        // (a presenter running for Reflex alone whose Reflex failed only
        // forces Fifo and copies each frame: stopped below, Reflex off
        // until it is next not wanted)
        if !alone {
            self.reflex_alone_failed = false;
        } else if !self.reflex_alone_failed && self.fg_presenter.as_ref().is_some_and(|p| !p.reflex()) {
            log::error!("DLSS: Reflex failed on sl-ngx's presenter, which ran for it alone: the presenter stops, Reflex stays off");
            self.reflex_alone_failed = true;
        }
        let want = !self.external && (self.fg_on() || (alone && !self.reflex_alone_failed));
        // (what the presenter's refusal leaves running, for the log)
        let fallback = if alone {
            "Reflex stays off"
        } else {
            "frame generation presents the prototype's way"
        };
        // (the second camera's hold on the surface ends: tried again)
        if !want || (self.fg_present_refused == Some(FgRefusal::SecondCamera) && Arc::strong_count(&self.surface) == 1) {
            self.fg_present_refused = None;
        }
        if !want {
            self.fg_stalls = (0, None);
        }
        // (a first stall tried again once, a while later: a second keeps
        // the prototype's way until the setting is next off)
        if self.fg_present_refused == Some(FgRefusal::Stalled)
            && let (1, Some(at)) = self.fg_stalls
            && at.elapsed() >= FG_STALL_RETRY
        {
            log::info!("DLSS: sl-ngx's presenter tried once more after its stall");
            self.fg_present_refused = None;
            self.fg_stalls.1 = None;
        }
        // (a mode forced for this launch, other than the presenter's Fifo,
        // keeps the window the viewer's: it presents both frames in it)
        if want
            && self.fg_present_refused.is_none()
            && crate::present::forced().is_some_and(|m| m != wgpu::PresentMode::Fifo && self.present_modes.contains(&m))
        {
            log::info!("DLSS: AURORA_PRESENT_MODE forces another mode than Fifo: sl-ngx's presenter does not start ({fallback})");
            self.fg_present_refused = Some(FgRefusal::PresentMode);
        }
        let want = want && self.fg_present_refused.is_none();
        if want == self.fg_presenter.is_some() {
            return;
        }
        if !want {
            self.stop_fg_presenter(None);
            return;
        }
        if let Err(why) = self.remake_surface() {
            self.fg_present_refused = Some(if why == SURFACE_SHARED {
                FgRefusal::SecondCamera
            } else {
                FgRefusal::Failed(why.to_string())
            });
            log::info!("DLSS: sl-ngx's presenter cannot have the window ({why}): {fallback}");
            return;
        }
        match crate::dlss::Presenter::new(&self.device, &self.lost, &self.surface, &self.config) {
            Ok(presenter) => {
                if alone {
                    log::info!("DLSS: sl-ngx's presenter started for Reflex alone, real frames only, under Fifo");
                }
                self.fg_presenter = Some(presenter);
                // (the ring made at the next frame)
                self.fg = None;
            }
            Err(why) => {
                log::warn!("DLSS: sl-ngx's presenter did not start ({why:?}): {fallback}");
                self.fg_present_refused = Some(why);
                crate::present::configure_main(&self.surface, &self.device, &self.config);
            }
        }
    }

    /// Linux: sl-ngx's presenter stopped (with the reason it failed, if
    /// it did), its ring let go and the window configured again.
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fn stop_fg_presenter(&mut self, failed: Option<crate::dlss_fg::FgRefusal>) {
        if let Some(why) = failed {
            log::error!("DLSS: sl-ngx's presenter stops: {why:?}; frame generation presents the prototype's way, Reflex alone stays off");
            if why == crate::dlss_fg::FgRefusal::Stalled {
                self.fg_stalls = (self.fg_stalls.0 + 1, Some(Instant::now()));
            }
            self.fg_present_refused = Some(why);
        }
        if let Some(mut presenter) = self.fg_presenter.take() {
            // (every frame handed over released by it, before the images go)
            if presenter.end() {
                self.fg = None;
                drop(presenter);
                crate::present::configure_main(&self.surface, &self.device, &self.config);
            } else {
                // Streamline's lock not had: the presenter may still read
                // the ring, which is left to it (`Presenter::end`), and its
                // swapchain may still hold the window: configured once a
                // later frame stops it
                std::mem::forget(self.fg.take());
                self.fg_presenter_left = Some(presenter);
            }
        }
    }

    /// Linux: true once no presenter that could not be stopped is left
    /// (`fg_presenter_left`): tried again here, and the window configured
    /// when it stops.
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fn fg_presenter_left_ended(&mut self) -> bool {
        let Some(presenter) = self.fg_presenter_left.as_mut() else {
            return true;
        };
        if !presenter.end() {
            return false;
        }
        self.fg_presenter_left = None;
        crate::present::configure_main(&self.surface, &self.device, &self.config);
        true
    }

    /// Frame generation's images made at `size` (the ring handed to
    /// sl-ngx's presenter, or the prototype's), under the video memory's
    /// error scope. False, with none, when it refuses them: remembered for
    /// that size, where frame generation stays off and the frame presents
    /// as drawn. The images they replace go first (with the presenter, the
    /// caller has paused it and seen every frame released).
    fn make_fg(&mut self, size: (u32, u32), format: wgpu::TextureFormat, ring: bool) -> bool {
        self.fg = None;
        if self.fg_refused == Some((size, ring)) {
            return false;
        }
        let (made, refused) = crate::gpu_alloc::scoped(&self.device, || {
            crate::dlss_fg::FrameGen::new(&self.device, &self.queue, size, format, ring)
        });
        if self.memory_refused(refused) {
            log::warn!(
                "DLSS frame generation: the video memory refused its images at {}x{}: off at this size",
                size.0,
                size.1
            );
            self.fg_refused = Some((size, ring));
            return false;
        }
        (self.fg, self.fg_refused) = (Some(made), None);
        true
    }

    /// Windows: frame generation's image before the interface let go,
    /// once Streamline is through with it: it reads it at the present, on
    /// its own queue, which wgpu does not track ([`crate::dlss::after_streamline`]).
    /// Only after the present that last named it, as every caller is.
    #[cfg(windows)]
    fn fg_hudless_drop(&mut self) {
        if let Some(hudless) = self.fg_hudless.take() {
            crate::dlss::after_streamline(&self.queue, hudless);
        }
    }

    /// Linux: with sl-ngx's presenter, this frame's slot of the ring (made
    /// or made again at the window's size), once the presenter has read
    /// what it held. False without the presenter, or when it stopped.
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fn fg_slot(&mut self) -> bool {
        let Some(presenter) = &self.fg_presenter else {
            return false;
        };
        let (size, format) = ((self.config.width, self.config.height), self.config.format);
        if self.fg.as_ref().is_none_or(|fg| !fg.fits(size, format, true)) {
            // (the old ring's images may still be read: the presenter
            // paused, and every frame it took released, before they go)
            // (a refused pause stopped the presenter: what it took is
            // never released, so nothing is waited for)
            let paused = presenter.pause();
            let refused = paused.refused();
            let settled = refused.is_none() && presenter.settle();
            let made = settled && self.make_fg(size, format, true);
            drop(paused);
            if !made {
                use crate::dlss_fg::FgRefusal;
                let why = if let Some(r) = refused {
                    FgRefusal::Failed(format!("slngxPresenterPause: {r}"))
                } else if settled {
                    FgRefusal::Failed(String::from("the video memory refused its images"))
                } else {
                    FgRefusal::Stalled
                };
                self.stop_fg_presenter(Some(why));
                return false;
            }
        }
        let (Some(presenter), Some(fg)) = (&self.fg_presenter, &mut self.fg) else {
            return false;
        };
        let wait = fg.advance();
        if wait != 0 && !presenter.wait_released(wait) {
            self.stop_fg_presenter(Some(crate::dlss_fg::FgRefusal::Stalled));
            return false;
        }
        true
    }

    /// Linux: this frame handed to sl-ngx's presenter, once submitted:
    /// the generated frame as shown, if one was made, and the real one.
    /// True when it was taken (it will be presented).
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    fn fg_hand_over(&mut self, generated: bool) -> bool {
        let (Some(presenter), Some(fg)) = (&mut self.fg_presenter, &mut self.fg) else {
            return false;
        };
        let size = fg.size();
        let shown = fg.shown().filter(|_| generated).map(|t| (t, size));
        let r = presenter.hand_over(&self.queue, shown, (fg.real(), size), FG_HAND_OVER_WAIT);
        match r {
            Ok(Some(value)) => {
                fg.handed(value);
                fg.presented_generated += u64::from(generated);
                fg.presented_real += 1;
                true
            }
            Ok(None) => {
                fg.not_taken += 1;
                false
            }
            Err(why) => {
                self.stop_fg_presenter(Some(crate::dlss_fg::FgRefusal::Failed(why)));
                false
            }
        }
    }

    /// Frame generation as it runs, for Preferences (`dlss_fg::status`):
    /// published once a second while it runs on the window (`on`), and
    /// taken back once it stops.
    fn publish_fg_status(&mut self, on: bool) {
        use crate::dlss_fg::{FgStatus, Meter};
        if !on || self.external {
            if self.fg_meter.take().is_some() {
                crate::dlss_fg::set_status(None);
            }
            return;
        }
        let now = Instant::now();
        if self.fg_meter.is_none() {
            let totals = self.fg_totals();
            self.fg_meter = Some(Meter::new(now, totals));
            return;
        }
        if !self.fg_meter.as_mut().is_some_and(|m| m.frame(now)) {
            return;
        }
        let totals = self.fg_totals();
        let Some(measured) = self.fg_meter.as_mut().map(|m| m.take(now, totals)) else {
            return;
        };
        #[allow(unused_mut)] // (set by platform below)
        let mut status = FgStatus {
            drawn_fps: measured.drawn_fps,
            shown_fps: measured.shown_fps,
            per_drawn: measured.per_drawn,
            ..FgStatus::default()
        };
        #[cfg(target_os = "linux")]
        {
            use crate::dlss_fg::FgShown;
            status.shown = FgShown::TwoPresents(None);
            #[cfg(feature = "dlss")]
            match &self.fg_presenter {
                Some(presenter) => {
                    status.shown = FgShown::Presenter;
                    status.reflex = presenter.reflex() && presenter.stats().is_some_and(|st| st.low_latency != 0);
                    status.reflex_failed = presenter.reflex_failed();
                }
                None => status.shown = FgShown::TwoPresents(self.fg_present_refused.clone()),
            }
        }
        // (Windows: Streamline paces and counts its presents, `fg_totals`;
        // Reflex in low-latency mode is what frame generation was allowed
        // on. Off at this size for want of its image before the interface:
        // the viewer holds it.)
        #[cfg(windows)]
        {
            use crate::dlss_fg::{FgHeld, FgShown};
            let size = wgpu::Extent3d {
                width: self.config.width,
                height: self.config.height,
                depth_or_array_layers: 1,
            };
            status.shown = if self.fg_hudless_refused == Some(size) {
                FgShown::StreamlineHeld(FgHeld::Memory)
            } else {
                self.taa
                    .as_ref()
                    .and_then(|t| t.dlss.as_ref())
                    .map_or(FgShown::Streamline(None), |(d, _)| d.fg_shown())
            };
            status.reflex = true;
        }
        crate::dlss_fg::set_status(Some(status));
    }

    /// Linux: Reflex alone as it runs, for Preferences
    /// (`dlss_fg::reflex_alone`), published when it changes.
    fn publish_reflex_alone(&mut self) {
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        let now = if !self.external && self.reflex_alone() {
            use crate::dlss_fg::ReflexAlone;
            Some(match (&self.fg_presenter, &self.fg_present_refused) {
                // (its presenter stopped on it: `sync_fg_presenter`)
                _ if self.reflex_alone_failed => ReflexAlone::Failed,
                (Some(p), _) if p.reflex() => ReflexAlone::Running,
                (Some(_), _) => ReflexAlone::Failed,
                (None, Some(why)) => ReflexAlone::Refused(why.clone()),
                // (not started yet: the next frame's)
                (None, None) => return,
            })
        } else {
            None
        };
        #[cfg(not(all(feature = "dlss", target_os = "linux")))]
        let now = None;
        // (a second camera's or an outside frame's renderer publishes
        // nothing: the line is the window's)
        if !self.external && self.reflex_alone_shown.as_ref() != Some(&now) {
            crate::dlss_fg::set_reflex_alone(now.clone());
            self.reflex_alone_shown = Some(now);
        }
    }

    /// Frame generation's running totals of frames shown and of real
    /// frames shown: on Linux sl-ngx's presenter's (what the screen showed,
    /// with present timing; else what it presented), or the prototype's
    /// presents; on Windows what Streamline presented, and the frames
    /// drawn while it was asked on.
    fn fg_totals(&self) -> Option<(u64, u64)> {
        #[cfg(windows)]
        if let Some((dlss, _)) = self.taa.as_ref().and_then(|t| t.dlss.as_ref()) {
            return Some(dlss.fg_totals());
        }
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        if let Some(presenter) = &self.fg_presenter {
            let st = presenter.stats()?;
            return Some(if st.present_timing != 0 {
                (st.generated_shown + st.real_shown, st.real_shown)
            } else {
                (st.generated_presented + st.real_presented, st.real_presented)
            });
        }
        self.fg
            .as_ref()
            .filter(|_| cfg!(target_os = "linux"))
            .map(|fg| (fg.presented_generated + fg.presented_real, fg.presented_real))
    }

    // ---------------------------------------------------------------- frame

    fn cascade_matrices(&self, f: &FrameParams) -> ([Mat4; CASCADES], [f32; CASCADES]) {
        let far = f.far.min(f.shadow_distance).max(16.0);
        let splits = [far * 0.08, far * 0.3, far];
        // the whole photo's proportions when a frame draws one of its tiles
        // (the render size is the tile's): cascades fitted to a tile, centred
        // on the view axis and as narrow as the tile, left the receivers of
        // the tiles off that axis outside them
        let aspect = (self.config.width as f32 * f.photo_tile.x_axis.x) / (self.config.height.max(1) as f32 * f.photo_tile.y_axis.y);
        let inv_view = f.view.inverse();
        let light_dir = -f.sun_dir.normalize_or(Vec3::Z);
        let mut out = [Mat4::IDENTITY; CASCADES];
        let mut near = f.near;
        for (i, &split) in splits.iter().enumerate() {
            // frustum slice corners in view space
            let th = (f.fov_y * 0.5).tan();
            let mut corners = Vec::with_capacity(8);
            for &d in &[near, split] {
                let h = d * th;
                let w = h * aspect;
                for &(sx, sy) in &[(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    corners.push(inv_view.transform_point3(Vec3::new(sx * w, sy * h, -d)));
                }
            }
            let center = corners.iter().fold(Vec3::ZERO, |a, c| a + *c) / 8.0;
            let radius = corners.iter().map(|c| c.distance(center)).fold(0.0f32, f32::max).max(1.0);
            let radius = (radius * 16.0).ceil() / 16.0;
            let up = if light_dir.z.abs() > 0.99 { Vec3::Y } else { Vec3::Z };
            let eye = center - light_dir * (radius + crate::shadow_cull::CASCADE_DEPTH_PAD);
            let mut view = glam::camera::rh::view::look_at_mat4(eye, center, up);
            // snap to texel grid to avoid shimmering when the camera moves.
            // The grid is anchored on a world point near the cascade (its
            // center rounded to a lattice of the cascade's radius), not on
            // the region origin: the grid turns with the sun around its
            // anchor, and from ~200 m away it swept the shadows by up to
            // ~12 texels a second near the camera (visible jumps as the EEP
            // sun moves); from the cell it is 20-80 times slower, a slow
            // glide like Firestorm (which does not snap). The anchor only
            // changes when the camera crosses a cell.
            let texel = 2.0 * radius / self.shadow_size as f32;
            let anchor = shadow_anchor(center, radius);
            let origin = view.transform_point3(anchor);
            let snapped = Vec3::new((origin.x / texel).round() * texel, (origin.y / texel).round() * texel, origin.z);
            view = Mat4::from_translation(snapped - origin) * view;
            let depth = radius * 2.0 + 2.0 * crate::shadow_cull::CASCADE_DEPTH_PAD;
            let proj = glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.1, depth);
            out[i] = proj * view;
            near = split;
        }
        (out, splits)
    }

    /// Fill the uniform block for a camera (main view or a reflection).
    ///
    /// `eye`: the position `view` looks from when it is known exactly (the
    /// main camera), for the eye-relative transform of the objects.
    fn frame_uniforms(
        &self,
        f: &FrameParams,
        view: Mat4,
        eye: Option<Vec3>,
        cascades: &[Mat4; CASCADES],
        splits: &[f32; CASCADES],
    ) -> FrameU {
        let vp = f.proj * view;
        let inv_view = view.inverse();
        let camera_pos = inv_view.transform_point3(Vec3::ZERO);
        let mut u = FrameU::zeroed();
        let area = self.water_effects.rain_area;
        u.rain = [f.rain.clamp(0.0, 1.0), area[0], area[1], area[2]];
        u.rain_wet = self.rain_wet.uniform;
        u.rain_wet_step = self.rain_wet.step;
        u.snow_cover = self.rain_wet.snow_cover;
        u.snow_cover[3] = f.rain_look.snow_detail as f32;
        // + 8: "Snow settles" off, no lying snow drawn (env.wgsl
        // `snow_hidden`)
        if !f.rain_look.snow_settles {
            u.snow_cover[2] += 8.0;
        }
        u.snow_trail = self.snow_trail.uniform;
        // my avatar: deep snow's grid centred on it, not on the camera (an
        // orbiting camera would move it, and its cells resample what they
        // cover: narrow strips spiking as it pans)
        // zw: deep snow's grid (`DeepSnowMesh::uniform`, env.wgsl
        // `snow_mesh_grid`), the draw's own
        let [reach, grid] = DeepSnowMesh::new(f.rain_look.quality, f.rain_look.deep_reach).uniform();
        u.snow_trail_step = [f.rain_look.trail_centre[0], f.rain_look.trail_centre[1], reach, grid];
        u.snow_stamps = f.rain_look.snow_stamps;
        for (i, z) in f.rain_look.snow_stamp_z.iter().enumerate() {
            u.snow_stamp_z[i / 4][i % 4] = *z;
        }
        u.lightning = f.rain_look.lightning;
        u.aurora = f.rain_look.aurora;
        // the base map's corner, on its own texels (32 at a time)
        let base_origin = snow_base_corner(f.rain_look.trail_centre);
        u.snow_far = [
            f.rain_look.snow_distance,
            f.rain_look.snow_rough as f32,
            base_origin[0],
            base_origin[1],
        ];
        // centred on the main camera in every pass (`f` is the main view's,
        // reflections and probes included)
        u.curvature = Curvature::new(f.camera_pos, f.curvature).uniform();
        // the height fog in every view; the main view may read the volume
        // instead (render_frame)
        if let Some((look, ground)) = &self.fog_terms {
            let forward = crate::light_tiles::view_forward(view);
            u.fog_look[..4].copy_from_slice(&crate::fog::frame_terms(look, &f.sky, *ground, forward, crate::fog::MODE_HEIGHT));
            // the ground the fog lies on, in every view (binding 35)
            if let Some([x, y, side]) = self.fog.as_ref().and_then(|f| f.ground_rect()) {
                u.fog_look[6] = [x, y, side, 0.0];
            }
        }
        u.rain_look = [
            f32::from(u8::from(f.rain_look.puddles)),
            f.rain_look.distance,
            f.rain_look.quality.min(2) as f32,
            if f.rain_look.snow > 0.0 {
                f.rain_look.snow.clamp(0.5, 2.0)
            } else {
                0.0
            },
        ];
        u.rain_wind = [f.rain_look.drift[0], f.rain_look.drift[1], f.rain_look.wind[0], f.rain_look.wind[1]];
        u.weather_tint = f
            .rain_look
            .tint
            .uniform(f.rain_look.gust, f.rain_look.fall_speed, f.rain_look.flutter, f.rain_look.sand);
        if let Some(d) = &f.debris {
            for (k, list) in d.pictures.iter().enumerate() {
                u.debris_pictures[k * 2] = [list[0], list[1], list[2], list[3]];
                u.debris_pictures[k * 2 + 1] = [list[4], list[5], list[6], list[7]];
            }
        }
        u.selection_color = f.selection_color;
        // (object.wgsl fs_selection_pattern; 0: its procedural stand-in)
        u.features[FEATURE_FACE_SELECT_SLOT] = f.face_select_texture;
        u.part_joints = [
            [f.part_joints[0], f.part_joints[1], f.part_joints[2], f.part_joints[3]],
            [f.part_joints[4], f.part_joints[5], f.part_joints[6], f.part_joints[7]],
        ];
        u.part_classes = std::array::from_fn(|i| std::array::from_fn(|j| f.part_classes[i * 4 + j]));
        u.rez_gradient = f.rez_gradient;
        u.view_proj = vp.to_cols_array_2d();
        u.inv_view_proj = vp.inverse().to_cols_array_2d();
        u.inv_view_proj_rot = inv_view_proj_rot(f.proj, view).to_cols_array_2d();
        if eye_relative_enabled() {
            let origin = eye.unwrap_or(camera_pos);
            u.eye_view_proj = eye_view_proj(f.proj, view, origin, eye.is_some()).to_cols_array_2d();
            u.eye = origin.extend(0.0).to_array();
        } else {
            u.eye_view_proj = u.view_proj;
        }
        u.camera_pos = camera_pos.extend(f.time).to_array();
        u.anim_clock = self.anim_now;
        u.sun_dir = f.sun_dir.normalize_or(Vec3::Z).extend(f.sun_visible).to_array();
        u.sun_color = f.sun_color.extend(1.0).to_array();
        u.sky_zenith = f.sky_zenith.extend(1.0).to_array();
        u.sky_horizon = f.sky_horizon.extend(1.0).to_array();
        u.ground_color = f.ground_color.extend(1.0).to_array();
        u.fog = f.fog_color.extend(f.fog_density).to_array();
        let n_lights = f.lights.len().min(MAX_LIGHTS);
        u.params = [f.exposure, f.water_height, if f.shadows { 1.0 } else { 0.0 }, n_lights as f32];
        // the light the sun's shadows let through, in every pass: the
        // reflections darken their shadows as the view does
        u.soft[1] = 1.0 - f.shadow_intensity.clamp(0.0, 1.0);
        let pixel_splits = self.shadow_path & crate::shadow_cull::path::PIXEL_SPLITS != 0;
        // the whole list for every fragment; the main view narrows it (render)
        u.light_sets = LightSets::whole();
        u.cascade_splits = [splits[0], splits[1], splits[2], if pixel_splits { 1.0 } else { 0.0 }];
        u.screen = [
            self.scene_size().0 as f32,
            self.scene_size().1 as f32,
            1.0 / self.scene_size().0 as f32,
            1.0 / self.scene_size().1 as f32,
        ];
        let right = inv_view.transform_vector3(Vec3::X).normalize_or(Vec3::X);
        let up = inv_view.transform_vector3(Vec3::Y).normalize_or(Vec3::Z);
        u.cam_right = right.extend(0.0).to_array();
        u.cam_up = up.extend(f.water_height).to_array();
        // water
        let w = &f.water;
        let lin = |c: Vec3| {
            let f = |x: f32| {
                if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
            };
            Vec3::new(f(c.x), f(c.y), f(c.z))
        };
        let kd = w.fog_density;
        let mut kd_under = kd;
        let fog_mod = w.underwater_fog_mod.clamp(0.0, 10.0);
        if fog_mod > 0.0 {
            if kd_under < 0.0 && fog_mod != fog_mod.round() {
                kd_under = 1.0;
            }
            kd_under = kd_under.powf(fog_mod);
        }
        // SL uses the clamped light norm's GL z component (world x) here
        let ks = 1.0 / f.sky.light_norm.x.max(0.3);
        u.water_air[1] = f32::from(u8::from(f.hide_water));
        let (area, void) = f.void_water.unwrap_or(([f32::MIN, f32::MIN, f32::MAX, f32::MAX], f.water_height));
        u.water_air[2] = void;
        u.water_void = area;
        u.water_fog = lin(w.fog_color.max(Vec3::ZERO)).extend(kd.max(0.0)).to_array();
        u.water_params = [ks, w.fresnel_scale, w.fresnel_offset, w.blur_multiplier];
        u.water_waves = [w.wave1.x, w.wave1.y, w.wave2.x, w.wave2.y];
        u.water_normal = w
            .normal_scale
            .extend(if kd_under.is_finite() { kd_under.max(0.0) } else { 1.0 })
            .to_array();
        // sky
        let s = &f.sky;
        u.sky_light = s.light_norm.extend(s.sun_moon_glow_factor).to_array();
        u.sky_sunlight = s.sunlight.extend(s.cloud_shadow).to_array();
        u.sky_ambient = s.ambient.extend(s.density_multiplier).to_array();
        u.sky_blue_horizon = s.blue_horizon.extend(s.haze_horizon).to_array();
        u.sky_blue_density = s.blue_density.extend(s.haze_density).to_array();
        u.sky_glow = s.glow.extend(s.max_y.max(1.0)).to_array();
        u.sky_cloud_color = s.cloud_color.extend(s.cloud_scale).to_array();
        u.sky_cloud_pd1 = s.cloud_pos_density1.extend(s.cloud_variance).to_array();
        u.sky_cloud_pd2 = s.cloud_pos_density2.extend(s.hdr_scale).to_array();
        u.sky_sun = s.sun_dir.extend(s.sun_scale).to_array();
        u.sky_moon = s.moon_dir.extend(s.moon_scale).to_array();
        u.sky_misc = [s.dome_offset, s.dome_radius, s.moon_brightness, s.star_brightness];
        u.tex_slots = [s.cloud_texture, s.sun_texture, s.moon_texture, w.normal_texture];
        // lighting model: 1 classic, 2 linear SL lighting without tone mapping, 0 HDR
        let ll_mode = if s.classic {
            1.0
        } else if s.no_post {
            2.0
        } else {
            0.0
        };
        // z: the PBR materials' occlusion applied (eval_material)
        u.sky_ll = [ll_mode, s.distance_multiplier, if pbr_occlusion_now() { 1.0 } else { 0.0 }, 0.0];
        // w: colored sky ambient (common.wgsl colored_sky_ambient)
        u.sky_obj_light = s.object_sunlight.extend(if s.colored_ambient { 1.0 } else { 0.0 }).to_array();
        u.sky_optics = [s.moisture_level, s.droplet_radius, s.ice_level, 0.0];
        u.sky_optics_tex = [s.rainbow_texture, s.halo_texture, 0, 0];
        u.sky_stars = s.stars.uniform();
        u.sky_star_pass = [0.0; 4];
        u.studio_aurora = s.studio_aurora;
        // (common.wgsl FEATURE_NO_EMISSIVE, FEATURE_TEMPORAL_AA: DLSS and
        // the other upscalers are under `Fsr`)
        let temporal_aa = matches!(self.settings.aa, AntiAliasing::Taa | AntiAliasing::Fsr(_));
        u.features[0] = u32::from(!self.settings.hdr) | if temporal_aa { FEATURE_TEMPORAL_AA } else { 0 };
        // Aurora Weather: the shelter map's slot + 1, 0 when it is not drawn
        // (env.wgsl `rain_shelter_on`)
        u.features[1] = self.rain_shelter_map(f).map_or(0, |(k, _)| k as u32 + 1);
        for (i, m) in cascades.iter().enumerate() {
            u.cascade_vp[i] = m.to_cols_array_2d();
        }
        for (i, l) in f.lights.iter().take(MAX_LIGHTS).enumerate() {
            u.lights[i] = LightU {
                pos_radius: l.position.extend(l.radius).to_array(),
                color_falloff: l.color.extend(l.falloff).to_array(),
            };
            if let Some(p) = &l.projector {
                u.projectors[i] = ProjectorU {
                    matrix: p.matrix.to_cols_array_2d(),
                    origin: p.origin.extend(p.focus).to_array(),
                    dir: p.direction.extend(p.range).to_array(),
                    params: [p.near, p.ambiance, 0.0, 0.0],
                    tex: [p.texture, 0, 0, 0],
                };
                u.light_projectors[i / 32] |= 1 << (i % 32);
            }
        }
        u.spot_lights = [[-1; 4]; SPOT_SHADOWS / 4];
        for (k, (spot, vp)) in spot_shadow_views(f, self.shadow_count as usize, self.rain_shelter_map(f), self.traced_projectors())
            .into_iter()
            .enumerate()
            .filter_map(|(k, v)| Some((k, v?)))
        {
            u.spot_vp[k] = vp.to_cols_array_2d();
            u.spot_fade[k / 4][k % 4] = 1.0 - spot.fade.clamp(0.0, 1.0);
            // the shelter map lights nothing (its light is no index)
            if spot.light == u32::MAX {
                u.spot_lights[k / 4][k % 4] = RAIN_SHELTER_LIGHT;
                continue;
            }
            u.spot_lights[k / 4][k % 4] = spot.light as i32;
            if let Some(p) = u.projectors.get_mut(spot.light as usize) {
                p.tex[1] = k as u32 + 1;
            }
        }
        u
    }

    /// A frame with no render targets: the interface over black, none of
    /// the passes that need the targets, its glass and blur left out. Its
    /// markers are taken out as the full frame takes them.
    fn interface_alone(&mut self, target: &wgpu::Texture, ui: Option<crate::ui_frame::UiFrame>) -> Vec<wgpu::CommandBuffer> {
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("interface alone"),
        });
        let mut cmds = Vec::new();
        let mut screen = None;
        // (none on a device lost since the frame began; one lost later is
        // taken at the upload below, #3844)
        let mut ui = ui.filter(|_| !self.lost.get());
        if let Some(ui) = &mut ui {
            crate::ui_world::take_end(&mut ui.primitives);
            crate::ui_blur::take_boundary(&mut ui.primitives);
            crate::ui_glass::skip(&mut ui.primitives);
            crate::label_depth::skip(&mut ui.primitives);
            // the previews draw into targets of their own: they stay, and
            // egui-wgpu gets meshes, not callbacks it does not know
            crate::second_view::replace(&mut ui.primitives, self.second_view_texture());
            self.previews.render(
                crate::preview::Shower::Viewer,
                &self.device,
                &self.queue,
                &mut encoder,
                &mut self.egui,
                &mut ui.primitives,
                ui.pixels_per_point,
            );
            crate::look_thumbs::resolve(self.look_thumbs.as_ref(), &mut ui.primitives);
            let sd = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.config.width, self.config.height],
                pixels_per_point: ui.pixels_per_point,
            };
            // checked again after the previews, the upload guarded (#3844):
            // without it, no screen and no interface drawn
            let (egui, device, queue) = (&mut self.egui, &self.device, &self.queue);
            if !self.lost.get()
                && let Some(uploaded) = crate::device_lost::ui_upload_guarded(&self.lost, || {
                    egui.update_buffers(device, queue, &mut encoder, &ui.primitives, &sd)
                })
            {
                cmds = uploaded;
                screen = Some(sd);
            }
        }
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("interface alone"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            if let (Some(ui), Some(sd)) = (&ui, &screen) {
                let uploaded = crate::ui_frame::meshes_uploaded(&ui.primitives);
                let jobs = crate::ui_frame::paint_jobs(&ui.primitives, uploaded);
                self.egui.render(&mut pass, &jobs, sd);
            }
        }
        cmds.push(encoder.finish());
        cmds
    }

    /// What a frame gives back: its statistics, the readbacks that have
    /// arrived, the packet's buffers.
    fn result(&mut self, index: u64, stats: RenderStats, captured: Option<(u32, u32, Vec<u8>)>, spent: Spent) -> FrameResult {
        let cube_face = std::mem::take(&mut self.cube_step).is_some();
        // (a face of a 360° capture is answered by nothing: it stays on the
        // GPU, and the main thread did not wait for it)
        // (a film frame drawn at its size is no photo: its pixels come back
        // in `films`, a later frame's result once the GPU is done)
        let film = self.film_reads.end_frame();
        // (nor is a sub-frame of a shutter: nothing answers it)
        let sub_frame = self.shutter_now.take().is_some_and(|s| !s.last());
        let snapshot = self.end_snapshot() && !cube_face && !film && !sub_frame;
        // the shutter's sum goes some frames after the last render's
        // (the window's own frames come between a render's sub-frames)
        self.shutter_idle = if film || sub_frame {
            0
        } else {
            self.shutter_idle.saturating_add(1)
        };
        if self.shutter_idle > SHUTTER_KEPT_FRAMES
            && let Some(accum) = &mut self.shutter
        {
            accum.release();
        }
        if self.film_reads.busy() {
            self.lost.poll(&self.device);
        }
        let films = self.film_reads.answers();
        FrameResult {
            index,
            stats,
            hover: self.depth_pick.latest(),
            picks: self.depth_pick.take_click_answers(),
            drawn: self.drawn_pick.take_answers(),
            part_pick: self.part_pick.take_answer(),
            cull: self.cull.last,
            captured,
            snapshot,
            equirect: None,
            histogram: self.histogram.take(),
            thumbnails: self.thumbnails.take(),
            // (`render` fills it once the windows outside are drawn)
            outside: Vec::new(),
            films,
            rt: self.rt.as_ref().map_or(0, |rt| rt.made),
            lost_textures: std::mem::take(&mut self.lost_textures),
            spent,
        }
    }

    /// A photo frame draws every pass at the photo's size: the render size
    /// (`config`, which every pass reads) takes it for this frame, the
    /// swapchain keeps the window's (it is not reconfigured). The faces of a
    /// 360° capture (`SnapshotSpec::cube`) share one set of targets: they are
    /// made for the first face and kept until the frame after the last.
    fn begin_snapshot(&mut self, s: SnapshotSpec) {
        let held = self.cube_hold && self.snapshot_window.is_some();
        if !held {
            self.snapshot_window = Some((self.config.width, self.config.height));
        }
        let same = held && (self.config.width, self.config.height) == (s.width, s.height);
        // the stochastic transparency's targets go before the photo's memory
        // is taken: its tiles (and the 360° faces) draw the sorted order
        if let Some(st) = &mut self.st {
            st.release();
        }
        // the view's last lit frame outlives its targets: the photo's
        // traced indirect light reads it
        if let (Some(rt), Some(t)) = (&mut self.rt, &self.targets.rt) {
            rt.hold_screen(t, &self.targets.scene_copy, &self.targets.depth_ss);
        }
        self.config.width = s.width;
        self.config.height = s.height;
        // (a run of captures drawn without Ray Reconstruction's guides
        // goes on: the window between them keeps super resolution's
        // pipelines until none has followed for `DLSS_ASIDE`,
        // `end_snapshot_rr_off`)
        if let Some(released) = &mut self.snapshot_rr_off {
            *released = None;
        }
        self.gtao.photo = Some(s.photo);
        self.cube_step = s.cube.map(usize::from);
        if self.cube_step == Some(0)
            && let Some(cube) = &mut self.cube
        {
            // (a face lost before it was drawn must not pass for the last
            // capture's)
            cube.reset();
        }
        self.cube_keep = s
            .cube
            .is_some_and(|step| usize::from(step) + 1 < crate::equirect::CAPTURE_CAMERAS.len());
        if same {
            // the face before left its images in the history of the passes
            // that remember the last frame: each face starts afresh (the
            // targets made again do that by themselves)
            self.occlusion.invalidate();
            self.depth_pick.scene_changed();
            self.prev_view_proj = None;
            self.prev_motion_view = None;
            if let Some(taa) = &mut self.taa {
                taa.reset = true;
            }
            // Ray Reconstruction refused during the face before (its
            // evaluate failed): super resolution draws the faces left, made
            // again here since the targets stay
            if self.taa.as_ref().is_some_and(|t| t.fsr.is_some() && t.dlss.is_none()) && self.dlss_wanted() && self.snapshot_rr_refused() {
                let device = self.device.clone();
                let (_, refused) = crate::gpu_alloc::scoped(&device, || self.remake_taa());
                // (refused, the next try makes every target again, the TAA
                // history with them)
                first_use(&mut self.oom, "TAA history", true, refused && !self.lost.get());
            }
        } else {
            self.rebuild_targets();
        }
    }

    /// Back to the window's size after a photo frame, however it ended; a
    /// face of a 360° capture that is not the last keeps the targets for the
    /// next one. True when the frame was a photo's.
    fn end_snapshot(&mut self) -> bool {
        if self.snapshot_window.is_none() {
            return false;
        }
        if std::mem::take(&mut self.cube_keep) {
            self.cube_hold = true;
            return true;
        }
        self.release_snapshot();
        true
    }

    /// The window's size again, the targets made for it.
    fn release_snapshot(&mut self) {
        self.cube_hold = false;
        self.cube_keep = false;
        // (the window keeps super resolution for a film's next frame,
        // `end_snapshot_rr_off`)
        if let Some(released) = &mut self.snapshot_rr_off {
            *released = Some(Instant::now());
        }
        let Some((w, h)) = self.snapshot_window.take() else {
            return;
        };
        // the video memory at the photo's peak (its targets still alive)
        log::info!(
            "snapshot {} x {}: {} MB of video memory at its peak, {} sample(s) per pixel",
            self.config.width,
            self.config.height,
            self.live_bytes() >> 20,
            self.msaa_samples
        );
        self.config.width = w;
        self.config.height = h;
        self.gtao.photo = None;
        self.rebuild_targets();
    }

    /// End of a frame that cannot be drawn (no swapchain image, its
    /// encoding failed, or the device is lost). Its writes were replayed and
    /// its copies are still submitted: the scene's mirrors count them as
    /// sent.
    fn skip(
        &mut self,
        index: u64,
        stats: RenderStats,
        upload_cmds: Option<wgpu::CommandBuffer>,
        uploads: FrameUploads,
        spent: Spent,
    ) -> FrameResult {
        if upload_cmds.is_some() {
            // (noted for the line of a device loss, device_lost.rs)
            crate::device_lost::submit_tracked(&self.lost, &self.queue, index, upload_cmds);
        }
        uploads.after_submit();
        // (nothing was drawn for the pixel this frame began to answer)
        self.drawn_pick.abandon();
        self.part_pick.abandon();
        self.result(index, stats, None, spent)
    }

    /// Render one frame from its packet.
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn render_xr(&mut self, mut packet: FramePacket) -> Result<FrameResult, Box<FramePacket>> {
        if self.xr_world.is_none() {
            if self.xr_retry.1.is_some_and(|at| std::time::Instant::now() < at) {
                return Err(Box::new(packet));
            }
            // (the mirror presents to the window: sl-ngx's presenter gives
            // it back before a session is made, or the start waits for a
            // frame that stops it)
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            if self.xr_seed.as_ref().is_some_and(|seed| seed.xr.is_some()) {
                self.stop_fg_presenter(None);
                if !self.fg_presenter_left_ended() {
                    return Err(Box::new(packet));
                }
            }
            let Some(seed) = self.xr_seed.as_ref() else {
                return Err(Box::new(packet));
            };
            let Some((runtime, system)) = seed.xr.as_ref() else {
                return Err(Box::new(packet));
            };
            let created = (|| -> Result<XrWorld, Box<dyn std::error::Error>> {
                let session = crate::xr_frame::Session::new(
                    runtime,
                    *system,
                    &self.device,
                    &self.queue,
                    self.config.format,
                    packet.settings.vr_resolution,
                )?;
                self.vr.set_default_resolution(Some(session.default_resolution));
                let mut init = (**seed).clone();
                init.surface = Some(Arc::clone(&self.surface));
                init.external = true;
                init.xr = None;
                init.width = session.width;
                init.height = session.height;
                init.output_format = Some(self.config.format);
                init.scene = packet.scene.clone();
                // Eye backends own independent depth, visibility, exposure and temporal history.
                // Scene geometry/textures and the frame's write/upload journal stay shared.
                let left = Backend::new(init.clone())?;
                let right = Backend::new(init)?;
                Ok(XrWorld {
                    backends: [left, right],
                    mirror: crate::vr_mirror::Mirror::new(&self.device, &self.config, &self.present_modes),
                    grading: ([packet.settings.vr_gamma, packet.settings.vr_vibrancy] != [1.0; 2] && !session.grades_on_submission())
                        .then(|| crate::vr_mirror::HeadsetGrade::new(&self.device, session.output_template())),
                    session,
                    runtime: runtime.clone(),
                })
            })();
            match created {
                Ok(world) => {
                    self.xr_world = Some(Box::new(world));
                    self.xr_retry = (0, None);
                    log::info!("XR world: independent eye renderers initialized");
                }
                // a runtime may refuse the first session while it wakes up
                // (Virtual Desktop's on Windows, 2026-11-01): try again a
                // little later before telling the user VR failed
                Err(e) if self.xr_retry.0 + 1 < XR_RETRIES => {
                    self.xr_retry = (self.xr_retry.0 + 1, Some(std::time::Instant::now() + XR_RETRY_DELAY));
                    log::warn!("XR world initialization failed, try {} of {XR_RETRIES}: {e}", self.xr_retry.0);
                    return Err(Box::new(packet));
                }
                Err(e) => {
                    log::error!("XR world initialization failed: {e}");
                    self.xr_retry = (0, None);
                    self.vr.finish(true);
                    return Err(Box::new(packet));
                }
            }
        }
        let Some(mut world) = self.xr_world.take() else {
            return Err(Box::new(packet));
        };
        // a border crossing moves each renderer's weather memory once: both
        // eyes' (each keeps its own) and the window's, idle while the
        // headset draws and drawing again after it or on a frame the
        // headset skips (the packet goes on without it, never applied twice)
        let shift = std::mem::take(&mut packet.world_shift);
        for eye in &mut world.backends {
            eye.shift_weather(shift);
        }
        self.shift_weather(shift);
        if !self.vr.wanted() {
            world.session.request_stop();
        }
        let frame = world.session.begin(
            &world.runtime,
            packet.params.view,
            packet.params.near,
            packet.params.vr_rig,
            packet.params.vr_revision,
        );
        let focused = world.session.focused
            && frame
                .as_ref()
                .is_ok_and(|eyes| eyes.as_ref().is_some_and(|e| e.head_rotation.is_some()));
        if !focused {
            self.vr.set_focused(false);
        }
        let eyes = match frame {
            Ok(Some(eyes)) => eyes,
            Ok(None) => {
                self.xr_world = Some(world);
                return Err(Box::new(packet));
            }
            Err(e) => {
                log::info!("XR world ended: {e}");
                self.adopt_eye_workers(&mut world);
                if world.session.runtime_lost {
                    log::warn!("XR runtime closing: VR ends, the viewer goes on without it");
                    self.vr.lose_runtime();
                } else {
                    self.vr.finish(false);
                }
                self.motion_cut = true;
                self.configure_window();
                return Err(Box::new(packet));
            }
        };
        if let Some(rotation) = eyes.head_rotation {
            self.vr.set_head_pose(crate::HeadPose {
                rotation,
                position: eyes.head_position,
                rig_position: packet.params.view.inverse().w_axis.truncate(),
                generation: self.vr.reference(eyes.reference_changed),
                origin: packet.params.vr_origin,
                revision: packet.params.vr_revision,
                mode: packet.params.vr_rig,
                sampled: std::time::Instant::now(),
            });
        }
        self.vr.set_focused(focused);
        self.vr.started();
        // Keep the desktop egui texture atlas current, even though the headset has no UI.
        let mirror_ui = packet.ui.take().map(|mut ui| {
            for (id, deltas) in &ui.textures_delta.set {
                for delta in deltas.iter() {
                    self.egui.update_texture(&self.device, &self.queue, *id, delta);
                }
            }
            for id in &ui.textures_delta.free {
                self.egui.free_texture(id);
            }
            ui.textures_delta.clear();
            ui.retain_vr_hint();
            ui.tessellate()
        });
        packet.lists.strip_viewer_overlays();
        let mut other_lists = DrawLists::default();
        other_lists.copy_from(&packet.lists);
        let mut other = FramePacket {
            output: None,
            index: packet.index,
            writes: Default::default(),
            uploads: packet.uploads.empty_sibling(),
            scene: packet.scene.clone(),
            params: packet.params.clone(),
            lists: other_lists,
            ui: None,
            outside: Default::default(),
            surface: packet.surface,
            settings: packet.settings,
            hover: None,
            picks: Vec::new(),
            drawn: Vec::new(),
            drawn_forgotten: Vec::new(),
            capture: None,
            equirect: None,
            histogram: None,
            thumbnail: None,
            second_view: None,
            motion_cut: packet.motion_cut,
            // (moved above, every renderer once)
            world_shift: [0.0; 2],
            input_at: None,
            rt: None,
        };
        let bounded = |value: f32, min: f32, max: f32| if value.is_finite() { value.clamp(min, max) } else { 1.0 };
        let grade = [
            bounded(packet.settings.vr_gamma, 0.5, 2.5),
            bounded(packet.settings.vr_vibrancy, 0.0, 2.0),
        ];
        if grade == [1.0; 2] || world.session.grades_on_submission() {
            world.grading = None;
        }
        let grading = (grade != [1.0; 2] && !world.session.grades_on_submission()).then(|| {
            world
                .grading
                .get_or_insert_with(|| crate::vr_mirror::HeadsetGrade::new(&self.device, &eyes.textures[0]))
        });
        let sources = grading.as_ref().map_or(&eyes.textures, |grading| &grading.sources);
        let apply = |p: &mut FramePacket, i: usize| {
            let eye = eyes.cameras[i];
            p.output = Some(sources[i].clone());
            p.params.view = eye.view;
            p.params.proj = eye.projection;
            p.params.camera_pos = eye.position;
            p.params.fov_y = 2.0 * (1.0 / eye.projection.y_axis.y).atan();
            p.params.photo_tile = Mat4::IDENTITY;
            p.params.photo_scale = 1.0;
            p.params.photo_context = crate::types::PhotoContext::None;
            p.params.photo_job = false;
            p.surface.width = world.session.width;
            p.surface.height = world.session.height;
            if let Some(gpu) = &mut p.lists.gpu {
                gpu.planes = crate::gpu_cull::view_planes(eye.projection * eye.view);
                gpu.eye = eye.position;
                gpu.pixel_scale = world.session.height as f32 * eye.projection.y_axis.y;
            }
        };
        let desktop_size = (packet.surface.width, packet.surface.height);
        apply(&mut packet, 0);
        apply(&mut other, 1);
        packet.hover = None;
        packet.picks.clear();
        packet.drawn.clear();
        let mirror_size = desktop_size;
        let mut first = world.backends[0].render_view(packet);
        let _second = world.backends[1].render_view(other);
        if let Some(grading) = grading.as_ref() {
            grading.encode(&self.device, &self.queue, &eyes.textures, grade);
        }
        first.stats.presented = world.mirror.present(
            &self.device,
            &self.queue,
            &self.surface,
            &sources[0],
            (mirror_size.0, mirror_size.1),
            &mut self.egui,
            // (no interface on a device lost during the eyes' frames; the
            // mirror checks again at its upload, #3844)
            mirror_ui.as_ref().filter(|_| !self.lost.get()),
            &self.lost,
        );
        if let Err(e) = world.session.end(grade) {
            log::error!("XR world submission failed: {e}");
            self.adopt_eye_workers(&mut world);
            self.vr.finish(true);
            self.motion_cut = true;
            self.configure_window();
        } else {
            self.xr_world = Some(world);
        }
        Ok(first)
    }

    pub fn render(&mut self, mut packet: FramePacket) -> FrameResult {
        // the 360° snapshot's panorama, before the frame: projected from the
        // cube the faces filled, its readback begun and answered by a later
        // frame (equirect.rs). The cube is let go once the GPU has the job.
        if let Some(job) = packet.equirect.take() {
            let pass = self.equirect.get_or_insert_with(|| crate::equirect::Equirect::new(&self.device));
            pass.start(
                &self.device,
                &self.queue,
                &self.lost,
                packet.index,
                self.cube.as_ref(),
                *job,
                &mut self.equirect_reads,
            );
            self.cube = None;
        }
        let outside = std::mem::take(&mut packet.outside);
        let index = packet.index;
        let mut result = self.render_frame(packet);
        result.equirect = self.equirect_reads.poll();
        self.draw_outside(outside, index, &mut result);
        result
    }

    /// The interface's windows outside the viewer's (outside.rs), once the
    /// viewer's own frame is submitted and presented: the texture changes
    /// of the interface are applied, and egui's buffers are free.
    fn draw_outside(&mut self, packet: crate::outside::Packet, index: u64, result: &mut FrameResult) {
        if self.lost.get() {
            return;
        }
        self.outside
            .take(&self.device, &self.st_init.adapter, self.config.format, &self.lost, packet);
        let second_view = self.second_view_texture();
        let drawn = self.outside.draw(
            &self.device,
            &self.queue,
            &self.lost,
            &mut self.egui,
            &mut self.previews,
            second_view,
            self.look_thumbs.as_ref(),
            index,
        );
        result.stats.outside_windows = drawn.windows;
        result.stats.outside_ms = drawn.ms;
        result.outside = self.outside.take_events();
    }

    fn render_frame(&mut self, packet: FramePacket) -> FrameResult {
        self.poll_shader_reload();
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if self.xr_world.is_none() && !self.vr.wanted() && self.vr.state() == crate::VrState::Stopping {
            self.vr.finish(false);
            self.motion_cut = true;
        }

        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if !self.xr_finished && self.xr_seed.is_some() && packet.index >= 600 && std::env::var_os("AURORA_DEMO_XR_WORLD").is_some() {
            self.xr_finished = true;
            self.vr.request(true);
        }
        // AURORA_DEMO_VR_CLOSED=<frame>: as if the VR runtime announced its
        // closing at that frame (the viewer's renderer only, not an eye's)
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if !self.external && demo_vr_closed() == Some(packet.index) {
            log::warn!("AURORA_DEMO_VR_CLOSED: the VR runtime is taken as closing");
            self.vr.lose_runtime();
        }
        // between sessions, the runtime may announce it is closing
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if self.xr_world.is_none()
            && !self.vr.wanted()
            && !self.vr.runtime_lost()
            && self.xr_polled.elapsed() >= XR_IDLE_POLL
            && let Some((runtime, _)) = self.xr_seed.as_ref().and_then(|seed| seed.xr.as_ref())
        {
            self.xr_polled = std::time::Instant::now();
            if crate::xr_frame::runtime_leaving(runtime) {
                log::warn!("XR runtime closing: the viewer goes on without it");
                self.vr.lose_runtime();
            }
        }
        // a new VR request starts its tries afresh
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if !self.vr.wanted() && self.xr_world.is_none() {
            self.xr_retry = (0, None);
        }
        // a lost device draws nothing until the app replaces the renderer
        // (app/gpu_recovery.rs): the frame goes to `render_view`, which
        // retires it as a skipped one, not to the headset's eyes and mirror
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        let packet = if !self.lost.get() && self.xr_seed.is_some() && (self.vr.wanted() || self.xr_world.is_some()) {
            match self.render_xr(packet) {
                Ok(result) => return result,
                Err(packet) => *packet,
            }
        } else {
            packet
        };
        let mut packet = packet;
        let second = self.second_view_packet(&mut packet);
        let result = self.render_view(packet);
        self.render_second_view(second);
        result
    }

    /// The egui texture of the second camera's last picture.
    fn second_view_texture(&self) -> Option<egui::TextureId> {
        self.second.as_ref().and_then(|s| s.target.as_ref()).map(|t| t.id)
    }

    /// The second camera's copy of this frame (second_view.rs), when the
    /// viewer asks for it. A photo, a film or a 360° face drawn offscreen,
    /// and a frame drawn into a caller's texture, draw none.
    fn second_view_packet(&mut self, packet: &mut FramePacket) -> Option<FramePacket> {
        let job = packet.second_view.take()?;
        let offscreen = packet.output.is_some() || matches!(packet.capture, Some(Capture::Snapshot(_) | Capture::Film(..)));
        // (nor while the window's own targets are refused or its renderer
        // waits to be made again: the second view's memory is theirs; it is
        // let go once it has idled, `IDLE_FRAMES`)
        let short = self.remake || self.oom.targets;
        if offscreen || short || self.external || self.lost.get() || self.second_seed.is_none() || job.size.contains(&0) {
            return None;
        }
        // (within what the video memory let the second view have)
        let job = crate::second_view::SecondViewJob {
            size: self.second_budget.within(job.size),
            ..job
        };
        Some(crate::second_view::packet(packet, &job))
    }

    /// The video memory refused the second view (`what`) at `size`: its
    /// picture is drawn smaller from the next frame.
    fn second_view_refused(&mut self, what: &str, size: [u32; 2]) {
        if self.second_budget.refused(size) {
            log::warn!(
                "second camera: {what} refused by the video memory at {}x{}, the picture drawn with at most {:.0} pixels",
                size[0],
                size[1],
                self.second_budget.max_pixels
            );
        }
    }

    /// Draw the second camera's view after the window's frame, into its
    /// texture: the renderer is made the first time (as VR's eyes are, on
    /// this thread), and let go once the view is no longer asked for.
    fn render_second_view(&mut self, packet: Option<FramePacket>) {
        let Some(mut packet) = packet else {
            if let Some(second) = &mut self.second {
                second.idle += 1;
                if second.idle >= crate::second_view::IDLE_FRAMES {
                    self.drop_second_view();
                    // (closed or paused: the next picture tries the whole
                    // budget again, the memory may have been given back
                    // since; not when it idled because the window's own
                    // targets were refused, `second_view_packet`)
                    if !(self.remake || self.oom.targets) {
                        self.second_budget = Default::default();
                    }
                }
            }
            return;
        };
        if self.second.is_none() {
            let Some(seed) = self.second_seed.as_ref() else {
                return;
            };
            let mut init = (**seed).clone();
            init.surface = Some(Arc::clone(&self.surface));
            init.external = true;
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            {
                init.xr = None;
            }
            init.width = packet.surface.width;
            init.height = packet.surface.height;
            init.output_format = Some(self.config.format);
            init.scene = packet.scene.clone();
            let started = Instant::now();
            match Backend::new(init) {
                Ok(backend) => {
                    log::info!("second camera: renderer made ({} ms)", started.elapsed().as_millis());
                    let refused = backend.oom.targets || backend.remake;
                    self.second = Some(Box::new(SecondView {
                        backend,
                        target: None,
                        target_backoff: Default::default(),
                        idle: 0,
                    }));
                    if refused {
                        let size = [packet.surface.width, packet.surface.height];
                        self.second_view_refused("the renderer's targets", size);
                    }
                }
                Err(e) => {
                    // (not tried again every frame: the window stays empty)
                    log::warn!("second camera: renderer could not be made: {e}");
                    self.second_seed = None;
                    return;
                }
            }
        }
        let Some(second) = self.second.as_mut() else {
            return;
        };
        second.idle = 0;
        let size = [packet.surface.width, packet.surface.height];
        let now = Instant::now();
        if second.target.as_ref().is_none_or(|t| t.size != size) {
            // (the interface drawn with the old picture is already submitted)
            if let Some(old) = second.target.take() {
                self.egui.free_texture(&old.id);
            }
            if !self.second_budget.refused_size(size) || second.target_backoff.ready(now) {
                match crate::second_view::Target::new(&self.device, &mut self.egui, self.config.format, size) {
                    Ok(target) => {
                        second.target = Some(target);
                        second.target_backoff.succeeded();
                    }
                    Err(e) => {
                        log::warn!("second camera: picture {}x{} refused: {e}", size[0], size[1]);
                        second.target_backoff.failed_try(now);
                        self.second_view_refused("its picture", size);
                        return;
                    }
                }
            }
        }
        let Some(second) = self.second.as_mut() else {
            return;
        };
        // (no picture to draw into: nothing drawn, nothing shown)
        let Some(output) = second.target.as_ref().map(|t| t.texture.clone()) else {
            return;
        };
        packet.output = Some(output);
        // the window's reflection probes, captured by this renderer: the
        // second one's own stay empty, and without them the ambient light
        // of everything in shade is black
        if second.backend.probes.share_cubes(&self.probes) {
            second.backend.remake_frame_groups();
        }
        let _ = second.backend.render_view(packet);
        // (a renderer waiting to be made again has tried nothing: its
        // refusal is not one more of this size)
        if second.backend.oom.targets && !second.backend.remake {
            self.second_view_refused("the renderer's targets", size);
        } else {
            self.second_budget.accepted();
        }
    }

    /// The second camera's renderer let go, with its picture.
    fn drop_second_view(&mut self) {
        if let Some(mut second) = self.second.take() {
            if let Some(target) = second.target.take() {
                self.egui.free_texture(&target.id);
            }
            // (a pipeline set still compiling is this one's to wait for)
            self.adopt_pipeline_workers(&mut second.backend);
            log::info!("second camera: renderer let go");
        }
    }

    /// The renderer made again, whole, from what it was first made from:
    /// once video memory lets all of it through, it takes this one's place
    /// (egui's renderer moved over), the world comes back with no relog,
    /// and the old one's memory is freed. Not a GPU loss: same device, same
    /// window, nothing counted for the crash report, and it works with GPU
    /// recovery turned off. Refused again, it is dropped and tried later on
    /// the targets' backoff.
    fn remake_refused(&mut self, scene: &SceneGpu, settings: RenderSettings) {
        let Some(seed) = self.seed.as_ref() else {
            return;
        };
        let mut init = (**seed).clone();
        init.surface = Some(Arc::clone(&self.surface));
        init.width = self.config.width;
        init.height = self.config.height;
        init.output_format = Some(self.config.format);
        init.vsync = self.vsync;
        init.scene = scene.clone();
        // (the new one configures the window: sl-ngx's presenter, which
        // owns it, stopped first; the new one starts its own. One that
        // cannot be stopped yet holds the remake to a later frame, before
        // anything is let go for it)
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        {
            self.stop_fg_presenter(None);
            if !self.fg_presenter_left_ended() {
                log::info!("renderer: not made again while sl-ngx's presenter still holds the window");
                return;
            }
        }
        // what this one holds for a world it no longer draws is let go
        // first: a card with room for one renderer but not two would
        // otherwise refuse every try (the second camera's renderer too: it
        // is made again for the new one)
        self.drop_second_view();
        self.shed_world();
        // (how long a try holds the frame: the render thread makes the
        // whole renderer, its pipelines included)
        let started = Instant::now();
        let made = Backend::new_with(init, true).map(|mut fresh| {
            // the settings the frame asks for, as part of the remake: the
            // atlases they make again could still be refused
            if !fresh.remake {
                fresh.apply_frame_settings(settings);
            }
            fresh
        });
        let took = started.elapsed().as_millis();
        match made {
            Ok(mut fresh) if !fresh.remake => {
                log::info!("renderer: made again, whole ({took} ms)");
                fresh.egui.0 = self.egui.0.take();
                fresh.outside = std::mem::take(&mut self.outside);
                // (a set still compiling is the new one's to wait for: the
                // old one's drop would hold this frame for it)
                fresh.adopt_pipeline_workers(self);
                // (the device stays: its Streamline is the new one's)
                self.closes_ngx = false;
                // (the memory was full: the second camera's picture stays
                // within what it was let have)
                fresh.second_budget = self.second_budget.clone();
                *self = fresh;
            }
            Ok(mut refused) => {
                log::info!("renderer: try refused ({took} ms)");
                self.adopt_pipeline_workers(&mut refused);
                refused.closes_ngx = false;
                self.oom.targets_failed(Instant::now());
            }
            // (a lost device, which ends the viewer: egui's renderer stays
            // here, nothing is made on the lost device)
            Err(e) => {
                log::warn!("renderer: could not be made again: {e}");
                self.oom.targets_failed(Instant::now());
            }
        }
    }

    /// Lets go of the largest of what a renderer waiting for its remake
    /// holds for the world it no longer draws: the render targets, down to
    /// 1x1, and the shadow atlas, down to its smallest. In a scope: what
    /// binds the start's refused resources fails again, and is dropped with
    /// this renderer.
    fn shed_world(&mut self) {
        let device = self.device.clone();
        let _ = crate::gpu_alloc::scoped(&device, || {
            // (the size the settings ask for stays recorded: no frame's
            // settings make the full atlas again before the remake)
            self.shadow_view = Self::make_shadow_atlas(&device, 512, 0);
            self.shadow_dims = crate::projector_shadows::atlas_size(512, 0);
            self.shadow_merge.atlas_changed(&device, &self.shadow_view, 512, SHADOW_FORMAT);
            let _ = self.make_targets_now(false, Some((1, 1)));
        });
    }

    fn render_view(&mut self, packet: FramePacket) -> FrameResult {
        // (here, not in `render`: the eyes' backends of VR are made, and
        // can be refused, like the window's)
        if self.remake && self.oom.targets_due(Instant::now()) {
            self.remake_refused(&packet.scene, packet.settings);
        }
        self.prepare_aurora(&packet.params);
        let FramePacket {
            output,
            index,
            mut writes,
            uploads: mut frame_uploads,
            scene,
            mut params,
            lists: mut draw_lists,
            ui: mut egui_frame,
            // (taken by `render` before the frame)
            outside: _,
            surface,
            settings,
            hover,
            picks,
            drawn,
            drawn_forgotten,
            capture: wanted,
            // (taken by `render` before the frame)
            equirect: _,
            histogram,
            thumbnail,
            // (taken by `render_frame` before the frame)
            second_view: _,
            motion_cut,
            world_shift,
            input_at,
            rt: rt_faces,
        } = packet;
        let external_output = output.is_some();
        // (a sub-frame before its shutter's last carries no film frame:
        // only the last is read back, shutter.rs)
        self.film_reads.begin(match wanted {
            Some(Capture::Film(tag, _, shutter)) if shutter.is_none_or(|s| s.last()) => Some(tag),
            _ => None,
        });
        self.shutter_now = match wanted {
            Some(Capture::Film(_, Some(_), Some(shutter))) => Some(shutter),
            _ => None,
        };
        self.motion_cut |= motion_cut;
        self.shift_weather(world_shift);
        let mut stats = RenderStats::default();
        if let Some(t) = &mut self.timer {
            t.harvest();
        }
        self.occlusion.harvest();
        self.cull.harvest();
        self.depth_pick.harvest();
        self.depth_pick.harvest_clicks();
        self.drawn_pick.harvest();
        self.part_pick.harvest();
        self.drawn_pick.ask(drawn, &drawn_forgotten);
        let previous_scene = self.scene_size();
        let picks = picks
            .into_iter()
            .map(|(ticket, x, y)| {
                let (x, y) = crate::rlva::resolution::pixel((x, y), (self.config.width, self.config.height), previous_scene);
                (ticket, x, y)
            })
            .collect();
        // the depth under the clicks made on the last frame drawn, before
        // anything of this frame replaces it (targets, depth, camera)
        self.depth_pick.submit_clicks(
            &self.device,
            &self.queue,
            &self.targets.depth_ss,
            previous_scene,
            self.last_inv_vp,
            self.last_curvature,
            picks,
        );
        // a 360° capture's faces share the snapshot targets; any other frame
        // ends the hold (the capture was given up, or it is over)
        let cube_face = matches!(&wanted, Some(Capture::Snapshot(s)) if s.width > 0 && s.height > 0 && s.cube.is_some());
        if self.cube_hold && !cube_face {
            // the capture was given up between its faces: no projection will
            // come for these
            self.release_snapshot();
            self.cube = None;
        }
        // the window and the settings as the main thread had them for this frame
        // (the window's size and the swapchain are as they were: the faces
        // draw at their own size until the hold ends)
        if !self.cube_hold {
            self.apply_surface(surface);
        }
        if self.rlva_resolution_divisor != params.rlva_resolution_divisor {
            self.rlva_resolution_divisor = params.rlva_resolution_divisor;
            self.rebuild_targets();
        }
        stats.present_mode = Some(self.config.present_mode);
        // (and at each frame while their pipelines compile: a set for another
        // G-buffer format leaves the settings as asked, with nothing held
        // back to tell the frames apart, `apply_settings`. Streamline refusing
        // Ray Reconstruction, or a retry forgetting that, changes what the
        // settings ask for without changing them: the pipelines follow
        // `rr_wanted` either way)
        self.end_snapshot_rr_off();
        self.capturing = cube_face
            || params.photo_job
            || params.photo_context != crate::types::PhotoContext::None
            || matches!(&wanted, Some(Capture::Snapshot(s) | Capture::Film(_, Some(s), _)) if s.width > 0 && s.height > 0);
        let held = self.capturing || self.snapshot_window.is_some();
        self.rr_latched = (held && self.rr_latched) || crate::dlss::snapshot_rr_refused();
        if settings != self.settings || self.pipeline_build.is_some() || self.rr_compiled != self.rr_here(&settings) {
            self.apply_frame_settings(settings);
        }
        // (at each frame until its worker is done, whatever else the
        // settings wait for)
        if self.rt_build.is_some() {
            self.follow_ray_tracing();
        }
        self.retry_dlss_if_asked();
        self.dlss_after_resize();
        self.follow_metalfx();
        // the start is over: made, and its settings applied, with nothing
        // refused
        if !self.remake {
            self.seed = None;
        }
        // (none while their pipelines compile: `Renderer::settings_applied`)
        stats.settings = self.pipeline_build.is_none().then_some(self.settings);
        // (a development build's shader reload compiles what was just edited)
        stats.shader_work = ShaderWork::of(
            (self.pipeline_build.as_ref().filter(|b| b.noticed).map(|b| b.cached).into_iter())
                .chain(self.rt_build.as_ref().filter(|b| b.noticed).map(|b| b.cached))
                .chain(self.reload_build.as_ref().map(|_| false)),
        );
        stats.snow_lying = self.rain_wet.snow > RAIN_WET_DRY;
        // (the last upscale's: set here, so that a skipped frame says it too)
        stats.dlss_drawing = self.dlss_drew;
        // the tiled photo is done: its context goes with the targets that
        // bind it
        if params.photo_context == crate::types::PhotoContext::None && self.gtao.drop_context() {
            self.rebuild_targets();
        }
        if self.oom.targets_due(Instant::now()) {
            self.rebuild_targets();
        }
        let snapshot = match wanted {
            Some(Capture::Snapshot(s) | Capture::Film(_, Some(s), _)) if s.width > 0 && s.height > 0 => Some(s),
            _ => None,
        };
        if let Some(s) = snapshot {
            if !s.interface {
                draw_lists.clear_object_highlights();
            }
            self.begin_snapshot(s);
        } else if let Some((x, y)) = hover {
            // (window pixels: a photo frame has none of them)
            let (x, y) = crate::rlva::resolution::pixel((x, y), (self.config.width, self.config.height), self.scene_size());
            self.depth_pick.hover(x, y);
        }
        let world_size = self.scene_size();
        // the image after the anti-aliasing: FSR's output size, larger than
        // the world's when it upscales
        let post_size = self
            .taa
            .as_ref()
            .and_then(|t| t.fsr.as_ref())
            .map_or(world_size, |(fsr, _)| fsr.display_size());
        // the user's render scale, upscaled smoothly to the window (RLVa's
        // divisor keeps nearest pixels, a photo renders at full size)
        let spatial_upscale = post_size != (self.config.width, self.config.height)
            && self.settings.render_scale_percent < 100
            && self.rlva_resolution_divisor <= 1
            && snapshot.is_none();

        // egui textures first, so they are never lost on a skipped frame
        if let Some(ui) = &mut egui_frame {
            for (id, deltas) in &ui.textures_delta.set {
                for delta in deltas.iter() {
                    self.egui.update_texture(&self.device, &self.queue, *id, delta);
                }
            }
            for id in &ui.textures_delta.free {
                self.egui.free_texture(id);
            }
            // applied: egui's debug builds refuse to drop a delta that is not
            ui.textures_delta.clear();
        }
        // a photo has the interface or not; with it, the window's interface
        // scaled to the photo's height (laid out in points, it keeps its
        // place when the photo has the window's proportions)
        if let Some(s) = snapshot {
            if !s.interface {
                egui_frame = None;
            } else if let (Some(ui), Some((_, window_h))) = (&mut egui_frame, self.snapshot_window) {
                ui.pixels_per_point *= s.height as f32 / window_h.max(1) as f32;
            }
        }
        // what the scene wrote for this frame, in the order it was recorded,
        // before the frame's own uniforms; then its streamed copies, first
        // command buffer of the frame's submit. Done even when the frame
        // cannot be drawn.
        let t_writes = Instant::now();
        let (recorded, counts) = (writes.bytes(), writes.counts());
        // its writes copied from staging buffers of its own (write_staging.rs)
        let mut queue_sink = TrackedSink {
            queue: &self.queue,
            lost: &self.lost,
            frame: index,
        };
        let mut sink = self.write_staging.sink_with_textures(
            &self.device,
            &mut queue_sink,
            writes.buffer_bytes() as u64,
            writes.texture_staged_bytes(),
        );
        writes.replay(&mut sink);
        let mut staged = sink.finish_staged();
        crate::write_staging::merge_slots(&mut self.lost_textures, std::mem::take(&mut staged.lost));
        let replay_ms = t_writes.elapsed().as_secs_f32() * 1000.0;
        let upload_cmds = frame_uploads.take_commands();
        let writes_ms = t_writes.elapsed().as_secs_f32() * 1000.0;
        if writes_ms > SLOW_WRITES_MS {
            // a hitch worth explaining (an arrival: thousands of placeholder
            // textures, megabytes of records, an arena that grows)
            let [buffers, textures, submits] = counts;
            log::info!(
                "frame writes took {writes_ms:.1} ms: {} KB in {buffers} buffer ({} through the journal staging) and \
                 {textures} texture writes ({} through the journal staging, {} through staging buffers of their own, \
                 {} of them cut in pieces, {} not made and sent again), {submits} submits ({replay_ms:.1} ms), staged copies finished in {:.1} ms",
                recorded >> 10,
                staged.buffers,
                staged.textures,
                staged.own,
                staged.split,
                staged.refused,
                writes_ms - replay_ms
            );
        }
        // DLSS frame generation paces the window under Fifo: set before the
        // window image is acquired (Linux's; Windows' Streamline paces its
        // own presents). Not on a lost device: the frame is retired below,
        // and neither the surface, the presenter nor Streamline is touched
        if !self.lost.get() && output.is_none() && snapshot.is_none() {
            // the Reflex mode the frame start gives Streamline when it
            // changed: the setting's, at least On while frame generation runs
            // (frame generation wanted, not only running this frame: it
            // pauses with the window behind, and Windows' may still be on
            // from the last present; the window's alone, not a second
            // camera's or an outside frame's renderer)
            if !self.external {
                crate::dlss::set_reflex(crate::dlss::reflex_wanted(self.settings.dlss_reflex).with_fg(self.settings.frame_generation()));
            }
            // Linux: sl-ngx's presenter takes the window, or gives it back;
            // its frame's token and first markers (Reflex's sleep is the
            // main thread's, before it reads the next frame's input:
            // `MainThread::reflex_sleep`)
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            {
                // (FSR frame generation's pacing thread first, which holds
                // the window's surface: DLSS's presenter takes it alone)
                if self.fg_on() {
                    self.quiet_fsr_fg();
                }
                self.sync_fg_presenter();
                let token = self.fg_presenter.as_mut().and_then(|p| {
                    p.begin(index);
                    p.token()
                });
                if let Some((dlss, _)) = self.taa.as_mut().and_then(|t| t.dlss.as_mut()) {
                    dlss.set_frame_token(token);
                }
            }
            self.set_presentation(self.vsync, cfg!(target_os = "linux") && self.fg_on());
            // Windows' frame generation, or Reflex alone: the frame's token
            // and its first markers, before the acquire (Reflex's sleep is
            // the main thread's, before it reads the next frame's input:
            // `MainThread::reflex_sleep`)
            // (no DLSS drawing, nor frame generation wanted: Reflex asked
            // off, dlss.rs `reflex_rest`; frame generation keeps it through
            // a resize's frames without DLSS, or a DLSS set aside, as it
            // needs it whenever it runs)
            #[cfg(windows)]
            if !self.external {
                match self.taa.as_mut().and_then(|t| t.dlss.as_mut()) {
                    Some((dlss, _)) => dlss.fg_begin(index),
                    None if !self.settings.frame_generation() => crate::dlss::reflex_rest(&self.device, &self.lost),
                    None => {}
                }
            }
        }
        // (frame generation's state is the window's own frames' alone)
        let window_frame = output.is_none() && snapshot.is_none() && !self.external;
        let t_acquire = Instant::now();
        // Linux: with sl-ngx's presenter, the frame is drawn into its ring
        // and handed over at its end, no window image acquired (never on a
        // lost device: the ring is not made or waited on)
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        let fg_presented = !self.lost.get() && output.is_none() && snapshot.is_none() && self.fg_slot();
        #[cfg(not(all(feature = "dlss", target_os = "linux")))]
        let fg_presented = false;
        #[cfg(all(feature = "dlss", target_os = "linux"))]
        let fg_window_held = self.fg_presenter_left.is_some();
        #[cfg(not(all(feature = "dlss", target_os = "linux")))]
        let fg_window_held = false;
        let surface_tex = if self.lost.get() {
            // a lost device: nothing is drawn or presented until the app
            // replaces the renderer, and the frame is retired as a skipped
            // one: its interface texture changes are applied above (harmless:
            // the recovery's replay comes from the main thread's EguiShadow,
            // app.rs), its upload commands still submitted, which wgpu drops
            // with an error on the lost device, its picks abandoned. Its
            // frames still queued after the loss reached
            // egui-wgpu's buffer upload, which panics when the lost queue
            // refuses its staging write (#3844). (A frame or two: the main
            // thread builds none once it sees the loss.)
            log::info!("render: frame {index} on a lost device, retired without drawing");
            None
        } else if let Some(texture) = output {
            // The render pipelines and persistent targets belong to this view's
            // output configuration. Reject mismatches before recording GPU work.
            if snapshot.is_some()
                || texture.width() != self.config.width
                || texture.height() != self.config.height
                || texture.depth_or_array_layers() != 1
                || texture.dimension() != wgpu::TextureDimension::D2
                || texture.sample_count() != 1
                || texture.format() != self.config.format
                || !texture.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
                || (wanted.is_some() && !texture.usage().contains(wgpu::TextureUsages::COPY_SRC))
            {
                log::error!("render: caller-owned output does not match the view configuration");
                None
            } else {
                Some(FrameTarget::Offscreen(texture))
            }
        } else if snapshot.is_some() {
            // a photo is drawn offscreen at its size, never presented
            Some(FrameTarget::Offscreen(self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("snapshot"),
                size: wgpu::Extent3d {
                    width: self.config.width,
                    height: self.config.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })))
        } else if fg_presented {
            self.fg.as_ref().map(|fg| FrameTarget::Offscreen(fg.real().clone()))
        } else if fg_window_held {
            // (sl-ngx's presenter could not be stopped: its swapchain may
            // still hold the window, which is not the viewer's to draw to)
            None
        } else if let Some(target) = {
            // FSR frame generation with the setting: while TAA or FSR writes
            // the motion vectors, in the window's own frames (not a photo,
            // another output or VR), with the window in front (`fg_allowed`,
            // as DLSS frame generation), and not while the window is being
            // resized: each new size rebuilds its images and its pacing
            // thread (about 11 ms on top of the swapchain's own rebuild), on
            // every frame of a drag. It starts again once the size holds.
            // The test modes always run.
            // (a swapchain the pacing thread found out of date: configured
            // again here, the thread that owns the surface)
            if crate::present::take_main_outdated() && !self.external {
                self.quiet_fsr_fg();
                crate::present::configure_main(&self.surface, &self.device, &self.config);
            }
            if crate::frame_gen::mode().is_none() {
                #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
                let vr = self.vr.state().engaged();
                #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
                let vr = false;
                // (with TAA or FSR: DLSS has its own frame generation)
                let wanted = self.settings.fsr_fg
                    && self.fg_allowed
                    && self.taa.as_ref().is_some_and(|t| t.dlss.is_none())
                    && !external_output
                    && !self.external
                    && !vr
                    && crate::frame_gen::resize_settled(self.frame_gen_resized, std::time::Instant::now());
                // and not while video memory is full: it gives its own back
                let memory = crate::frame_gen::memory_settled(crate::gpu_alloc::full_since(), std::time::Instant::now());
                if self.settings.fsr_fg && memory == self.frame_gen_memory_full {
                    self.frame_gen_memory_full = !memory;
                    if memory {
                        log::info!("frame generation: video memory refused nothing for a while, on again");
                    } else {
                        log::warn!("frame generation: video memory is full, off for now (its images given back)");
                    }
                }
                let wanted = wanted && memory;
                if wanted && self.frame_gen.is_none() && !self.frame_gen_refused {
                    self.frame_gen = crate::frame_gen::FrameGen::for_setting(&self.device, &self.queue);
                    self.frame_gen_refused = self.frame_gen.is_none();
                }
                if let Some(fg) = &mut self.frame_gen {
                    fg.set_enabled(wanted);
                }
            }
            &mut self.frame_gen
        }
        .as_mut()
        .filter(|_| !self.external)
        .and_then(|fg| fg.present_target(&self.device, &self.queue, &self.surface, &self.config, index))
        {
            // frame generation presents it itself, after the
            // generated frame (frame_gen.rs `present`)
            Some(FrameTarget::Offscreen(target))
        } else {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(FrameTarget::Surface(t)),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    if !self.external {
                        // (Windows' frame generation off first: DLSS-G
                        // guide §17, not while the swapchain is made again)
                        #[cfg(windows)]
                        if let Some((dlss, _)) = self.taa.as_mut().and_then(|t| t.dlss.as_mut()) {
                            dlss.fg_off();
                        }
                        self.configure_window();
                    }
                    None
                }
                _ => None,
            }
        };
        // (before the skip: a frame without a surface image, as in a resize,
        // must not take the notice away)
        stats.video_memory_full = self.oom.targets;
        let Some(surface_tex) = surface_tex else {
            if let Some(faces) = &rt_faces {
                faces.hand_back();
            }
            let spent = Spent { writes, lists: draw_lists };
            return self.skip(index, stats, upload_cmds, frame_uploads, spent);
        };
        if self.oom.targets {
            if let Some(faces) = &rt_faces {
                faces.hand_back();
            }
            let ui = egui_frame.map(EguiFrame::tessellate);
            let mut cmds = self.interface_alone(surface_tex.texture(), ui);
            // (a capture gets what the window shows)
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let capture = (wanted == Some(Capture::Full))
                .then(|| self.encode_capture(&mut encoder, surface_tex.texture(), false))
                .flatten();
            // (sl-ngx's presenter: the interface alone, as the real frame)
            if fg_presented && let Some(fg) = &self.fg {
                fg.for_presenter(&mut encoder, false);
            }
            cmds.push(encoder.finish());
            crate::device_lost::submit_tracked(&self.lost, &self.queue, index, upload_cmds.into_iter().chain(cmds));
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            if fg_presented {
                stats.presented = self.fg_hand_over(false);
            }
            if let FrameTarget::Surface(t) = surface_tex {
                // (Windows' frame generation: off for a present with no
                // scene, and the frame's markers to its end)
                #[cfg(windows)]
                let mut fg_dlss = if self.external {
                    None
                } else {
                    self.taa.as_mut().and_then(|t| t.dlss.as_mut()).map(|(d, _)| d)
                };
                #[cfg(windows)]
                let fg_setup = fg_dlss.as_mut().and_then(|dlss| {
                    dlss.fg_off();
                    dlss.fg_submitted();
                    // (none once off: a guard only if turning it off failed,
                    // once per feature; no scene here, so the first present
                    // stays to come)
                    dlss.fg_presenting(false)
                });
                self.queue.present(t);
                #[cfg(windows)]
                drop(fg_setup);
                #[cfg(windows)]
                if let Some(dlss) = fg_dlss {
                    dlss.fg_end();
                }
                stats.presented = true;
            } else if let Some(fg) = self
                .frame_gen
                .as_mut()
                .filter(|_| snapshot.is_none() && !external_output && !self.external)
            {
                fg.present(&self.device, &self.queue, index);
                stats.presented = true;
            }
            let captured = capture.and_then(|capture| self.read_capture(capture, false));
            let spent = Spent { writes, lists: draw_lists };
            let mut result = self.skip(index, stats, None, frame_uploads, spent);
            result.captured = captured;
            return result;
        }
        // ---- DLSS frame generation (`fg_on`, dlss_fg.rs): on Linux the
        // frame is drawn aside, and the window image waits for its end; its
        // images go when it stops. Windows' Streamline makes its frames at
        // the present, from the window's image
        let fg_on = self.fg_on();
        // (the window's own frames only: a photo's or a caller's frame,
        // drawn offscreen, leaves the window's frame generation as it is,
        // its ring maybe still read by the presenter; the second camera
        // never runs it, nor speaks for the window's frame cap)
        let fg_linux = cfg!(target_os = "linux") && fg_on && window_frame;
        // (sl-ngx's presenter for Reflex alone keeps its ring: `fg_presented`)
        if window_frame && !fg_linux && !fg_presented && self.fg.take().is_some() {
            log::info!("DLSS frame generation: stopped, images let go");
        }
        #[cfg(windows)]
        if window_frame && !fg_on {
            self.fg_hudless_drop();
        }
        let (surface_tex, fg_held) = match surface_tex {
            FrameTarget::Surface(t) if fg_linux => {
                let (size, format) = ((self.config.width, self.config.height), self.config.format);
                if self.fg.as_ref().is_none_or(|fg| !fg.fits(size, format, false)) {
                    self.make_fg(size, format, false);
                }
                match &self.fg {
                    Some(fg) => (FrameTarget::Offscreen(fg.real().clone()), Some(t)),
                    None => (FrameTarget::Surface(t), None),
                }
            }
            other => (other, None),
        };
        // (and runs on it: through the presenter, or the prototype's two
        // presents; not where the video memory refused its images)
        let fg_linux = fg_linux && (fg_presented || fg_held.is_some());
        if window_frame {
            crate::dlss_fg::set_running(fg_linux);
        }
        // CPU encode time excludes waiting for the swapchain (vsync).
        let t0 = Instant::now();
        let mut prof = Marks::start("acquire", t0);
        // ---- the interface's shapes to triangles, off the main thread
        let mut ui = egui_frame.map(EguiFrame::tessellate);
        if let Some(ui) = &ui {
            stats.ui_shapes = ui.shapes as u32;
            stats.ui_meshes = ui.primitives.len() as u32;
            stats.ui_vertices = ui.vertices as u32;
        }
        prof.mark("tessellate");
        // the sun shadows wait for the pipelines that read them: while the
        // set with `SHADOW_PATH` compiles, the frames stay as before (no
        // cascades, contact or projector maps drawn for shaders that ignore
        // them), `ShaderPaths`
        params.shadows &= self.shader_paths.shadows;
        let (f, lists) = (&params, &draw_lists);
        let present_view = surface_tex.texture().create_view(&wgpu::TextureViewDescriptor::default());
        // what the interface painted for the world comes first: it is drawn
        // before the HUD attachments, the rest after them
        let labels_end = ui.as_mut().map_or(0, |ui| crate::ui_world::take_end(&mut ui.primitives));
        let blur_boundary = ui.as_mut().and_then(|ui| crate::ui_blur::take_boundary(&mut ui.primitives));
        if let Some(ui) = ui.as_ref().filter(|_| blur_boundary.is_some()) {
            let size = [self.config.width, self.config.height];
            if !self.ui_blur.as_ref().is_some_and(|blur| blur.matches(size, ui.pixels_per_point)) {
                self.ui_blur = None;
                let now = Instant::now();
                if self.ui_targets_backoff.ready(now) {
                    let format = self.config.format;
                    let (blur, refused) = crate::gpu_alloc::scoped(&self.device, || {
                        crate::ui_blur::Blur::new(&self.device, format, size, ui.pixels_per_point)
                    });
                    if self.memory_refused(refused) || crate::gpu_alloc::ui_targets_refused(size) {
                        log::warn!("interface blur: out of video memory, the windows go without it for now");
                        self.ui_targets_backoff.failed(now);
                    } else {
                        // (the glass made later in the frame may still be refused)
                        self.ui_targets_backoff.made();
                        self.ui_blur = Some(blur);
                    }
                }
            }
        } else {
            self.ui_blur = None;
        }
        // Offscreen only while a modal is visible. This works even when the
        // swapchain cannot be sampled or copied, and preserves scene captures.
        let surface_view = self.ui_blur.as_ref().map_or_else(|| present_view.clone(), |blur| blur.view.clone());

        // Test coverage at the same sample positions as the scene prepass.
        // FSR's display-depth texels repeat one render pixel's depth; testing
        // a slanted surface at display resolution would cut holes in its mask.
        let world_outline_size = if lists.selection_occlusion {
            [world_size.0, world_size.1]
        } else {
            [post_size.0, post_size.1]
        };
        for (outlines, idle, needed, size, transparent) in [
            (
                &mut self.prim_outlines,
                &mut self.prim_outlines_idle,
                !lists.select_outline_root.is_empty() || !lists.select_outline_child.is_empty(),
                world_outline_size,
                false,
            ),
            (
                &mut self.hud_prim_outlines,
                &mut self.hud_prim_outlines_idle,
                !lists.hud_select_outline_root.is_empty() || !lists.hud_select_outline_child.is_empty(),
                [self.config.width, self.config.height],
                false,
            ),
            (
                &mut self.transparent_prim_outlines,
                &mut self.transparent_prim_outlines_idle,
                !lists.select_outline_prims.prims.is_empty(),
                world_outline_size,
                true,
            ),
            (
                &mut self.hud_transparent_prim_outlines,
                &mut self.hud_transparent_prim_outlines_idle,
                !lists.hud_select_outline_prims.prims.is_empty(),
                [self.config.width, self.config.height],
                true,
            ),
        ] {
            if !needed {
                *idle = idle.saturating_add(1);
                if *idle > OVERLAY_IDLE_FRAMES {
                    *outlines = None;
                }
                continue;
            }
            *idle = 0;
            if outlines.as_ref().is_none_or(|o| o.size != size) {
                let format = self.config.format;
                *outlines = extra(&mut self.oom, &self.device, self.lost.get(), "selected prim outlines", |device| {
                    if transparent {
                        crate::selection::PrimOutlines::new_transparent(device, format, size)
                    } else {
                        crate::selection::PrimOutlines::new(device, format, size)
                    }
                });
            }
        }
        if !lists.select_faces.is_empty() {
            let size = [post_size.0, post_size.1];
            if self.selection.as_ref().is_none_or(|selection| selection.size != size) {
                let format = self.config.format;
                self.selection = extra(&mut self.oom, &self.device, self.lost.get(), "selection outline", |device| {
                    crate::selection::Overlay::new(device, format, size)
                });
            }
            if let Some(selection) = &self.selection {
                selection.update(&self.queue, f.selection_color, f.selection_pulse, f.selection_scale);
            }
        }
        // the subject's faces serve the pick (Ctrl over it) and the overlay
        // (a part lit): the overlay only when a joint is set
        self.part_lit = !lists.part_faces.is_empty() && f.part_joints != [0; 8];
        // the cursor, in window pixels, on the target drawn at `post_size`
        // (a lower render scale, RLVa's divisor); none on a photo frame,
        // whose `config` is the photo's (the hover is skipped there too)
        let (window_w, window_h) = (self.config.width.max(1), self.config.height.max(1));
        self.part_pick_px = f
            .part_pick
            .filter(|_| !lists.part_faces.is_empty() && snapshot.is_none())
            .map(|px| {
                let at = crate::part_pick::target_pixel(px, [window_w, window_h], [post_size.0, post_size.1]);
                (at, px)
            });
        // its target under the video memory guard, freed once idle
        let pick_size = [post_size.0, post_size.1];
        if self.part_pick_px.is_some() {
            if self.part_pick.needs_target(pick_size) {
                let texture = extra(&mut self.oom, &self.device, self.lost.get(), "poser part pick", |device| {
                    crate::part_pick::PartPick::make_target(device, pick_size)
                });
                self.part_pick.set_target(texture, pick_size);
            }
        } else {
            self.part_pick.idle();
        }
        // the part's overlay images go the same way once no part is lit
        self.part_idle = if self.part_lit { 0 } else { self.part_idle.saturating_add(1) };
        if self.part_idle > OVERLAY_IDLE_FRAMES {
            self.part = None;
            if self.part_pick_px.is_none() {
                self.part_depth = None;
            }
        }
        if self.part_lit || self.part_pick_px.is_some() {
            let size = [post_size.0, post_size.1];
            if self
                .part_depth
                .as_ref()
                .is_none_or(|depth| depth.texture().width() != size[0] || depth.texture().height() != size[1])
            {
                self.part_depth = extra(&mut self.oom, &self.device, self.lost.get(), "poser part depth", |device| {
                    make_view(
                        device,
                        "poser part depth",
                        size[0],
                        size[1],
                        DEPTH_FORMAT,
                        1,
                        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
                    )
                    .1
                });
            }
        }
        if self.part_lit {
            let size = [post_size.0, post_size.1];
            if self.part.as_ref().is_none_or(|part| part.size != size) {
                let format = self.config.format;
                self.part = extra(&mut self.oom, &self.device, self.lost.get(), "poser part outline", |device| {
                    crate::selection::Overlay::new_part(device, format, size)
                });
            }
            if let Some(part) = &self.part {
                // a steady tint inside, a wide halo outside
                part.update(&self.queue, f.part_color, PART_TINT, f.selection_scale * PART_HALO);
            }
        }
        // the Fit lab's map: its images while it is on and has a garment
        // and a body in view
        // (kept images are not drawn without this frame's parameters: a
        // photo's frame has none, and another size)
        let fit_params = f.fit_clip.filter(|_| !lists.fit_garment.is_empty() && !lists.fit_body.is_empty());
        self.fit_lit = fit_params.is_some();
        match fit_params {
            Some(params) => {
                self.fit_idle = 0;
                let size = [post_size.0, post_size.1];
                if self.fit_clip.as_ref().is_none_or(|fit| fit.size != size) {
                    let format = self.config.format;
                    self.fit_clip = extra(&mut self.oom, &self.device, self.lost.get(), "fit lab clipping", |device| {
                        crate::fit_clip::FitClip::new(device, format, DEPTH_FORMAT, size)
                    });
                }
                // (refused by a full video memory: nothing of the old size is left)
                if let Some(fit) = &self.fit_clip {
                    fit.update(&self.queue, &params, f.proj);
                }
            }
            None => {
                self.fit_idle = self.fit_idle.saturating_add(1);
                if self.fit_idle > OVERLAY_IDLE_FRAMES {
                    self.fit_clip = None;
                }
            }
        }
        if !lists.hud_select_faces.is_empty() {
            let size = [self.config.width, self.config.height];
            if self.hud_selection.as_ref().is_none_or(|selection| selection.size != size) {
                let format = self.config.format;
                self.hud_selection = extra(&mut self.oom, &self.device, self.lost.get(), "HUD selection outline", |device| {
                    crate::selection::Overlay::new(device, format, size)
                });
            }
            if let Some(selection) = &self.hud_selection {
                selection.update(&self.queue, f.selection_color, f.selection_pulse, f.selection_scale);
            }
        }

        // ---- resources: the scene's buffers as they are for this frame
        if scene.records_key != self.records_key {
            self.records_bind_group = Self::make_records_bg(&self.device, &self.records_layout, &scene);
            self.records_key = scene.records_key;
        }
        prof.mark("resources");

        // one animation time for every pass of the frame
        let effects = self.anim_clock.now(f.anim_at.unwrap_or_else(Instant::now));
        let textures = f.tex_anim_at.map_or(effects, |at| self.anim_clock.now(at));
        self.anim_now = [effects[0], effects[1], textures[0], textures[1]];
        self.shadow_path = crate::shadow_cull::current_path();
        let (cascades, splits) = self.cascade_matrices(f);
        let unjittered_vp = f.proj * f.view;
        let jittered;
        // where the scene's depth has a pixel of the image, in pixels (y down)
        let mut depth_jitter = glam::Vec2::ZERO;
        // what the jitter moves the clip positions by
        let mut clip_jitter = glam::Vec2::ZERO;
        let fu: &FrameParams = if let Some(taa) = &self.taa {
            // FSR's own number of phases (ffxFsr3UpscalerGetJitterOffset)
            let period = match &taa.fsr {
                Some(_) => u64::from(crate::fsr::jitter_phase_count(world_size.0, post_size.0)),
                None => 16,
            };
            // Ray Reconstruction wants a sequence of 32 phases or more (its guide)
            let rr_on = taa.dlss.as_ref().is_some_and(|(dlss, _)| dlss.rr_on());
            let period = if rr_on { period.max(32) } else { period };
            let i = (self.frame_index % period) + 1;
            self.taa_jitter = glam::Vec2::new(halton(i, 2), -halton(i, 3));
            let jx = halton(i, 2) * 2.0 / world_size.0 as f32;
            let jy = halton(i, 3) * 2.0 / world_size.1 as f32;
            depth_jitter = glam::Vec2::new(
                halton(i, 2) * self.config.width as f32 / world_size.0 as f32,
                -halton(i, 3) * self.config.height as f32 / world_size.1 as f32,
            );
            clip_jitter = glam::Vec2::new(jx, jy);
            let mut j = f.clone();
            j.proj = Mat4::from_translation(Vec3::new(jx, jy, 0.0)) * f.proj;
            jittered = j;
            &jittered
        } else {
            f
        };
        self.frame_index = self.frame_index.wrapping_add(1);

        // ---- planar reflections this frame
        // LLViewerCamera::cameraUnderWater uses a flat region plane. Our
        // displaced surface needs the camera's actual wave height instead.
        let camera_water_level =
            lists
                .water_ground
                .camera_level(f.camera_pos.truncate(), f.time, self.settings.water_effects, f.water_height);
        // Fine interaction height stays on the GPU. Keep both eligible paths
        // within its bounded displacement; their fragments select the side.
        let wake_margin = if self.settings.water_effects.enabled && self.settings.water_effects.interactions {
            0.16
        } else {
            0.0
        };
        let above_water_possible = f.camera_pos.z >= camera_water_level - wake_margin;
        // Only the portable path needs late fragment depth at the waterline.
        // Hardware clamp keeps ordinary early depth testing for the same mesh.
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        let near_radius = f.near * (1.0 + (f.fov_y * 0.5).tan().powi(2) * (1.0 + aspect * aspect)).sqrt();
        let water_near = (f.camera_pos.z - camera_water_level).abs() <= near_radius * 1.3 + wake_margin;
        let do_water_refl = self.targets.water_refl.is_some() && !lists.water.is_empty() && above_water_possible;
        let air_view =
            self.targets.water_air.as_ref().filter(|_| !lists.water.is_empty()).and_then(|t| {
                crate::water_optics::view(f, camera_water_level, self.settings.water_effects, t.width as f32 / t.height as f32)
            });
        let do_water_air = air_view.is_some();
        let air_vp = air_view.map_or(Mat4::IDENTITY, |(v, p)| p * v);
        let mirror = f.mirror.filter(|_| self.targets.mirror.is_some());

        self.show_ao_method();
        self.contact_now = self.contact_on(f.shadows);
        // (and the traced light for the pipelines that read it: while the
        // set with `TRACE_PATH` compiles, the soft shadows and the
        // projectors' maps stay, `ShaderPaths`)
        self.rt_now = f.shadows && self.shader_paths.traced && self.rt.is_some() && self.targets.rt.is_some() && rt_faces.is_some();
        // (the traced shadows take the soft ones' place)
        self.soft_now = !self.rt_now && self.soft_on(f.shadows, f.shadow_softness);
        self.gtao_normals_now = self.targets.gtao_shown && gtao_mesh_normals_now();
        self.blur_now = motion_blur_wanted(f, snapshot.is_some());
        let rt_normals = self.rt_now && self.rt.as_ref().is_some_and(|rt| rt.lights_indirectly() || rt.traces_lights());
        self.motion_now = self.gtao_normals_now || self.taa.is_some() || self.blur_now || rt_normals;
        self.ensure_prepass_motion();
        // nothing kept the matrices while nothing read the motion: the
        // first frame that reads it again starts the history again
        self.motion_cut |= self.motion_now && !self.motion_kept;
        // rain prototype: the terrain heights (and where they are, for the
        // uniforms below)
        self.water_effects.upload_rain_ground(&self.queue, &lists.rain_ground);
        // Aurora Weather's fog: before the uniforms (its terms) and the
        // shadows (its shelter map)
        self.prepare_fog(f, &lists.fog_ground, camera_water_level);
        // Aurora Weather's debris: made or let go, its step (it moves after
        // the shadows, on the shelter map they draw)
        self.prepare_debris(f);
        let debris_shelter = self.rain_shelter_map(f).is_some();
        // snow wets nothing (the ground dries as after rain), it lies
        let (rain, snow) = if f.rain_look.snow > 0.0 { (0.0, f.rain) } else { (f.rain, 0.0) };
        // blowing sand gathers in drifts as snow does (its colour the snow's
        // tint, from the viewer), slowly; and stays while it blows
        let snow = snow.max(f.rain_look.sand * 0.35);
        // cleaned up (the Weather window): the memory starts again, every
        // cell new, as dry and bare as the open is now (a region's snow so
        // far, given below, is still the region's)
        if f.rain_look.clean {
            self.rain_wet = RainWet::default();
        }
        // filled with snow: started again with the open's snow whole, which
        // every cell takes as new (its share of it in the lee)
        if f.rain_look.fill {
            self.rain_wet = RainWet::default();
            self.rain_wet.snow = 1.0;
        }
        // the memory's square, as far as the weather is drawn, while there
        // is weather to keep (falling, or still on the ground); the
        // smallest while it is empty, which loses nothing. A new size makes
        // its textures anew (the old ones kept if video memory refuses
        // them, tried again later) and starts its texels again from the
        // open's wetness and snow so far
        // (the 3D drawing paused: the memory holds still, its size too, and
        // goes on from there once it comes back, `scene_paused`)
        let busy = rain > 0.0 || snow > 0.0 || f.rain_look.snow_lying > 0.0 || self.rain_wet.origin.is_some();
        let wet_texels = (wet_extent_wanted(f.rain_look.memory_reach, busy) * RAIN_WET_TEXELS_PER_M) as u32;
        if wet_texels != self.water_effects.rain_wet_size && !f.scene_paused {
            let lost = self.lost.get();
            let made = extra(&mut self.oom, &self.device, lost, "weather memory, a new size", |d| {
                crate::water_effects::wet_textures(d, wet_texels)
            });
            if let Some(made) = made {
                log::info!(
                    "weather memory: {} m square ({wet_texels} texels a side)",
                    wet_texels as f32 / RAIN_WET_TEXELS_PER_M
                );
                self.water_effects.install_wet(made, wet_texels);
                // (only the frame groups bind it: the TAA history stays)
                self.remake_frame_groups();
                self.rain_wet.restart_texels();
            }
        }
        let extent = self.water_effects.rain_wet_size as f32 / RAIN_WET_TEXELS_PER_M;
        self.follow_shelter(f.camera_pos);
        self.rain_wet.snow = self.rain_wet.snow.max(f.rain_look.snow_lying.clamp(0.0, 1.0));
        self.rain_wet.keeps = !f.rain_look.fall_melts || f.rain_look.sand > 0.0;
        if !f.scene_paused {
            self.rain_wet
                .advance(rain, snow, f.camera_pos.truncate(), f.rain_look.ice, f.rain_look.deep_snow, extent);
        }
        // footprints while snow lies and they are wanted
        let snow_about = snow > 0.0 || self.rain_wet.snow > RAIN_WET_DRY;
        let mut trail_on = f.rain_look.footprints && snow_about && !f.cutout;
        // the footprints' map and deep snow's base map their size only while
        // they are drawn (32 MB each, and deep snow's grid textures about
        // 55 MB more with its base map), one texel a side otherwise; a size
        // video memory refuses leaves them off, tried again later
        if !f.scene_paused {
            let trail_texels = if trail_on { crate::water_effects::SNOW_TRAIL_SIZE } else { 1 };
            if trail_texels != self.water_effects.snow_trail_size {
                let lost = self.lost.get();
                if let Some(made) = extra(&mut self.oom, &self.device, lost, "snow footprints map", |d| {
                    crate::water_effects::trail_textures(d, trail_texels)
                }) {
                    self.water_effects.install_trail(made, trail_texels);
                    self.remake_frame_groups();
                    // (started again: its texels are new)
                    self.snow_trail.last = None;
                    self.snow_trail.drawn = None;
                }
            }
            let base_texels = if f.rain_look.deep_snow && snow_about {
                crate::water_effects::SNOW_BASE_SIZE
            } else {
                1
            };
            if base_texels != self.water_effects.snow_base_size {
                let lost = self.lost.get();
                if let Some(made) = extra(&mut self.oom, &self.device, lost, "deep snow base map", |d| {
                    crate::water_effects::SnowBaseTextures::new(d, base_texels > 1)
                }) {
                    self.water_effects.install_base(made, base_texels);
                    self.remake_frame_groups();
                    self.snow_base_drawn = None;
                }
            }
        }
        trail_on &= self.water_effects.snow_trail_size == crate::water_effects::SNOW_TRAIL_SIZE;
        let trail_extent = f.rain_look.trail_extent.clamp(16.0, 128.0);
        if !f.scene_paused {
            self.snow_trail
                .advance(trail_on, snow, Vec2::from(f.rain_look.trail_centre), f.snow_fallen, trail_extent);
        }
        // the region's footprints, uploaded when they changed
        if let Some(prints) = f.snow_prints.as_ref().filter(|_| trail_on) {
            let stale = self.snow_trail.prints.as_ref().is_none_or(|p| p.1 != f.snow_prints_gen);
            if stale {
                let n = prints.len().min(MAX_SNOW_PRINTS);
                let buffer = match self.snow_trail.prints.take() {
                    Some((b, _, _)) => b,
                    None => self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("snow footprints"),
                        size: (MAX_SNOW_PRINTS * 32) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                };
                if n > 0 {
                    self.queue
                        .write_buffer(&buffer, 0, bytemuck::cast_slice(&prints[prints.len() - n..]));
                }
                self.snow_trail.prints = Some((buffer, f.snow_prints_gen, n as u32));
            }
        }
        let mut main = self.frame_uniforms(fu, fu.view, Some(fu.camera_pos), &cascades, &splits);
        main.cam_up[3] = camera_water_level;
        if self.fog_volume_now {
            main.fog_look[2][3] = crate::fog::MODE_VOLUME;
            // the fog's flow grid, for the surfaces in closed rooms
            if let Some(origin) = self.fog.as_ref().and_then(|f| f.flow_grid()) {
                let d = crate::fog::FLOW_DIMS;
                main.fog_look[4] = origin.extend(crate::fog::FLOW_CELL).to_array();
                main.fog_look[5] = [d[0] as f32, d[1] as f32, d[2] as f32, 0.0];
            }
        } else if self.fog_terms.is_some() && self.rain_shelter_map(f).is_some() {
            main.fog_look[2][3] += crate::fog::MODE_SHELTER;
        }
        if f.photo_tile != Mat4::IDENTITY {
            main.photo = photo_part(f.photo_tile);
        }
        if self.taa.as_ref().is_some_and(|t| t.fsr.is_some()) {
            main.tex_lod[0] = crate::fsr::mip_bias(world_size.0, post_size.0);
        }
        {
            // after the scene moved as a whole or the camera jumped
            // (`cut_motion_history`), the last frame's camera is in the old
            // coordinates or another view: the frame counts as still, and TAA
            // and DLSS drop their history on it
            let (prev_proj, prev_view) = self.prev_motion_view.filter(|_| !self.motion_cut).unwrap_or((f.proj, f.view));
            let eye = Vec3::from_slice(&main.eye[..3]);
            main.motion_vp = eye_view_proj(f.proj, f.view, eye, false).to_cols_array_2d();
            main.motion_prev_vp = eye_view_proj(prev_proj, prev_view, eye, false).to_cols_array_2d();
            main.motion_reproj = camera_reproj(prev_proj * prev_view, unjittered_vp).to_cols_array_2d();
        }
        if let Some((view, proj)) = air_view {
            main.water_air_vp = air_vp.to_cols_array_2d();
            main.water_air_inv_vp = air_vp.inverse().to_cols_array_2d();
            main.water_air[0] = 1.0;
            let mut rf = f.clone();
            rf.proj = proj;
            rf.shadows = false;
            let mut air = self.frame_uniforms(&rf, view, None, &cascades, &splits);
            air.misc = [0.0, 0.0, 0.0, 1.0];
            air.clip_plane = [0.0, 0.0, 1.0, -f.water_height];
            self.queue.write_buffer(&self.refl_buffers[7], 0, bytemuck::bytes_of(&air));
        }
        if self.rt_now {
            // the traced mask stands for the shadow map where it is read
            main.contact[0] = 1.0;
            main.contact[2] = 1.0;
        }
        // the blended faces opaque enough are in the depth the contact
        // shadows read
        let contact_blend = self.contact_now && crate::contact_shadows::Override::from_env().all_casters();
        if self.contact_now {
            main.contact[0] = 1.0;
            if contact_blend {
                main.contact[1] = 1.0;
            }
        }
        if self.soft_now {
            main.soft[0] = 1.0;
            if crate::soft_shadows::projectors_soft() {
                main.soft[2] = crate::soft_shadows::PROJECTOR_LIGHT_RADIUS * f.shadow_softness;
            }
        }
        main.misc = [
            // 2: GTAO's occlusion, without the normal map part the Legacy
            // pass misses (normal_map_occlusion, common.wgsl)
            if self.targets.gtao_shown {
                2.0
            } else if self.targets.ao.is_some() {
                1.0
            } else {
                0.0
            },
            if self.settings.ssr { 1.0 } else { 0.0 },
            if do_water_refl { 1.0 } else { 0.0 },
            0.0,
        ];
        // the reflections occluded along GTAO's bent normal
        // (specular_occlusion, common.wgsl)
        main.sky_ll[3] = if self.targets.gtao_shown && gtao_specular_now() { 1.0 } else { 0.0 };
        // GTAO's indirect light this frame (screen_indirect, common.wgsl)
        let indirect_now = self.targets.gtao_shown
            && self.targets.gtao.as_ref().is_some_and(|g| g.indirect.is_some())
            && gtao_indirect_now(self.settings.screen_indirect);
        // the traced indirect light, bound in its place when it is on
        let rt_gi_now = self.rt_now
            && self.rt.as_ref().is_some_and(|r| r.lights_indirectly())
            && self.targets.rt.as_ref().is_some_and(|t| t.gi.is_some());
        // the point lights' traced share, in the traced mask's `.b`
        let rt_lights_now = self.rt_now
            && self.rt.as_ref().is_some_and(|r| r.traces_lights())
            && self.targets.rt.as_ref().is_some_and(|t| t.lights.is_some());
        if let Some(m) = &mirror {
            let n = m.normal.normalize_or(Vec3::Z);
            main.mirror_plane = n.extend(-n.dot(m.point)).to_array();
            main.mirror_box = m.world_to_box.to_cols_array_2d();
            // the camera of the mirror pass (refl_frame below), which
            // mirror_tap projects the reflected rays through
            main.mirror_view_proj = (f.proj * f.view * reflection_matrix(n, -n.dot(m.point))).to_cols_array_2d();
        }
        // local lights by screen tile and depth, for the main view (light_tiles.rs)
        let light_culling = LightCulling::from_env();
        let light_tiles_on = match light_culling {
            LightCulling::Tiles | LightCulling::Check => true,
            LightCulling::All => false,
            LightCulling::Alternate => !f.all_lights,
        };
        if light_tiles_on {
            let size = [world_size.0, world_size.1];
            let lights = &f.lights[..f.lights.len().min(MAX_LIGHTS)];
            // (the eye the shaders measure depths from: the uniform's camera)
            let eye = Vec3::from_slice(&main.camera_pos[..3]);
            main.light_sets = light_tiles::bin(fu.view, fu.proj, eye, size, lights);
            main.light_sets.mode[1] = u32::from(light_culling == LightCulling::Check || f.debug.check_light_sets);
        }
        // (the traced lamps walk the same sets, rt_lights.wgsl `lights_near`)
        let mut traced_light_sets = main.light_sets;
        // The secondary surface's SSAO also needs view depth with light culling off.
        traced_light_sets.forward = light_tiles::view_forward(fu.view).extend(0.0).to_array();
        stats.light_tiles = light_tiles_on;
        // reflection probes by screen tile and depth, for the main view
        // (probes::tiles), and how its fragments walk them (sample_probes_pair)
        let probe_walk = crate::probes::ProbeWalk::from_env();
        // (the viewer asks for what the device holds, `fitted_probe_slots`:
        // this is for the frames until a new number of slots is applied)
        let probe_list: std::borrow::Cow<[crate::types::ProbeGpu]> = if f.probes.probes.iter().any(|p| p.slot[0] >= self.probes.slots) {
            f.probes.probes.iter().filter(|p| p.slot[0] < self.probes.slots).copied().collect()
        } else {
            std::borrow::Cow::Borrowed(&f.probes.probes)
        };
        let probe_sets = if f.probes.enabled && probe_walk.tiles(f.probe_walk_list) {
            let size = [world_size.0, world_size.1];
            let eye = Vec3::from_slice(&main.camera_pos[..3]);
            crate::probes::tiles(fu.view, fu.proj, eye, size, &probe_list)
        } else {
            crate::probes::ProbeSets::whole()
        };
        main.light_sets.mode[3] = probe_walk.shader_mode(f.probe_walk_list, f.debug.check_probe_sets);
        // the view shown instead of the image (debug_view in common.wgsl):
        // the cascade each pixel reads and its shadow (AURORA_DEBUG_SHADOWS
        // too), or the ambient occlusion
        static SHADOW_VIEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let cascades_asked = *SHADOW_VIEW.get_or_init(|| std::env::var_os("AURORA_DEBUG_SHADOWS").is_some());
        main.light_sets.mode[2] = match (cascades_asked || f.debug.shadows, f.debug.ambient_occlusion) {
            (true, _) => 1,
            (false, true) => 2,
            (false, false) => 0,
        };
        // AURORA_SHADOW_FILTER, to compare with the shadow lookup of before:
        // `gaps` its filter (4 x 4 taps up to two texels apart: lines along
        // the edges), `mapped` its offset along the normal-mapped normal,
        // `before` both (common.wgsl SHADOW_FILTER_GAPS, SHADOW_OFFSET_MAPPED)
        static SHADOW_BEFORE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        main.light_sets.mode[2] |= *SHADOW_BEFORE.get_or_init(|| match std::env::var("AURORA_SHADOW_FILTER").as_deref().map(str::trim) {
            Ok("gaps") => 0x100,
            Ok("mapped") => 0x200,
            Ok("before") => 0x300,
            _ => 0,
        });
        // AURORA_SHADOW_BIAS=legacy|new|alt: the receiver bias of before (a
        // fixed 0.0005 of the cascade's depth range), the one in texels, or
        // one second in two each (common.wgsl SHADOW_BIAS_LEGACY)
        static SHADOW_BIAS: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let bias = *SHADOW_BIAS.get_or_init(|| match std::env::var("AURORA_SHADOW_BIAS").as_deref().map(str::trim) {
            Ok("legacy") => 1,
            Ok("alt") => 2,
            _ => 0,
        });
        if shadow_bias_legacy_now(bias, std::time::SystemTime::now()) {
            main.light_sets.mode[2] |= 0x2000;
        }
        // AURORA_BLEND_AO=new|none|old|alt: the blended faces opaque to the
        // eye drawn into the occlusion's depth and taking the
        // screen-space occlusion and indirect light (#882), the fainter
        // ones where they lie on a solid surface; no blended face taking
        // them (#556); all of them taking those of what lies behind them;
        // or `none` and `new` one second in two each (common.wgsl
        // BLEND_SCREEN_DEPTH, BLEND_SCREEN_TERMS)
        static BLEND_AO: std::sync::OnceLock<BlendAo> = std::sync::OnceLock::new();
        let blend_ao = BLEND_AO
            .get_or_init(|| BlendAo::from_env(std::env::var("AURORA_BLEND_AO").ok().as_deref()))
            .now(std::time::SystemTime::now());
        self.blend_ao_depth = blend_ao == BlendAo::New;
        // The RT mask replaces the contact mask. A solid texel of a blended
        // face can receive it even when screen-space contact shadows are off.
        let rt_blend_receiver = self.rt_now && self.blend_ao_depth && (!self.contact_now || contact_blend);
        if rt_blend_receiver {
            main.contact[1] = 1.0;
            main.light_sets.mode[3] |= 0x400;
        }
        // AURORA_LEGACY_GLARE=0: the blended legacy faces without the glare
        // of #3259 (object.wgsl LEGACY_GLARE_OFF)
        static GLARE_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *GLARE_OFF.get_or_init(|| std::env::var("AURORA_LEGACY_GLARE").is_ok_and(|v| v.trim() == "0")) {
            main.light_sets.mode[2] |= 0x100000;
        }
        // AURORA_LEGACY_NAN=off|check: the legacy highlights and
        // environment unguarded against a NaN as in 0.9.8, or magenta where
        // the guard caught one (object.wgsl LEGACY_NAN_OFF, LEGACY_NAN_CHECK)
        static LEGACY_NAN: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        main.light_sets.mode[2] |= *LEGACY_NAN.get_or_init(|| match std::env::var("AURORA_LEGACY_NAN").as_deref().map(str::trim) {
            Ok("off") => 0x200000,
            Ok("check") => 0x400000,
            _ => 0,
        });
        // AURORA_LIGHT_SKIP=off|alt: the main view's lighting worked out in
        // full where it is known to add nothing (a black face, the sun's
        // shadow of a face turned away from the sun: #5563), as before, or
        // five seconds in ten: the image must not change, only its cost
        // (common.wgsl LIGHT_SKIP_OFF, light_skip)
        static LIGHT_SKIP: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let light_skip = *LIGHT_SKIP.get_or_init(|| match std::env::var("AURORA_LIGHT_SKIP").as_deref().map(str::trim) {
            Ok("off") => 1,
            Ok("alt") => 2,
            _ => 0,
        });
        if light_skip_off_now(light_skip, std::time::SystemTime::now()) {
            main.light_sets.mode[3] |= 0x800;
        }
        // AURORA_DEPTH_FACE_CULL=off|alt: the occlusion's depth draws every
        // blended face of the view, those of which it keeps no texel too
        // (#5563), as before, or five seconds in ten: the image must not
        // change, only its cost (common.wgsl DEPTH_FACE_CULL_OFF, object.wgsl
        // depth_contact_none)
        static DEPTH_FACE_CULL: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let depth_face_cull = *DEPTH_FACE_CULL.get_or_init(|| match std::env::var("AURORA_DEPTH_FACE_CULL").as_deref().map(str::trim) {
            Ok("off") => 1,
            Ok("alt") => 2,
            _ => 0,
        });
        if light_skip_off_now(depth_face_cull, std::time::SystemTime::now()) {
            main.light_sets.mode[3] |= 0x1000;
        }
        // the traced reflections take the place of the shading's reflection
        // this frame (common.wgsl TRACED_REFLECTIONS, the condition of
        // `fs_ssr_rt`'s pass below)
        if self.settings.ssr
            && self.rt_now
            && self.pipelines.ssr_rt.is_some()
            && self.targets.rt.is_some()
            && self.targets.gbuf.is_some()
            && self.rt.as_ref().is_some_and(|rt| rt.reflects())
        {
            main.light_sets.mode[3] |= 0x4000;
        }
        // AURORA_READ_SKIP=off|alt: the main view's faces read the normal,
        // specular and emissive maps they do not have, and work out the
        // sky's reflection they do not show (#5563), as before, or five
        // seconds in ten: the image must not change, only its cost
        // (common.wgsl READ_SKIP_OFF, read_skip)
        static READ_SKIP: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let read_skip = *READ_SKIP.get_or_init(|| match std::env::var("AURORA_READ_SKIP").as_deref().map(str::trim) {
            Ok("off") => 1,
            Ok("alt") => 2,
            _ => 0,
        });
        if light_skip_off_now(read_skip, std::time::SystemTime::now()) {
            main.light_sets.mode[3] |= 0x2000;
        }
        // AURORA_PROBE_FACE=exact|alt: the main view's surfaces find their
        // probes from their own position, as before (the grain of a wall on
        // the face of a box probe), or one second in two (common.wgsl
        // PROBE_FACE_EXACT, probe_point)
        static PROBE_FACE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let probe_face = *PROBE_FACE.get_or_init(|| match std::env::var("AURORA_PROBE_FACE").as_deref().map(str::trim) {
            Ok("exact") => 1,
            Ok("alt") => 2,
            _ => 0,
        });
        if shadow_bias_legacy_now(probe_face, std::time::SystemTime::now()) {
            main.light_sets.mode[2] |= 0x800000;
        }
        main.light_sets.mode[2] |= match blend_ao {
            BlendAo::New => 0x10000,
            BlendAo::Old => 0x4000,
            _ => 0,
        };
        // AURORA_TANGENTS=vertex|pixel|derivative|alt (common.wgsl
        // TANGENT_VERTEX, TANGENT_UNIT): the vertices' tangents, the
        // per-pixel frame where a face has none; the per-pixel frame alone;
        // the cotangent frame of before; vertex and pixel a second each
        static TANGENTS: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let tangents = *TANGENTS.get_or_init(|| match std::env::var("AURORA_TANGENTS").as_deref().map(str::trim) {
            Ok("derivative") => 0,
            Ok("pixel") => 1,
            Ok("alt") => 3,
            _ => 2,
        });
        let tangents_now = match tangents {
            3 => {
                let second = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                if second.is_multiple_of(2) { 2 } else { 1 }
            }
            t => t,
        };
        main.light_sets.mode[2] |= match tangents_now {
            2 => 0x1800,
            1 => 0x800,
            _ => 0,
        };
        // (common.wgsl SCREEN_INDIRECT)
        if indirect_now || rt_gi_now {
            main.light_sets.mode[2] |= 0x400;
        }
        // (common.wgsl TRACED_SKY: the traced probes' sight of the sky in
        // the indirect light's alpha)
        if let Some(rt) = self.rt.as_mut() {
            rt.want_probes(self.settings.rt_tuning.probes);
            rt.tune_gi(self.settings.rt_tuning);
        }
        let traced_sky = rt_gi_now && self.rt.as_ref().is_some_and(|r| r.sees_the_sky());
        if traced_sky {
            main.light_sets.mode[3] |= 0x100;
        }
        if rt_gi_now {
            main.light_sets.mode[3] |= 0x200;
        }
        // (common.wgsl LOCAL_TRACED, TRACED_LIGHTS_SHIFT, PROJECTORS_TRACED)
        if rt_lights_now {
            let tuning = self.settings.rt_tuning;
            let lights = crate::rt_shadows::traced_count(tuning) as u32;
            main.light_sets.mode[2] |= 0x100_0000 | (lights - 1) << 25;
            if tuning.projectors {
                main.light_sets.mode[2] |= 0x8000_0000;
            }
        }
        // (common.wgsl SPECULAR_AA)
        if specular_aa_now(self.settings.specular_aa) {
            main.light_sets.mode[2] |= 0x8000;
        }
        // ---- volumetric clouds (clouds.rs): over the sky of the main view
        // when the setting is on and the Legacy layer would draw something;
        // not under the water (the sky is seen through its fog), nor in a
        // cut-out photo (no sky), nor with the sky hidden. A photo, a tile of one or any other still
        // is traced once in full (clouds.rs `StillSpec`), with no history.
        // Until the noise is made the sky shader keeps the Legacy layer.
        let rt_still = snapshot.is_some() || f.photo_tile != Mat4::IDENTITY;
        let still = rt_still.then(|| {
            let photo = self.gtao.photo.unwrap_or((self.config.width, self.config.height));
            crate::clouds::StillSpec {
                origin: crate::clouds::still_origin(photo_part(f.photo_tile), photo),
            }
        });
        let cloud_params = f
            .clouds
            .as_ref()
            .filter(|_| clouds_wanted(f.cutout, f.hide_sky, f.camera_pos.z, (!f.hide_water).then_some(camera_water_level)))
            .and_then(|c| {
                let rotation = Mat4::from_mat3(glam::Mat3::from_mat4(f.view));
                crate::clouds::Params::new(f, c, f.proj * rotation, inv_view_proj_rot(f.proj, f.view))
            });
        match (&f.clouds, &mut self.clouds) {
            (None, clouds) => *clouds = None,
            (Some(_), clouds @ None) => {
                // (checked: refused, the Legacy layer stays and it is tried
                // again later; the noise file is read once it is made)
                *clouds = extra(
                    &mut self.oom,
                    &self.device,
                    self.lost.get(),
                    "volumetric clouds",
                    crate::clouds::Clouds::new,
                );
                if let Some(c) = clouds {
                    c.start_noise_read();
                }
            }
            _ => {}
        }
        // (the targets are made before the decision: refused, this frame
        // draws the Legacy layer)
        let cloud_size = (self.targets.color_tex.width().max(2), self.targets.color_tex.height().max(2));
        let cloud_targets_ok = match (&mut self.clouds, &cloud_params) {
            (Some(c), Some(_)) if c.ready() => cloud_targets(&mut self.oom, c, &self.device, cloud_size, still.is_some(), self.lost.get()),
            _ => false,
        };
        self.clouds_now = cloud_params.is_some() && cloud_targets_ok;
        if self.clouds_now {
            // (env.wgsl, features.w: the sky pass leaves the clouds to clouds.rs)
            main.features[3] = 1;
        }
        self.queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&main));
        // the pipelines compiled for these switches, once they are made:
        // scene pass A and the exact blend order draw with them, and they
        // read this buffer alone (pipeline_fold.rs)
        // (the probes' set, which they read too, is written further down:
        // the set is chosen after it)
        let mut fold_words = pipeline_fold::Words {
            light_mode_w: main.light_sets.mode[3],
            sky_ll: main.sky_ll,
            contact: main.contact,
            misc: main.misc,
            soft: main.soft,
            photo: main.photo,
            water_air: main.water_air,
            light_mode: [main.light_sets.mode[1], main.light_sets.mode[2]],
            params_z: main.params[2],
            features: [main.features[0], main.features[1]],
            fog_mode: main.fog_look[2][3],
            sky_obj_light_w: main.sky_obj_light[3],
            tex_lod_x: main.tex_lod[0],
            mirror_normal: [main.mirror_plane[0], main.mirror_plane[1], main.mirror_plane[2]],
            probes_enabled: 0,
        };
        let fu_sun_color = main.sun_color;
        let fu_sky = [main.sky_zenith, main.sky_horizon, main.ground_color];
        let fu_sky_rows = crate::rt_hit_light::sky_rows(&f.sky, main.soft[1]);
        // a pixel whose drawn faces are asked: the same camera, narrowed to it
        let main_vp = Mat4::from_cols_array_2d(&main.view_proj);
        // (asked in window pixels: a photo frame answers none of them)
        let drawn_px = if snapshot.is_none() {
            self.drawn_pick.begin(
                (self.config.width, self.config.height),
                main_vp.inverse(),
                unjittered_vp.inverse(),
                Curvature::new(f.camera_pos, f.curvature),
            )
        } else {
            None
        };
        if let Some((x, y, mode)) = drawn_px {
            let narrow = crate::drawn_pick::narrow(x, y, self.config.width, self.config.height);
            let mut u = main;
            // (its group binds no soft shadow mask)
            u.soft[0] = 0.0;
            u.soft[3] = u8::from(mode.through_ignored()) as f32;
            u.view_proj = (narrow * main_vp).to_cols_array_2d();
            u.eye_view_proj = (narrow * Mat4::from_cols_array_2d(&main.eye_view_proj)).to_cols_array_2d();
            self.queue.write_buffer(&self.refl_buffers[6], 0, bytemuck::bytes_of(&u));
        }
        if let Some(view) = lists.hud_view {
            let mut hud = main;
            // (its group binds no soft shadow mask)
            hud.soft[0] = 0.0;
            hud.view_proj = view.matrix().to_cols_array_2d();
            // (HUD records are in screen space: nothing to take away)
            hud.eye_view_proj = hud.view_proj;
            hud.eye = [0.0; 4];
            // nor a planet under it: the curvature would lower every HUD face
            // by the drop at the camera's place in the region
            hud.curvature = [0.0; 4];
            hud.screen = [
                self.config.width as f32,
                self.config.height as f32,
                1.0 / self.config.width as f32,
                1.0 / self.config.height as f32,
            ];
            self.queue.write_buffer(&self.refl_buffers[5], 0, bytemuck::bytes_of(&hud));
            if self
                .hud_depth
                .as_ref()
                .is_none_or(|(w, h, _)| *w != self.config.width || *h != self.config.height)
            {
                let depth = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("HUD depth"),
                    size: wgpu::Extent3d {
                        width: self.config.width,
                        height: self.config.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: DEPTH_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                self.hud_depth = Some((self.config.width, self.config.height, depth.create_view(&Default::default())));
            }
        }
        // `lit`: the mirror, lit as the main view (the Legacy Viewer's hero
        // probe is a cube snapshot of the deferred pipeline: the sun's
        // shadows, gDeferredSunProbeProgram having hasShadows, and the
        // reflection probes, mRadiancePass, LLHeroProbeManager::renderProbes).
        // Its shadows are the main view's cascades (shadow_factor picks them
        // from the real camera); without the probes its surfaces took the
        // sky's light, pale skin and black latex turned blue (#3479)
        let refl_frame = |this: &Self, n: Vec3, d: f32, keep_offset: f32, lit: bool| {
            let m = reflection_matrix(n, d);
            let mut rf = f.clone();
            rf.shadows = lit && f.shadows;
            let mut u = this.frame_uniforms(&rf, f.view * m, None, &cascades, &splits);
            // 2: a reflection pass whose view is mirrored (mirrored_pass, common.wgsl)
            u.misc = [0.0, 0.0, 0.0, 2.0];
            u.clip_plane = n.extend(d + keep_offset).to_array();
            if lit {
                u.light_sets.mode[2] |= crate::probes::capture_lighting::LIT;
            }
            u
        };
        let mut water_vp = Mat4::IDENTITY;
        let mut mirror_vp = Mat4::IDENTITY;
        let mut mirror_eye = Vec3::ZERO;
        // the reflections' own pixel size, for the stars' footprint
        let star_pass = |t: &Option<ReflTarget>| {
            t.as_ref().map_or([0.0; 4], |t| {
                let (w, h) = (t.width.max(1) as f32, t.height.max(1) as f32);
                [w, h, 1.0 / w, 1.0 / h]
            })
        };
        // The places the probe's capture and the mirror are drawn from, whose
        // openness their faces take with the traced probes (rt_gi.wgsl
        // `gi_points`, common.wgsl `reflection_open`; TRACED_SKY tells them)
        let mut gi_points: [Option<Vec3>; 2] = [None; 2];
        if do_water_refl {
            let mut u = refl_frame(self, Vec3::Z, -f.water_height, 0.05, false);
            // The mirror flips z after the bend: a point bent down by the
            // drop would come out raised by it, its reflection twice the
            // drop too high. Bent up, it comes out as the reflection of the
            // flat world bent down, as the water it is seen in (exact for
            // this horizontal plane; a mirror's tilted plane is near the
            // camera, where the drop is nothing)
            u.curvature[2] = -u.curvature[2];
            u.sky_star_pass = star_pass(&self.targets.water_refl);
            water_vp = Mat4::from_cols_array_2d(&u.view_proj);
            self.queue.write_buffer(&self.refl_buffers[0], 0, bytemuck::bytes_of(&u));
        }
        if let Some(m) = &mirror {
            let n = m.normal.normalize_or(Vec3::Z);
            let mut u = refl_frame(self, n, -n.dot(m.point), 0.01, true);
            u.sky_star_pass = star_pass(&self.targets.mirror);
            // (half a metre in front of it, on the camera's side: on its
            // plane the place is the mirror's own panel)
            if traced_sky {
                u.light_sets.mode[3] |= 0x100;
                let side = if n.dot(f.camera_pos - m.point) < 0.0 { -n } else { n };
                gi_points[1] = Some(m.point + side * 0.5);
            }
            mirror_vp = Mat4::from_cols_array_2d(&u.view_proj);
            mirror_eye = Vec3::from_slice(&u.camera_pos[..3]);
            self.queue.write_buffer(&self.refl_buffers[1], 0, bytemuck::bytes_of(&u));
        }
        // ---- reflection probes: list for the shaders, face capture uniforms
        self.probes.upload(&self.queue, f.probes.enabled, &probe_list, &probe_sets);
        fold_words.probes_enabled = crate::probes::enabled_word(f.probes.enabled, probe_list.len());
        // (nor while the 3D drawing is paused, `scene_paused`: its switches,
        // the shadows off among them, would compile a set no scene is drawn
        // with)
        let pipelines_settled = self.pipeline_build.is_none() && self.reload_build.is_none() && !f.scene_paused;
        let folded = self
            .pipelines
            .fold
            .frame(&self.device, &mut self.pipeline_workers, &fold_words, pipelines_settled);
        let folded = folded.as_deref();
        let capture = f.probes.capture;
        // skies with a probe ambiance light with the probes' irradiance
        // (shade_pbr), which gets a capture of its own
        let irr_capture = capture.is_some() && !f.sky.classic && !f.sky.no_post;
        let mut probe_vp = Mat4::IDENTITY;
        let mut probe_shadow_now: Option<Mat4> = None;
        if let Some(c) = &capture {
            let mut cf = f.clone();
            cf.shadows = false;
            // RenderReflectionProbeDrawDistance only culls: setup3DRender keeps
            // the far clip at MAX_FAR_CLIP * 2, so the terrain goes on past it.
            // The objects stop at the probe's reach (below)
            let near = c.near.max(0.1);
            cf.proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(std::f32::consts::FRAC_PI_2, 1.0, near);
            let mut u = self.frame_uniforms(&cf, crate::probes::face_view(c.origin, c.face), None, &cascades, &splits);
            probe_vp = Mat4::from_cols_array_2d(&u.view_proj);
            // reflection pass: no SSAO / SSR / mirrors, no clip plane; the
            // surfaces lit by the probes where the scene is. 2: the views of a
            // cube's faces are mirrored (probes::face_view), so a surface facing
            // the probe is rasterized as a back face
            let (radiance_bits, irradiance_bits) = crate::probes::capture_lighting::bits(c.sky_only, irr_capture);
            u.misc = [0.0, 0.0, 0.0, 2.0];
            u.clip_plane = [0.0; 4];
            u.light_sets.mode[2] |= radiance_bits | crate::probes::capture_lighting::DOME;
            if traced_sky {
                u.light_sets.mode[3] |= 0x100;
                gi_points[0] = Some(c.origin);
            }
            // the sun stops at the roofs (display_cube_face, generateSunShadow)
            if !c.sky_only && irr_capture && f.shadows {
                if c.face == 0 {
                    let vp = crate::probes::shadow_matrix(c.origin, f.sun_dir);
                    self.probe_shadow_vp = vp;
                    probe_shadow_now = Some(vp);
                    let shadow = ShadowU {
                        vp: vp.to_cols_array_2d(),
                        anim_clock: self.anim_now,
                        // not the rain prototype's shelter map
                        kind: [0; 4],
                    };
                    self.queue.write_buffer(&self.probe_shadow_buffer, 0, bytemuck::bytes_of(&shadow));
                }
                let range = crate::probes::SHADOW_RANGE;
                let outside = Mat4::from_translation(Vec3::splat(1.0e6)).to_cols_array_2d();
                u.cascade_vp = [self.probe_shadow_vp.to_cols_array_2d(), outside, outside];
                u.cascade_splits = [range, range, range, 1.0];
                u.params[2] = 1.0;
            }
            let r = crate::probes::CAPTURE_RES as f32;
            u.screen = [r, r, 1.0 / r, 1.0 / r];
            self.queue.write_buffer(&self.refl_buffers[2], 0, bytemuck::bytes_of(&u));
            if c.face == 0 {
                self.probe_irr_faces = 0;
            }
            if irr_capture {
                irradiance_pass_uniforms(&mut u, c.light_scale, f.lights.len().min(MAX_LIGHTS));
                u.light_sets.mode[2] |= irradiance_bits;
                let r = crate::probes::IRR_CAPTURE_RES as f32;
                u.screen = [r, r, 1.0 / r, 1.0 / r];
                self.queue.write_buffer(&self.refl_buffers[8], 0, bytemuck::bytes_of(&u));
                self.probe_irr_faces |= 1 << c.face;
            }
        }
        // impostor pictures: lit like the scene, seen from the camera
        let imp_caps: Vec<&ImpostorCapture> = lists.impostor_captures.iter().take(IMPOSTOR_CAPTURES).collect();
        for (i, c) in imp_caps.iter().enumerate() {
            let mut cf = f.clone();
            cf.shadows = false;
            cf.proj = ortho_reverse_z(c.half.max(0.1), 0.05, c.depth.max(0.5));
            let mut u = self.frame_uniforms(&cf, c.view, None, &cascades, &splits);
            u.misc = [0.0, 0.0, 0.0, 1.0];
            u.clip_plane = [0.0; 4];
            // neither haze (a classic sky's grows with its distance
            // multiplier) nor fog over the few metres to the picture's
            // eye: the card takes those of its real distance
            u.sky_ll[1] = 0.0;
            u.fog[3] = 0.0;
            // flat: the card is bent where it stands (vs_impostor)
            u.curvature = [0.0; 4];
            let r = IMPOSTOR_TILE as f32;
            u.screen = [r, r, 1.0 / r, 1.0 / r];
            self.queue.write_buffer(&self.refl_buffers[3 + i], 0, bytemuck::bytes_of(&u));
        }
        // the far terrain's survey: straight down, without light nor haze
        let survey_now = f
            .far_terrain
            .as_ref()
            .and_then(|far| far.survey.clone())
            .filter(|_| !f.photo_job)
            .filter(|survey| {
                self.far_survey
                    .as_mut()
                    .is_some_and(|s| s.ready(&self.device, [&self.frame_layout, &self.records_layout, &self.tex_layout], survey))
            });
        if let Some(survey) = &survey_now {
            let half = survey.size * 0.5;
            let top = survey.range[1] + 2.0;
            let eye = Vec3::new(survey.corner[0] + half, survey.corner[1] + half, top);
            let mut cf = f.clone();
            cf.shadows = false;
            cf.camera_pos = eye;
            cf.proj = ortho_reverse_z(half, 0.05, (top - survey.range[0] + 2.0).max(1.0));
            let view = glam::camera::rh::view::look_to_mat4(eye, Vec3::NEG_Z, Vec3::Y);
            let mut u = self.frame_uniforms(&cf, view, None, &cascades, &splits);
            u.misc = [0.0, 0.0, 0.0, 1.0];
            u.clip_plane = [0.0; 4];
            u.sky_ll[1] = 0.0;
            u.fog[3] = 0.0;
            u.curvature = [0.0; 4];
            let r = crate::far_survey::PIXELS as f32;
            u.screen = [r, r, 1.0 / r, 1.0 / r];
            self.queue.write_buffer(&self.refl_buffers[9], 0, bytemuck::bytes_of(&u));
        }
        let old_impostor_atlas = self.impostors.prepare(&self.device, lists);
        let n_sprites = lists.impostor_sprites.len();
        if n_sprites > 0 {
            self.queue.write_buffer(
                &self.impostors.sprites,
                0,
                bytemuck::cast_slice(&lists.impostor_sprites[..n_sprites]),
            );
        }
        // projector shadow maps of the frame (none without shadows)
        let shelter_map = self.rain_shelter_map(f);
        let spot_vp: [Option<Mat4>; SPOT_SHADOWS] =
            spot_shadow_views(f, self.shadow_count as usize, shelter_map, self.traced_projectors()).map(|v| v.map(|(_, m)| m));
        for (i, m) in cascades.iter().copied().map(Some).chain(spot_vp).enumerate() {
            let Some(m) = m else { continue };
            let u = ShadowU {
                vp: m.to_cols_array_2d(),
                anim_clock: self.anim_now,
                kind: [u32::from(shelter_map.is_some_and(|(k, _)| i == CASCADES + k)), 0, 0, 0],
            };
            self.queue.write_buffer(&self.shadow_buffers[i], 0, bytemuck::bytes_of(&u));
        }
        // glow passes only when some visible face glows (RenderGlow)
        // (a cut-out photo's alpha holds its coverage instead, cutout.rs)
        let glow_on = f.glow && !f.cutout && (!lists.glow.is_empty() || !lists.glow_alpha.is_empty() || lists.blend_glow.contains(&true));
        // diagnostic: AURORA_GLOW_SKIP bits leave out a family of glowing faces
        // (2 opaque, 4 alpha pool, 8 blended)
        static GLOW_SKIP: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let glow_skip = *GLOW_SKIP.get_or_init(|| std::env::var("AURORA_GLOW_SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
        // Aurora's bloom: its levels kept while on (or alternated), none
        // under a debug view, which replaces the image
        let bloom = {
            static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let secs = START.get_or_init(Instant::now).elapsed().as_secs();
            let debug_view = f.debug_glow || f.debug.shadows || f.debug.ambient_occlusion;
            let (strength, keep) = crate::bloom::Override::from_env().strength(if debug_view { 0.0 } else { f.bloom }, secs);
            if keep && !debug_view {
                self.bloom.ensure(&self.device, post_size);
            } else {
                self.bloom.release();
            }
            if self.bloom.norm() > 0.0 { strength.clamp(0.0, 1.0) } else { 0.0 }
        };
        // "HDR and Emissive" off: LLPipeline::renderFinalize skips the
        // luminance, the exposure, the tone mapping and the CAS for
        // gammaCorrect, which only encodes and clamps (legacyGamma kept on
        // skies without a probe ambiance, as no_post below)
        let hdr = self.settings.hdr;
        // FSR sharpens with its own RCAS: CAS on top of it turns FSR's
        // faint sub-pixel pattern into a visible checkerboard. DLSS has no
        // sharpening of its own any more (NVIDIA's guide 3.11 has the
        // viewer sharpen after it, with a setting): CAS does, as after TAA.
        // MetalFX has none either.
        let dlss_on = self.taa.as_ref().and_then(|t| t.dlss.as_ref()).is_some_and(|(d, _)| d.on())
            || self.taa.as_ref().is_some_and(|t| t.metalfx.is_some());
        let cas = hdr && (dlss_on || !matches!(self.settings.aa, AntiAliasing::Fsr(_)));
        let (post_sharpen, mut upscale_sharpen) = crate::rlva::resolution::sharpening(f.sharpen, cas, spatial_upscale);
        let mut post = PostU {
            exposure: if hdr { f.exposure } else { 1.0 },
            // SMAA works on a gamma-encoded 8-bit image
            output_srgb: if self.surface_srgb && self.smaa_targets.is_none() {
                1.0
            } else {
                0.0
            },
            // classic skies are not tone mapped (Firestorm: no_post + legacy gamma)
            tonemapper: if f.sky.no_post || !hdr {
                2.0
            } else {
                match self.settings.tonemapper {
                    Tonemapper::KhronosNeutral => 0.0,
                    Tonemapper::Aces => 1.0,
                }
            },
            fxaa: if self.settings.aa == AntiAliasing::Fxaa { 1.0 } else { 0.0 },
            sharpen: post_sharpen,
            glow: if glow_on { 1.0 } else { 0.0 },
            debug_glow: {
                static DEBUG_GLOW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                let env = *DEBUG_GLOW.get_or_init(|| std::env::var_os("AURORA_DEBUG_GLOW").is_some());
                if env || f.debug_glow { 1.0 } else { 0.0 }
            },
            // legacyGamma (postDeferredTonemap / CASF LEGACY_GAMMA): same
            // condition as no_post in LLPipeline::tonemap / applyCAS
            legacy_gamma: if f.sky.no_post && f.sky.gamma.is_finite() {
                f.sky.gamma.max(0.0)
            } else {
                1.0
            },
            bloom,
            bloom_threshold: crate::bloom::THRESHOLD,
            bloom_knee: crate::bloom::KNEE,
            bloom_norm: self.bloom.norm() * crate::bloom::GAIN,
            // RenderTonemapMix on skies that are not classic; a classic sky
            // tone mapped all the same (probe ambiance above 0) is not mixed
            // (LLSettingsSky::getTonemapMix, LLSettingsVOSky::applySpecial)
            tonemap_mix: if f.sky.classic || !hdr {
                0.0
            } else {
                f.tonemap_mix.clamp(0.0, 1.0)
            },
            auto_exposure: 1.0,
            cutout: match (f.cutout, snapshot.is_some() || f.cutout_alpha, f.cutout_key) {
                (false, ..) => 0.0,
                (true, true, _) => 1.0,
                (true, false, None) => 2.0,
                (true, false, Some(_)) => 3.0,
            },
            dither: {
                // AURORA_DITHER=0: the image as the target rounds it, to
                // compare the bands
                static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                if *OFF.get_or_init(|| std::env::var("AURORA_DITHER").is_ok_and(|v| v.trim() == "0")) {
                    0.0
                } else {
                    // (SMAA's image is 8 bits whatever the surface's)
                    dither_step(if self.smaa_targets.is_some() {
                        Smaa::LDR
                    } else {
                        self.config.format
                    })
                }
            },
            photo_part: photo_part(f.photo_tile),
            cutout_key: f.cutout_key.map_or([0.0; 4], |[r, g, b]| [r, g, b, 1.0]),
        };
        self.queue.write_buffer(&self.post_buffer, 0, bytemuck::bytes_of(&post));
        if let (true, Some(t)) = (self.contact_now, &self.targets.contact) {
            // the light through the projection the depth prepass was drawn
            // with (jittered under TAA)
            let light = crate::contact_shadows::light_projection(fu.proj * fu.view, f.sun_dir);
            // an infinite reversed projection keeps its near plane there
            // (centred or not: tiled photos); a photo larger than the
            // viewfinder marches as much further
            self.contact
                .write(&self.device, &self.queue, t, light, fu.proj.w_axis.z, f.photo_scale);
        }
        // what the traced reflections read after the scene copy
        let rt_clip_from_world = fu.proj * fu.view;
        let fu_camera = fu.camera_pos;
        if let (true, Some(rt), Some(t)) = (self.rt_now, &mut self.rt, &self.targets.rt) {
            rt.write(
                &self.queue,
                t,
                fu.proj * fu.view,
                fu.camera_pos,
                f.sun_dir,
                traced_light_up(f.sun_dir),
                self.contact_now,
                self.settings.rt_tuning.sun_softness,
            );
            rt.write_texture_clock(&self.queue, [self.anim_now[2], self.anim_now[3]]);
        }
        if let (true, Some(t)) = (self.targets.gtao_shown, &mut self.targets.gtao) {
            let prev = self.prev_view_proj.unwrap_or(unjittered_vp);
            let intensity = crate::gtao::intensity_override().unwrap_or(self.settings.screen_indirect_intensity);
            let frame = crate::gtao::Frame {
                index: self.frame_index,
                temporal: gtao_temporal_now(),
                previous_camera: self.prev_view_proj.is_some(),
            };
            let normals = self.gtao_normals_now.then_some(f.view);
            let reproj = crate::gtao::reprojection(f.view, prev);
            let photo = (f.photo_tile != Mat4::IDENTITY).then(|| photo_part(f.photo_tile));
            let context = f.photo_context == crate::types::PhotoContext::Use;
            self.gtao
                .write(&self.queue, t, f.proj, reproj, intensity, frame, normals, photo, context);
        } else if self.targets.ao.is_some() {
            let samples = if self.settings.ssao >= 2 { 16.0 } else { 8.0 };
            let u = SsaoU {
                view_proj: unjittered_vp.to_cols_array_2d(),
                inv_view_proj: unjittered_vp.inverse().to_cols_array_2d(),
                camera_pos: f.camera_pos.extend(0.0).to_array(),
                // Firestorm defaults: RenderSSAOScale 500, RenderSSAOMaxScale
                // 200, RenderSSAOFactor 0.3 (LLPipeline::bindDeferredShader);
                // normal_map_occlusion (common.wgsl) carries the same three
                params: [500.0, samples, 200.0, 0.3],
            };
            self.queue.write_buffer(&self.ssao.buffer, 0, bytemuck::bytes_of(&u));
        }

        // ---- particles
        let n_particles = if !lists.particles.is_empty() {
            let bytes = std::mem::size_of_val(lists.particles.as_slice()) as u64;
            crate::gpu_alloc::grow_upload_buffer(
                &self.device,
                &mut self.particle_buffer,
                &mut self.particle_backoff,
                "particles",
                bytes,
            );
            let count = lists
                .particles
                .len()
                .min((self.particle_buffer.size() / std::mem::size_of::<ParticleInstance>() as u64) as usize)
                .min(u32::MAX as usize);
            self.queue
                .write_buffer(&self.particle_buffer, 0, bytemuck::cast_slice(&lists.particles[..count]));
            count as u32
        } else {
            0
        };

        // ---- shadow caster culling per cascade (CPU lists: the terrain,
        // and every caster without the GPU lists). Each cascade keeps the
        // casters that can shadow what the view samples in it
        // (shadow_cull.rs); opaque ones are drawn depth only.
        let shadow_path = self.shadow_path;
        let caster_planes = if f.shadows && shadow_path & crate::shadow_cull::path::TIGHT != 0 {
            let (near, far) = crate::shadow_cull::cascade_reach(splits, shadow_path & crate::shadow_cull::path::PIXEL_SPLITS != 0);
            // the receivers of the whole photo, which every tile's cascades
            // cover: the view's volume is centred on its axis, a tile's
            // frustum is not
            let proj = whole_proj(f.proj, f.photo_tile);
            crate::shadow_cull::cascade_caster_planes(
                &crate::shadow_cull::ReceiverView {
                    inv_view: f.view.inverse(),
                    tan_x: 1.0 / proj.x_axis.x.abs().max(1e-6),
                    tan_y: 1.0 / proj.y_axis.y.abs().max(1e-6),
                    near: f.near,
                },
                -f.sun_dir.normalize_or(Vec3::Z),
                near,
                far,
                // (orthographic: the first row of a cascade's matrix is the
                // light's right axis over its half extent)
                cascades.map(|m| 2.0 / (m.row(0).truncate().length().max(1e-6) * self.shadow_size as f32)),
                crate::soft_shadows::reach(self.soft_now, f.shadow_softness),
            )
        } else {
            [crate::shadow_cull::CASTER_PLANES_ALL; CASCADES]
        };
        let shadow_depth_only = shadow_path & crate::shadow_cull::path::DEPTH_ONLY != 0 && !draw_lists.portal_clipping;
        // Opaque casters that the cascade before holds are left out of a
        // cascade, which takes their depth from that finer map
        // (shadow_merge.rs): both pairs of cascades, or none.
        let merges: [Option<crate::shadow_cull::Merge>; crate::shadow_merge::STEPS] =
            if f.shadows && shadow_depth_only && shadow_path & crate::shadow_cull::path::MERGE != 0 {
                std::array::from_fn(|i| crate::shadow_cull::merge_of(&cascades, i + 1, self.shadow_size, self.shadow_merge.scratch_size()))
            } else {
                [None; crate::shadow_merge::STEPS]
            };
        let merges: Option<[crate::shadow_cull::Merge; crate::shadow_merge::STEPS]> = match merges {
            [Some(a), Some(b)] => Some([a, b]),
            _ => None,
        };
        let merge_size = if merges.is_some() { self.shadow_size as f32 } else { 0.0 };
        if let Some(merges) = &merges {
            for (step, m) in merges.iter().enumerate() {
                self.shadow_merge.write(&self.queue, step, m, self.shadow_size);
            }
        }
        let mut shadow_lists: [Vec<DrawCmd>; CASCADES] = Default::default();
        let mut shadow_alpha_lists: [Vec<DrawCmd>; CASCADES] = Default::default();
        let mut shadow_terrain_lists: [Vec<DrawCmd>; CASCADES] = Default::default();
        if f.shadows {
            for (ci, m) in cascades.iter().enumerate() {
                let casters = lists.shadow_casters.iter().map(|c| (false, c));
                for (terrain, c) in casters.chain(lists.terrain_shadow_casters.iter().map(|c| (true, c))) {
                    if !crate::gpu_cull::in_cascade(m, c.center, c.radius)
                        || !crate::shadow_cull::casts_into(&caster_planes[ci], c.center, c.radius)
                        || (!c.alpha
                            && shadow_depth_only
                            && crate::shadow_cull::merged_from_finer(&cascades, &caster_planes, merge_size, ci, c.center, c.radius))
                    {
                        continue;
                    }
                    if terrain && (c.alpha || !shadow_depth_only) {
                        shadow_terrain_lists[ci].push(c.cmd);
                    } else if c.alpha || !shadow_depth_only {
                        shadow_alpha_lists[ci].push(c.cmd);
                    } else {
                        shadow_lists[ci].push(c.cmd);
                    }
                }
            }
        }
        // casters of the CPU lists in each projector's shadow map
        let mut spot_lists: [Vec<DrawCmd>; SPOT_SHADOWS] = Default::default();
        let mut spot_terrain_lists: [Vec<DrawCmd>; SPOT_SHADOWS] = Default::default();
        for (k, vp) in spot_vp.iter().enumerate() {
            let Some(vp) = vp else { continue };
            let planes = crate::gpu_cull::view_planes(*vp).map(|p| p.to_array());
            let inside = |c: &&ShadowCaster| crate::gpu_cull::sphere_in(&planes, c.center, c.radius);
            // the shelter map: what stands still, glass too (as the GPU's
            // shelter bin), not the shadows' casters
            let casters = if shelter_map.is_some_and(|(s, _)| s == k) {
                &lists.shelter_casters
            } else {
                &lists.shadow_casters
            };
            spot_lists[k].extend(casters.iter().filter(inside).map(|c| c.cmd));
            spot_terrain_lists[k].extend(lists.terrain_shadow_casters.iter().filter(inside).map(|c| c.cmd));
        }

        // ---- indirect args
        self.indirect_cpu.clear();
        // The CPU-built lists get the same index-range bound as cull.wgsl's
        // write_args: wgpu's indirect validation is off (main_thread.rs).
        let index_limit = (scene.indices.size() / 2).min(u64::from(u32::MAX)) as u32;
        let cpu_clamped = std::cell::Cell::new(0u32);
        let push = |cpu: &mut Vec<DrawIndexedIndirect>, l: &[DrawCmd]| -> (u64, u32) {
            let start = cpu.len() as u64 * std::mem::size_of::<DrawIndexedIndirect>() as u64;
            cpu.extend(l.iter().map(|c| {
                let mut d = DrawIndexedIndirect::from(c);
                if crate::gpu_cull::bound_cpu_draw(&mut d, index_limit) {
                    cpu_clamped.set(cpu_clamped.get() + 1);
                }
                d
            }));
            (start, l.len() as u32)
        };
        let cpu = &mut self.indirect_cpu;
        let main_lists = main_view_lists(lists, f.cutout);
        let mut rg = {
            let [
                terrain,
                terrain_pbr,
                terrain_mask,
                opaque,
                opaque_2s,
                mask,
                mask_2s,
                water,
                water_exclusion,
                blend,
                glow,
                glow_alpha,
                blend_under,
            ] = main_lists.map(|(list, _)| push(cpu, list));
            Ranges {
                terrain,
                terrain_pbr,
                terrain_mask,
                opaque,
                opaque_2s,
                mask,
                mask_2s,
                water,
                water_exclusion,
                blend,
                glow,
                glow_alpha,
                blend_under,
                ..Default::default()
            }
        };
        let main_count = cpu.len();
        // GPU draw lists this frame (gpu_cull.rs)
        let gpu = lists.gpu.filter(|_| self.gpu_cull);
        // GPU occlusion of the main draws (AURORA_NO_OCCLUSION turns it off)
        static NO_OCCLUSION: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let occl = self.settings.occlusion
            && (main_count > 0 || gpu.is_some())
            && !*NO_OCCLUSION.get_or_init(|| std::env::var_os("AURORA_NO_OCCLUSION").is_some());
        if occl {
            use crate::occlusion::CullDraw;
            let mut cull = std::mem::take(&mut self.cull_cpu);
            cull.clear();
            for (l, kind) in main_lists {
                cull.extend(l.iter().map(|c| CullDraw {
                    sphere: c.bounds,
                    kind,
                    _pad: [0; 3],
                }));
            }
            debug_assert_eq!(cull.len(), main_count);
            let vp = fu.proj * fu.view;
            let records = scene.record_slots;
            self.occlusion.prepare(
                &self.device,
                &self.queue,
                &self.targets.depth_ss,
                world_size.0,
                world_size.1,
                vp,
                &cull,
                records,
            );
            self.cull_cpu = cull;
        }
        if let Some(g) = &gpu {
            let probe = capture.filter(|c| !c.sky_only);
            let mut flags = 0;
            for (on, bit) in [
                (g.shadows && f.shadows, frame_flags::SHADOWS),
                (g.reflections || do_water_air, frame_flags::REFLECTIONS),
                (do_water_refl, frame_flags::WATER),
                (do_water_air, frame_flags::WATER_AIR),
                (mirror.is_some(), frame_flags::MIRROR),
                (probe.is_some(), frame_flags::PROBE),
                (occl, frame_flags::OCCLUSION),
                (profile(), frame_flags::SHADOW_STATS),
                (!shadow_depth_only, frame_flags::SHADOW_ALPHA_ALL),
                (crate::shadow_cull::blend_casts(), frame_flags::BLEND_CASTS),
                (self.rain_shelter(f), frame_flags::SPOT_SHELTER),
            ] {
                if on {
                    flags |= bit;
                }
            }
            let mut frame = CullFrame::new(
                g,
                &cascades,
                &caster_planes,
                merge_size,
                [water_vp, mirror_vp, probe_vp],
                spot_vp,
                probe_shadow_now,
                flags,
            );
            frame.groups[3] = self.shelter_slot as u32;
            if let Some(c) = &capture {
                frame.probe_eye = c.origin.extend(c.reach).to_array();
            }
            if do_water_air {
                frame.water_air = crate::gpu_cull::view_planes(air_vp).map(|p| p.to_array());
                frame.dist[1] = frame.dist[1].max(g.draw_distance.min(200.0));
            }
            // the same limit as the CPU-built lists' bound (`push`)
            self.cull
                .prepare(&self.device, &self.queue, scene.face_count, scene.object_count, index_limit, frame);
        }
        let cpu = &mut self.indirect_cpu;
        let hud_opaque_range = push(cpu, &lists.hud_opaque);
        let hud_blend_range = push(cpu, &lists.hud_blend);
        let hud_debug_red_range = push(cpu, &lists.hud_debug_red);
        let hud_debug_blue_range = push(cpu, &lists.hud_debug_blue);
        let hud_select_faces_range = push(cpu, &lists.hud_select_faces);
        let hud_wire_child = push(cpu, &lists.hud_select_child);
        let hud_wire_root = push(cpu, &lists.hud_select_root);
        let hud_outline_root = push(cpu, &lists.hud_select_outline_root);
        let hud_outline_child = push(cpu, &lists.hud_select_outline_child);
        let hud_select_pattern_range = push(cpu, &lists.hud_select_pattern);
        rg.debug_red = push(cpu, &lists.debug_red);
        rg.land_overlay = push(cpu, &lists.land_overlay);
        rg.debug_blue = push(cpu, &lists.debug_blue);
        rg.debug_green = push(cpu, &lists.debug_green);
        rg.debug_yellow = push(cpu, &lists.debug_yellow);
        rg.select_root = push(cpu, &lists.select_root);
        rg.creation_preview = push(cpu, &lists.creation_preview);
        rg.physics_shapes = push(cpu, &lists.physics_shapes);
        rg.select_child = push(cpu, &lists.select_child);
        rg.select_faces = push(cpu, &lists.select_faces);
        rg.select_outline_root = push(cpu, &lists.select_outline_root);
        rg.select_outline_child = push(cpu, &lists.select_outline_child);
        let world_outline_layers = queue_outline_layers(&lists.select_outline_prims, main_vp, world_outline_size, main.curvature, |cmds| {
            push(cpu, cmds)
        });
        let hud_outline_layers = lists.hud_view.map_or_else(Vec::new, |view| {
            queue_outline_layers(
                &lists.hud_select_outline_prims,
                view.matrix(),
                [self.config.width, self.config.height],
                [0.0; 4],
                |cmds| push(cpu, cmds),
            )
        });
        rg.select_pattern = push(cpu, &lists.select_pattern);
        rg.part_faces = push(cpu, &lists.part_faces);
        rg.fit_garment = push(cpu, &lists.fit_garment);
        rg.fit_body = push(cpu, &lists.fit_body);
        let imp_ranges: Vec<((u64, u32), (u64, u32))> = imp_caps.iter().map(|c| (push(cpu, &c.opaque), push(cpu, &c.blend))).collect();
        // reflection passes: each culled to its own frustum
        if let Some(c) = &capture {
            let reached: Vec<ShadowCaster> = lists
                .probe
                .iter()
                .filter(|o| o.center.distance(c.origin) - o.radius < c.reach)
                .copied()
                .collect();
            rg.probe = push(cpu, &cull_to_view(probe_vp, &reached));
        }
        if do_water_refl {
            rg.refl_water = push(cpu, &cull_to_view(water_vp, &lists.reflection));
        }
        if do_water_air {
            rg.water_air = push(cpu, &cull_to_view(air_vp, &lists.reflection));
            rg.water_air_terrain = push(cpu, &cull_cmds_to_view(air_vp, &lists.reflection_terrain));
            rg.water_air_terrain_pbr = push(cpu, &cull_cmds_to_view(air_vp, &lists.reflection_terrain_pbr));
        }
        if mirror.is_some() {
            rg.refl_mirror = push(cpu, &cull_to_view(mirror_vp, &lists.reflection));
            let [rigged, rest] = mirror_blend_order(mirror_vp, mirror_eye, &lists.reflection_blend, lists.reflection_blend_rigged);
            rg.refl_mirror_blend = [push(cpu, &rigged), push(cpu, &rest)];
        }
        // terrain of the reflection passes, each culled to its own frustum
        if capture.is_some() {
            rg.refl_terrain_probe = push(cpu, &cull_cmds_to_view(probe_vp, &lists.reflection_terrain));
            rg.refl_terrain_pbr_probe = push(cpu, &cull_cmds_to_view(probe_vp, &lists.reflection_terrain_pbr));
        }
        if do_water_refl {
            rg.refl_terrain_water = push(cpu, &cull_cmds_to_view(water_vp, &lists.reflection_terrain));
            rg.refl_terrain_pbr_water = push(cpu, &cull_cmds_to_view(water_vp, &lists.reflection_terrain_pbr));
        }
        if mirror.is_some() {
            rg.refl_terrain_mirror = push(cpu, &cull_cmds_to_view(mirror_vp, &lists.reflection_terrain));
            rg.refl_terrain_pbr_mirror = push(cpu, &cull_cmds_to_view(mirror_vp, &lists.reflection_terrain_pbr));
        }
        for i in 0..CASCADES {
            rg.shadow[i] = push(cpu, &shadow_lists[i]);
            rg.shadow_alpha[i] = push(cpu, &shadow_alpha_lists[i]);
            rg.shadow_terrain[i] = push(cpu, &shadow_terrain_lists[i]);
        }
        if let Some(vp) = &probe_shadow_now {
            let inside = |c: &&ShadowCaster| crate::gpu_cull::in_cascade(vp, c.center, c.radius);
            let casters: Vec<DrawCmd> = lists.shadow_casters.iter().filter(inside).map(|c| c.cmd).collect();
            let terrain: Vec<DrawCmd> = lists.terrain_shadow_casters.iter().filter(inside).map(|c| c.cmd).collect();
            rg.probe_shadow = push(cpu, &casters);
            rg.probe_shadow_terrain = push(cpu, &terrain);
        }
        for (range, list) in rg.spot.iter_mut().zip(&spot_lists) {
            *range = push(cpu, list);
        }
        for (range, list) in rg.spot_terrain.iter_mut().zip(&spot_terrain_lists) {
            *range = push(cpu, list);
        }
        // after every CPU-built list: main view, HUD, debug, selection,
        // preview, shadows and probes
        if cpu_clamped.get() > 0 {
            static ONCE: std::sync::Once = std::sync::Once::new();
            let n = cpu_clamped.get();
            ONCE.call_once(|| log::warn!("indirect draws: {n} CPU-built draws had an index range past the index buffer and were skipped"));
        }
        let needed = (self.indirect_cpu.len() * std::mem::size_of::<DrawIndexedIndirect>()) as u64;
        if needed > self.indirect.size() {
            let mut size = self.indirect.size();
            while size < needed {
                size *= 2;
            }
            self.indirect = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("indirect"),
                size,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
        }
        if needed > 0 {
            self.queue.write_buffer(&self.indirect, 0, bytemuck::cast_slice(&self.indirect_cpu));
        }
        for d in &self.indirect_cpu[..main_count] {
            stats.triangles += d.index_count as u64 / 3;
        }
        stats.draws = lists.total() as u32;
        if !lists.water.is_empty() {
            stats.draws += lists.water.len() as u32;
            stats.triangles += lists.water.iter().map(|d| d.index_count as u64 / 3).sum::<u64>();
        }
        let cpu_casters: [u32; CASCADES] =
            std::array::from_fn(|i| (shadow_lists[i].len() + shadow_alpha_lists[i].len() + shadow_terrain_lists[i].len()) as u32);
        stats.shadow_draws = cpu_casters.iter().sum();
        stats.shadow.draws = cpu_casters;
        stats.shadow.cpu_draws = cpu_casters;
        stats.blend_triangles = lists
            .blend
            .iter()
            .chain(&lists.blend_under_water)
            .map(|c| c.index_count as u64 / 3)
            .sum();
        stats.lights = f.lights.len().min(MAX_LIGHTS) as u32;
        stats.probes = if f.probes.enabled { f.probes.probes.len() as u32 } else { 0 };
        stats.blend_early_discard = match BlendDiscard::from_env() {
            BlendDiscard::Early => true,
            BlendDiscard::Late => false,
            BlendDiscard::Alternate => !f.blend_late_discard,
        };
        stats.particles = n_particles;
        stats.occluded = occl.then_some(self.occlusion.last_hidden);
        if gpu.is_some() {
            // the GPU bins, read back a frame or two late
            let c = self.cull.last;
            stats.draws += c.main_draws() + c.bins[BIN_WATER_EXCLUSION];
            stats.shadow_draws += c.shadow_draws();
            for (k, draws) in stats.shadow.draws.iter_mut().enumerate() {
                *draws += c.cascade_draws(k);
            }
            stats.shadow.triangles = c.shadow_triangles;
            stats.shadow.rigged_draws = c.shadow_rigged;
            stats.shadow.rigged_triangles = c.shadow_rigged_triangles;
            stats.triangles += c.triangles as u64;
            stats.occluded = occl.then_some(self.occlusion.last_hidden + c.hidden);
            stats.visible_objects = Some(c.visible_objects);
            stats.gpu_cull = true;
        }

        let mut water_settings = self.settings.water_effects;
        water_settings.enabled &= !f.hide_water;
        water_settings.particle_budget = water_settings.particle_budget.saturating_sub(n_particles);
        if self.water_effects.prepare(
            &self.device,
            &self.queue,
            water_settings,
            f.time,
            f.camera_pos.truncate(),
            &lists.water_ground,
            &lists.water_events,
            &lists.water_contacts,
        ) {
            self.rebuild_bind_groups_checked("TAA history after a water effects change");
        }
        stats.particles += self.water_effects.particles;
        prof.mark("lists");
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        if self.motion_cut && self.motion_now {
            self.motion_history.encode(&self.device, &mut encoder, &scene);
        }
        if let Some(old) = old_impostor_atlas {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &old,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &self.impostors.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                old.size(),
            );
        }

        let timer_slot = self.timer.as_mut().and_then(|t| t.slot());
        if let (Some(t), Some(slot)) = (&self.timer, timer_slot) {
            t.slot_pixels[slot].set(u64::from(world_size.0) * u64::from(world_size.1));
            let rounds = match (self.rt_now && !rt_still, &self.rt, &self.targets.rt) {
                (true, Some(rt), Some(targets)) => rt.still_rounds(targets) - 1,
                _ => 0,
            };
            t.slot_rounds[slot].set(rounds);
            t.slot_traced[slot].set(self.rt_now);
        }
        let mut first_pass = true;
        let mut take_first = || {
            let first = first_pass && timer_slot.is_some();
            first_pass = false;
            first
        };
        // ---- GPU draw lists: every face against every view of the frame
        let gpu_on = gpu.is_some();
        if gpu_on {
            let ts = if take_first() {
                self.timer.as_ref().map(|t| wgpu::ComputePassTimestampWrites {
                    query_set: &t.query_set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                })
            } else {
                None
            };
            self.cull.encode(
                &self.device,
                &mut encoder,
                &crate::gpu_cull::CullInputs {
                    faces: &scene.faces,
                    objects: &scene.objects,
                    palettes: &scene.palettes,
                    skin_binds: &scene.skin_binds,
                    boxes: &scene.joint_boxes,
                },
                self.occlusion.visibility(),
                ts,
            );
        }

        let bind_mesh = |pass: &mut wgpu::RenderPass, frame_bg: &wgpu::BindGroup| {
            pass.set_bind_group(0, frame_bg, &[]);
            pass.set_bind_group(1, &self.records_bind_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_vertex_buffer(0, scene.vertices.slice(..));
            pass.set_vertex_buffer(1, scene.skin.slice(..));
            pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
        };
        // draw commands recorded (AURORA_PROFILE)
        let calls = std::cell::Cell::new(0u32);
        let draw = |pass: &mut wgpu::RenderPass, pipe: &wgpu::RenderPipeline, r: (u64, u32)| {
            if r.1 > 0 {
                calls.set(calls.get() + 1);
                pass.set_pipeline(pipe);
                pass.multi_draw_indexed_indirect(&self.indirect, r.0, r.1);
            }
        };
        let draw_selection_wire =
            |pass: &mut wgpu::RenderPass, pipes: &SelectionWirePipelines, child: (u64, u32), root: (u64, u32), size| {
                if child.1 == 0 && root.1 == 0 {
                    return;
                }
                // Native lines cover fewer fragments through walls. With scene
                // depth, use the same filled triangle samples as the wall itself.
                let [native, barycentric] = pipes;
                let (preferred, fallback) = if lists.selection_occlusion {
                    (barycentric, native)
                } else {
                    (native, barycentric)
                };
                let Some([child_pipe, root_pipe]) = preferred.as_ref().or(fallback.as_ref()) else {
                    return;
                };
                if !lists.selection_occlusion {
                    crate::selection::selection_viewport(pass, size, false);
                }
                draw(pass, child_pipe, child);
                draw(pass, root_pipe, root);
                if !lists.selection_occlusion {
                    crate::selection::selection_viewport(pass, size, true);
                }
            };
        let draw_sided_list = |pass: &mut wgpu::RenderPass, pipes: &SidedPipelines, r: (u64, u32), first: u32, sided: &[bool]| {
            let stride = std::mem::size_of::<DrawIndexedIndirect>() as u64;
            for (run, double_sided) in blend_runs(sided, first..first + r.1) {
                draw(
                    pass,
                    &pipes[usize::from(double_sided)],
                    (r.0 + u64::from(run.start - first) * stride, run.end - run.start),
                );
            }
        };
        let draw_sided = |pass: &mut wgpu::RenderPass, pipes: &SidedPipelines, r, first| {
            draw_sided_list(pass, pipes, r, first, &lists.blend_double_sided);
        };
        let draw_under = |pass: &mut wgpu::RenderPass, pipes: &SidedPipelines, r| {
            draw_sided_list(pass, pipes, r, 0, &lists.blend_under_double_sided);
        };
        let draw_from = |pass: &mut wgpu::RenderPass, pipe: &wgpu::RenderPipeline, buf: &wgpu::Buffer, r: (u64, u32)| {
            if r.1 > 0 {
                calls.set(calls.get() + 1);
                pass.set_pipeline(pipe);
                pass.multi_draw_indexed_indirect(buf, r.0, r.1);
            }
        };
        // a GPU bin (argument `region`, count of `bin`); nothing on the CPU lists
        let cull = &self.cull;
        let draw_bin = |pass: &mut wgpu::RenderPass, pipe: Option<&wgpu::RenderPipeline>, region: usize, bin: usize| {
            if gpu_on {
                calls.set(calls.get() + 1);
                if let Some(pipe) = pipe {
                    pass.set_pipeline(pipe);
                }
                pass.multi_draw_indexed_indirect_count(
                    cull.args(),
                    cull.region_offset(region),
                    cull.counts(),
                    GpuCull::count_offset(bin),
                    cull.cap(),
                );
            }
        };

        // ---- faces drawn under a clicked pixel: opaque and masked, then
        // blended ones in front of them (only in the frame of a click)
        let draw_pick = |encoder: &mut wgpu::CommandEncoder, mode: crate::DrawnMode| {
            let mode = mode.alpha_mode();
            let blend_pick = match mode {
                crate::DrawnMode::Visible => &self.pipelines.pick_visible,
                crate::DrawnMode::LeftVisible => &self.pipelines.pick_left_visible,
                crate::DrawnMode::Left => &self.pipelines.pick_left,
                _ => &self.pipelines.pick,
            };
            let left = matches!(mode, crate::DrawnMode::Left | crate::DrawnMode::LeftVisible);
            let mask_interaction = mode == crate::DrawnMode::Left;
            let (solid_pick, solid_pick_2s) = if left {
                (&self.pipelines.pick_left, &self.pipelines.pick_left_2s)
            } else {
                (&self.pipelines.pick, &self.pipelines.pick_2s)
            };
            let layers: [&[(&wgpu::RenderPipeline, (u64, u32), Option<usize>)]; 2] = [
                &[
                    (&self.pipelines.pick_terrain, rg.terrain, None),
                    (&self.pipelines.pick_terrain, rg.terrain_pbr, None),
                    (&self.pipelines.pick_terrain_mask, rg.terrain_mask, None),
                    (solid_pick, rg.opaque, Some(0)),
                    (solid_pick_2s, rg.opaque_2s, Some(1)),
                    (solid_pick, rg.mask, Some(2)),
                    (solid_pick_2s, rg.mask_2s, Some(3)),
                ],
                &[
                    (blend_pick, rg.blend, None),
                    // under the water too: found by a click from above
                    (blend_pick, rg.blend_under, None),
                    // LLToolPie's transparent pick reaches Mask cutouts too.
                    // Keep the visible opaque answer underneath, so a passive
                    // mask cannot hide a posed attachment's actionable face.
                    // HUDs and camera/menu queries do not enter these ranges.
                    (
                        &self.pipelines.pick_mask,
                        if mask_interaction { rg.mask } else { (0, 0) },
                        mask_interaction.then_some(2),
                    ),
                    (
                        &self.pipelines.pick_mask_2s,
                        if mask_interaction { rg.mask_2s } else { (0, 0) },
                        mask_interaction.then_some(3),
                    ),
                    // LLViewerWindow::pickAsync / pickImmediate: debug alpha
                    // makes transparent surfaces pickable. Reuse the actual
                    // overlay lists, including hidden faces and only the
                    // rigged geometry enabled for display, with their full
                    // two-sided triangles instead of their texture cutouts.
                    (&self.pipelines.pick_overlay, rg.debug_red, None),
                    (&self.pipelines.pick_overlay, rg.debug_blue, None),
                ],
            ];
            for (k, draws) in layers.iter().enumerate() {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("drawn pick"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.drawn_pick.views[k],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.drawn_pick.depth,
                        depth_ops: Some(wgpu::Operations {
                            // the blended faces behind the opaque ones stay hidden
                            load: if k == 0 { wgpu::LoadOp::Clear(0.0) } else { wgpu::LoadOp::Load },
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.refl[6]);
                for (pipe, range, bin) in draws.iter() {
                    draw(&mut pass, pipe, *range);
                    if let Some(b) = bin {
                        draw_bin(&mut pass, Some(pipe), *b, *b);
                    }
                }
            }
            self.drawn_pick.encode_copy(encoder);
        };
        // Hi-Z zeros draws hidden behind opaque walls, including ignored
        // ones. Only a press through such a volume needs the original lists.
        if let Some((_, _, mode)) = drawn_px
            && mode.through_ignored()
        {
            draw_pick(&mut encoder, mode);
        }
        prof.mark("setup");
        // GPU timestamps between and inside passes (time by kind of element)
        let marks = self
            .timer
            .as_ref()
            .filter(|t| t.marks && timer_slot.is_some())
            .map(|t| &t.query_set);
        let mark = |encoder: &mut wgpu::CommandEncoder, i: u32| {
            if let Some(q) = marks {
                encoder.write_timestamp(q, i);
            }
        };
        let pass_mark = |pass: &mut wgpu::RenderPass, i: u32| {
            if let Some(q) = marks {
                pass.write_timestamp(q, i);
            }
        };
        // ---- shadows
        mark(&mut encoder, MARK_SHADOW_BEGIN);
        if !f.shadows {
            mark(&mut encoder, MARK_SHADOW_C0_END);
            mark(&mut encoder, MARK_SHADOW_C1_END);
        }
        let shelter = self.rain_shelter(f);
        let shelter_only = !f.shadows && shelter;
        // shadows off: the shelter map alone, kept while it still holds this
        // square (snapped to the metre) and what stands in it, not every
        // frame (review of #2410: the users who turned the shadows off for
        // speed paid for a full pass while the ground was wet)
        let shelter_kept = shelter_only
            && self
                .shelter_drawn
                .is_some_and(|(m, at)| m == self.shelter_matrix() && at.elapsed() < SHELTER_REFRESH);
        if f.shadows || !shelter {
            self.shelter_drawn = None;
        } else if shelter_only && !shelter_kept {
            self.shelter_drawn = Some((self.shelter_matrix(), Instant::now()));
        }
        let shelter_only = shelter_only && !shelter_kept;
        // its draws are this frame's (the fog's walls are drawn with them)
        let shelter_drawn_now = shelter && (f.shadows || shelter_only);
        // MARK_SHELTER_BEGIN / END written (once, in the Spots step)
        let mut shelter_marked = false;
        if f.shadows || shelter_only {
            // What the atlas passes draw, in order: each cascade in its
            // tile, then the projectors' maps. One pass, unless the
            // cascades are merged: the pass then ends after the opaque
            // casters of the first and of the second cascade, whose tile is
            // copied to the scratch map and laid over the next cascade
            // (shadow_merge.rs). The alpha-tested casters come after the
            // copy: every cascade draws its own.
            #[derive(Clone, Copy)]
            enum Step {
                Opaque(usize),
                Alpha(usize),
                Merge(usize),
                Spots,
            }
            use Step::*;
            const ONE_PASS: &[&[Step]] = &[&[Opaque(0), Alpha(0), Opaque(1), Alpha(1), Opaque(2), Alpha(2), Spots]];
            const MERGED: &[&[Step]] = &[
                &[Opaque(0)],
                &[Alpha(0), Opaque(1), Merge(0)],
                &[Alpha(1), Opaque(2), Merge(1), Alpha(2), Spots],
            ];
            let size = self.shadow_size;
            let half = size / 2;
            // (shadows off: the rain's shelter map alone)
            const SHELTER_ONLY: &[&[Step]] = &[&[Spots]];
            let passes = if shelter_only {
                SHELTER_ONLY
            } else if merges.is_some() {
                MERGED
            } else {
                ONE_PASS
            };
            for (i, steps) in passes.iter().enumerate() {
                let ts = if i == 0 && take_first() { ts_begin(&self.timer) } else { None };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow_view,
                        depth_ops: Some(wgpu::Operations {
                            load: if i == 0 { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: ts,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                let cpu_ranges = rg.shadow.iter().chain(&rg.shadow_alpha).chain(&rg.shadow_terrain);
                if gpu_on || cpu_ranges.chain(&rg.spot).chain(&rg.spot_terrain).any(|r| r.1 > 0) {
                    pass.set_bind_group(1, &self.records_bind_group, &[]);
                    pass.set_bind_group(2, &scene.textures, &[]);
                    pass.set_vertex_buffer(0, scene.vertices.slice(..));
                    pass.set_vertex_buffer(1, scene.skin.slice(..));
                    pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
                }
                for step in steps.iter().copied() {
                    match step {
                        Opaque(ci) | Alpha(ci) => {
                            let (x, y) = ((ci as u32 % 2) * size, (ci as u32 / 2) * size);
                            pass.set_viewport(x as f32, y as f32, size as f32, size as f32, 0.0, 1.0);
                            pass.set_scissor_rect(x, y, size, size);
                            pass.set_bind_group(3, &self.shadow_bind_groups[ci], &[]);
                            // depth only, then alpha tested: the depth kept
                            // is the nearest whatever the order
                            let (pipe, (off, count), bin) = match step {
                                Opaque(_) => (&self.pipelines.shadow_depth, rg.shadow[ci], BIN_SHADOW + ci),
                                _ => (&self.pipelines.shadow, rg.shadow_alpha[ci], BIN_SHADOW_ALPHA + ci),
                            };
                            if count > 0 || gpu_on {
                                pass.set_pipeline(pipe);
                                if count > 0 {
                                    pass.multi_draw_indexed_indirect(&self.indirect, off, count);
                                    calls.set(calls.get() + 1);
                                }
                                draw_bin(&mut pass, None, bin, bin);
                            }
                            if let Alpha(_) = step {
                                draw(&mut pass, &self.pipelines.shadow_terrain, rg.shadow_terrain[ci]);
                            }
                            match step {
                                Alpha(0) => pass_mark(&mut pass, MARK_SHADOW_C0_END),
                                Alpha(1) => pass_mark(&mut pass, MARK_SHADOW_C1_END),
                                _ => {}
                            }
                        }
                        Merge(k) => {
                            if let Some(merges) = &merges {
                                self.shadow_merge.merge(&mut pass, k, &merges[k], size);
                            }
                        }
                        Spots => {
                            // projector shadow maps: the halves of the top
                            // row of the atlas's fourth tile, every caster
                            // with the alpha test
                            let mut shelter_ended = false;
                            for (k, vp) in spot_vp.iter().enumerate() {
                                if vp.is_none() {
                                    continue;
                                }
                                // the shelter map: timed from its own start
                                // to the next map's (the maps after it are
                                // the shadows' again)
                                if shelter_marked && !shelter_ended {
                                    pass_mark(&mut pass, MARK_SHELTER_END);
                                    shelter_ended = true;
                                }
                                if shelter && k == self.shelter_slot {
                                    pass_mark(&mut pass, MARK_SHELTER_BEGIN);
                                    shelter_marked = true;
                                }
                                let (x, y) = crate::projector_shadows::map_origin(size, k);
                                pass.set_viewport(x as f32, y as f32, half as f32, half as f32, 0.0, 1.0);
                                pass.set_scissor_rect(x, y, half, half);
                                pass.set_bind_group(3, &self.shadow_bind_groups[CASCADES + k], &[]);
                                let (objects, terrain) = if shelter && k == self.shelter_slot {
                                    (&self.pipelines.shelter, &self.pipelines.shelter_terrain)
                                } else {
                                    (&self.pipelines.shadow, &self.pipelines.shadow_terrain)
                                };
                                draw(&mut pass, terrain, rg.spot_terrain[k]);
                                let (off, count) = rg.spot[k];
                                if count == 0 && !gpu_on {
                                    continue;
                                }
                                pass.set_pipeline(objects);
                                if count > 0 {
                                    pass.multi_draw_indexed_indirect(&self.indirect, off, count);
                                    calls.set(calls.get() + 1);
                                }
                                draw_bin(&mut pass, None, BIN_SPOT + k, BIN_SPOT + k);
                            }
                            if !shelter_marked {
                                pass_mark(&mut pass, MARK_SHELTER_BEGIN);
                                shelter_marked = true;
                            }
                            if !shelter_ended {
                                pass_mark(&mut pass, MARK_SHELTER_END);
                            }
                        }
                    }
                }
                drop(pass);
                // the tile whose opaque casters were just drawn, for the next cascade
                if let Some(merges) = &merges
                    && i + 1 < passes.len()
                {
                    self.shadow_merge.extract(&mut encoder, i, &merges[i]);
                }
            }
        }

        if !shelter_marked {
            mark(&mut encoder, MARK_SHELTER_BEGIN);
            mark(&mut encoder, MARK_SHELTER_END);
        }
        prof.mark("shadows");
        mark(&mut encoder, MARK_SHADOWS_END);
        let (pre_opaque, pre_opaque_2s) = if draw_lists.portal_clipping {
            (&self.pipelines.pre_portal, &self.pipelines.pre_portal_2s)
        } else {
            (&self.pipelines.pre_opaque, &self.pipelines.pre_opaque_2s)
        };
        // the mesh normals and the motion, drawn beside the depth when GTAO
        // or TAA reads them; without them the passes keep no colour target
        let normals = motion_view(
            self.motion_now,
            &self.targets,
            self.taa.as_ref(),
            self.prepass_motion.as_ref().map(|(_, v)| v),
        );
        let normal_target = |load| {
            normals.map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
        };
        let pre_pipes: [&wgpu::RenderPipeline; MAIN_BINS] = if normals.is_some() {
            let mut pipes = self.pipelines.pre_normal.each_ref();
            if draw_lists.portal_clipping {
                pipes[..2].copy_from_slice(&self.pipelines.pre_normal_portal.each_ref());
            }
            pipes
        } else {
            [pre_opaque, pre_opaque_2s, &self.pipelines.pre_mask, &self.pipelines.pre_mask_2s]
        };
        // ---- depth prepass (single sample); with occlusion, phase 1 draws
        // what was visible last frame
        if occl {
            self.occlusion.encode_prepare(&self.device, &mut encoder, &self.indirect);
        }
        {
            let ts = if take_first() { ts_begin(&self.timer) } else { None };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth prepass"),
                color_attachments: normal_target(wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)).as_slice(),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.depth_ss,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: ts,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.a);
            let terrain_pipe = if normals.is_some() {
                &self.pipelines.pre_terrain_normal
            } else {
                &self.pipelines.pre_terrain
            };
            draw(&mut pass, pre_pipes[0], rg.terrain);
            draw(&mut pass, pre_pipes[0], rg.terrain_pbr);
            draw(&mut pass, terrain_pipe, rg.terrain_mask);
            let pre = if occl { &self.occlusion.pre1 } else { &self.indirect };
            draw_from(&mut pass, pre_pipes[0], pre, rg.opaque);
            draw_from(&mut pass, pre_pipes[1], pre, rg.opaque_2s);
            draw_from(&mut pass, pre_pipes[2], pre, rg.mask);
            draw_from(&mut pass, pre_pipes[3], pre, rg.mask_2s);
            for (b, pipe) in pre_pipes.iter().enumerate() {
                if occl {
                    draw_bin(&mut pass, Some(pipe), REGION_PRE1 + b, COUNT_PRE1 + b);
                } else {
                    draw_bin(&mut pass, Some(pipe), b, b);
                }
            }
        }
        // ---- occlusion: Hi-Z of phase 1, test of every draw, then phase 2
        // adds the draws visible now that phase 1 did not draw
        if occl {
            self.occlusion.encode_cull(&self.device, &mut encoder, &self.indirect);
            if let (true, Some(hiz)) = (gpu_on, self.occlusion.hiz_view()) {
                cull.encode_occlusion(
                    &self.device,
                    &mut encoder,
                    &scene.faces,
                    &scene.objects,
                    self.occlusion.visibility(),
                    self.occlusion.params(),
                    hiz,
                );
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth prepass 2"),
                color_attachments: normal_target(wgpu::LoadOp::Load).as_slice(),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.depth_ss,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.a);
            let pre = &self.occlusion.pre2;
            draw_from(&mut pass, pre_pipes[0], pre, rg.opaque);
            draw_from(&mut pass, pre_pipes[1], pre, rg.opaque_2s);
            draw_from(&mut pass, pre_pipes[2], pre, rg.mask);
            draw_from(&mut pass, pre_pipes[3], pre, rg.mask_2s);
            for (b, pipe) in pre_pipes.iter().enumerate() {
                draw_bin(&mut pass, Some(pipe), REGION_PRE2 + b, COUNT_PRE2 + b);
            }
        }
        if gpu_on {
            cull.copy_counts(&mut encoder);
        }

        prof.mark("prepass");
        mark(&mut encoder, MARK_DEPTH_END);
        // ---- occlusion depth: the prepass and the blended faces opaque to
        // the eye (fs_depth_occlusion). The many heads, bodies and hair
        // whose faces are blended though they look opaque then take the
        // occlusion like the opaque faces beside them, instead of what lies
        // behind them (#556) or none (#882: one half of a head darker)
        // (with those under the water, drawn before it: unclipped here, a
        // face in both lists writes the same depth twice)
        let n_blend = rg.blend.1 + rg.blend_under.1;
        let blend_in_ao_depth = self.blend_ao_depth && n_blend > 0 && self.targets.ao_depth.is_some() && self.targets.ao_depth_blend;
        // Ray Reconstruction's motion, the prepass's, before the passes
        // below draw the blended faces into it (`RrInputs`), with no
        // motion of their own where the impostor cards are nearer (they
        // have no prepass): the cards' depth moves those pixels
        if let (Some(rr), Some(motion)) = (&self.targets.rr_inputs, normals) {
            encoder.copy_texture_to_texture(motion.texture().as_image_copy(), rr.motion.0.as_image_copy(), rr.motion.0.size());
            if let (true, Some(still)) = (n_sprites > 0, &self.impostors.sprite_still) {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("dlss rr impostor cards"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &rr.motion.1,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    // the prepass's depth, tested, not written
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.targets.depth_ss,
                        depth_ops: None,
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(still);
                pass.set_bind_group(3, &self.impostors.bind_group, &[]);
                pass.set_vertex_buffer(0, self.impostors.sprites.slice(..));
                pass.draw(0..6, 0..n_sprites as u32);
            }
        }
        if let Some((tex, view)) = &self.targets.ao_depth {
            encoder.copy_texture_to_texture(
                self.targets.depth_ss_tex.as_image_copy(),
                tex.as_image_copy(),
                self.targets.depth_ss_tex.size(),
            );
            if blend_in_ao_depth {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("occlusion depth"),
                    color_attachments: normal_target(wgpu::LoadOp::Load).as_slice(),
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                // With AO, FSR or contact shadows, keep the solid texels
                // apart for fading layers below. RT alone only needs the
                // nearest receiver opaque to the eye (alpha >= 0.88).
                let (group, pipeline) = match (self.targets.solid_depth.is_some(), normals.is_some()) {
                    (true, true) => (&self.groups.a, &self.pipelines.pre_solid_normal),
                    (true, false) => (&self.groups.a, &self.pipelines.pre_solid),
                    (false, true) => (&self.groups.a, &self.pipelines.pre_contact_normal),
                    (false, false) => (&self.groups.blend, &self.pipelines.pre_contact),
                };
                bind_mesh(&mut pass, group);
                draw_sided(&mut pass, pipeline, rg.blend, 0);
                draw_under(&mut pass, pipeline, rg.blend_under);
            }
            if let (true, Some((solid_tex, _))) = (blend_in_ao_depth, &self.targets.solid_depth) {
                encoder.copy_texture_to_texture(tex.as_image_copy(), solid_tex.as_image_copy(), tex.size());
                // then those opaque to the eye, with their normals
                if normals.is_some() {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("occlusion depth, fading texels"),
                        color_attachments: normal_target(wgpu::LoadOp::Load).as_slice(),
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    bind_mesh(&mut pass, &self.groups.a);
                    draw_sided(&mut pass, &self.pipelines.pre_contact_normal, rg.blend, 0);
                    draw_under(&mut pass, &self.pipelines.pre_contact_normal, rg.blend_under);
                }
                // and the fainter ones that rise out of a solid surface,
                // which they read (object.wgsl `risen_depth`): the depth
                // alone, the surface keeps its normal (without normals,
                // those opaque to the eye are drawn here too)
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("occlusion depth, rising texels"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.blend);
                draw_sided(&mut pass, &self.pipelines.pre_contact, rg.blend, 0);
                draw_under(&mut pass, &self.pipelines.pre_contact, rg.blend_under);
            }
        }
        // ---- SSAO
        if let (true, Some(t)) = (self.targets.gtao_shown, &self.targets.gtao) {
            self.gtao.encode(&mut encoder, t, indirect_now);
            if f.photo_context == crate::types::PhotoContext::Record {
                self.gtao.record_context(&self.device, &mut encoder, t);
            }
        } else if let (Some((raw, blurred, _, _)), Some((bg_ssao, bg_blur))) = (&self.targets.ao, &self.ssao_groups) {
            for (view, pipe, bg, label) in [
                (raw, &self.ssao.ssao, bg_ssao, "ssao"),
                (blurred, &self.ssao.blur, bg_blur, "ssao blur"),
            ] {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        prof.mark("ssao");
        mark(&mut encoder, MARK_SSAO_END);
        // ---- contact shadows: what casts them beyond the prepass (the
        // blended faces opaque enough, the impostor cards) is drawn into a
        // copy of its depth, which the pass then reads; the occlusion's
        // depth already holds those blended faces
        if let (true, Some(t)) = (self.contact_now, &self.targets.contact) {
            let more = contact_blend && (n_blend > 0 || n_sprites > 0);
            if more {
                let source = match &self.targets.ao_depth {
                    Some((tex, _)) if blend_in_ao_depth => tex,
                    _ => &self.targets.depth_ss_tex,
                };
                encoder.copy_texture_to_texture(
                    source.as_image_copy(),
                    t.depth_texture().as_image_copy(),
                    self.targets.depth_ss_tex.size(),
                );
                // without the occlusion's depth, the solid depth is made
                // here: the prepass and the blended texels solid to the eye
                if let (false, true, Some((solid_tex, solid_view))) = (blend_in_ao_depth, n_blend > 0, &self.targets.solid_depth) {
                    encoder.copy_texture_to_texture(
                        self.targets.depth_ss_tex.as_image_copy(),
                        solid_tex.as_image_copy(),
                        self.targets.depth_ss_tex.size(),
                    );
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("solid depth"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: solid_view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    bind_mesh(&mut pass, &self.groups.a);
                    draw_sided(&mut pass, &self.pipelines.pre_solid, rg.blend, 0);
                    draw_under(&mut pass, &self.pipelines.pre_solid, rg.blend_under);
                }
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("contact shadows depth"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: t.depth_view(),
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                // (with the solid depth, which the blended texels read)
                bind_mesh(&mut pass, &self.groups.blend);
                if !blend_in_ao_depth {
                    draw_sided(&mut pass, &self.pipelines.pre_contact, rg.blend, 0);
                    draw_under(&mut pass, &self.pipelines.pre_contact, rg.blend_under);
                }
                if n_sprites > 0 {
                    pass.set_pipeline(&self.impostors.sprite_depth);
                    pass.set_bind_group(3, &self.impostors.bind_group, &[]);
                    pass.set_vertex_buffer(0, self.impostors.sprites.slice(..));
                    pass.draw(0..6, 0..n_sprites as u32);
                }
            }
            self.contact.encode(&mut encoder, t, more);
        }
        mark(&mut encoder, MARK_TRACE_BEGIN);
        // Ray Reconstruction denoises the traced passes itself
        let rr_on = self
            .taa
            .as_ref()
            .and_then(|taa| taa.dlss.as_ref())
            .is_some_and(|(dlss, _)| dlss.rr_on());
        // (the window's: an external renderer, the second camera's or an
        // eye of VR, may draw DLSS super resolution but traces nothing
        // (`rt_shadows::traced`), so it never draws Ray Reconstruction nor
        // reads the raw traced passes, and its frames would undo the
        // window's between them)
        if !self.external {
            crate::rt_shadows::set_raw(rr_on);
        }

        // Trace at the same front surface that will read the sun and lamp
        // masks. Using the opaque-only prepass projects the box's shadow
        // onto a head in front of it. In the AO diagnostic modes the
        // contact pass can still have drawn its own solid depth.
        let rt_blend_depth = if rt_blend_receiver {
            self.targets.ao_depth.as_ref()
        } else if contact_blend {
            self.targets.solid_depth.as_ref()
        } else {
            None
        };
        let rt_mask_depth = rt_blend_depth
            .filter(|_| n_blend > 0)
            .map_or(&self.targets.depth_ss, |(_, view)| view);
        let layer = self
            .targets
            .rt
            .as_ref()
            .map(|t| &t.layer)
            .filter(|_| self.rt_now && blend_in_ao_depth && (rt_blend_receiver || rt_gi_now));
        if let Some(g) = layer {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("translucent lighting receivers"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &g.surface,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &g.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.a);
            draw_sided(&mut pass, &self.pipelines.pre_sky_layer, rg.blend, 0);
            draw_under(&mut pass, &self.pipelines.pre_sky_layer, rg.blend_under);
        }
        if let (true, Some(rt), Some(t), Some(faces)) = (self.rt_now, &mut self.rt, &self.targets.rt, &rt_faces) {
            let contact = match (self.contact_now, &self.targets.contact) {
                (true, Some(c)) => &c.result,
                _ => &self.dummies.black,
            };
            rt.encode(&self.device, &self.queue, &mut encoder, t, rt_mask_depth, contact, &scene, faces);
            // A photo (a tile of one, a 360° face, an offline film's frame)
            // has no frame before it: its passes run their rounds over its
            // view (rt_shadows.rs `STILL_ROUNDS`). The small frame that
            // records a tiled photo's context is read for its depth alone.
            let rounds = match rt_still {
                false => 1,
                true if f.photo_context == crate::types::PhotoContext::Record => 1,
                true => rt.still_rounds(t),
            };
            if !rt_still && !rt_gi_now {
                rt.release_screen();
            }
            // moved surfaces keep their history through the prepass's motion
            let rt_motion_drawn = motion_view(
                self.motion_now,
                &self.targets,
                self.taa.as_ref(),
                self.prepass_motion.as_ref().map(|(_, v)| v),
            );
            // (the sun's soft shadow too, whether the lights are traced or not)
            let light = crate::rt_shadows::TraceLight {
                light_sets: traced_light_sets,
                clip_from_world: rt_clip_from_world,
                unjittered: unjittered_vp,
                camera: fu_camera,
                jitter: clip_jitter,
                sun_dir: f.sun_dir,
                sun_up: traced_light_up(f.sun_dir),
                sun_color: fu_sun_color,
                sky_zenith: fu_sky[0],
                sky_horizon: fu_sky[1],
                ground_color: fu_sky[2],
                pbr_occlusion: pbr_occlusion_now(),
                sky_rows: fu_sky_rows,
                indirect_strength: crate::gtao::intensity_override().unwrap_or(self.settings.screen_indirect_intensity),
            };
            for n in 0..rounds {
                let round = if rt_still {
                    crate::rt_shadows::Round::Still(n)
                } else {
                    crate::rt_shadows::Round::Live
                };
                if n > 0 {
                    rt.retrace(&self.device, &self.queue, &mut encoder, t, rt_mask_depth, contact, &scene, round);
                }
                rt.encode_lights(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    t,
                    &light,
                    &f.lights,
                    rt_mask_depth,
                    layer.is_some() && rt_blend_receiver,
                    if self.targets.ao.is_some() && !self.targets.gtao_shown {
                        self.settings.ssao
                    } else {
                        0
                    },
                    rt_motion_drawn,
                    &self.dummies.black,
                    &scene,
                    round,
                    self.settings.rt_tuning,
                );
                if rt_gi_now {
                    // The matte part of a blended face receives the bounce
                    // at its own depth. The scene copy used to light a hit
                    // is taken before those faces are drawn.
                    let receiver = self.targets.ao_depth.as_ref().filter(|_| blend_in_ao_depth);
                    rt.encode_gi(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        t,
                        &light,
                        &f.lights[..f.lights.len().min(MAX_LIGHTS)],
                        crate::gtao::intensity_override().unwrap_or(self.settings.screen_indirect_intensity),
                        crate::rt_shadows::GiReceivers {
                            depth: receiver.map_or(&self.targets.depth_ss, |(_, view)| view),
                            opaque_depth: &self.targets.depth_ss,
                            motion: rt_motion_drawn,
                            layer: layer.map(|g| &g.surface),
                            black: &self.dummies.black,
                        },
                        &self.targets.scene_copy,
                        &scene,
                        round,
                        gi_points,
                    );
                }
            }
            if !rt_still {
                rt.encode_noise(&self.device, &self.queue, &mut encoder, t, &self.dummies.black);
            }
        } else if let Some(faces) = &rt_faces {
            // a frame not traced (its shadows off, the pipelines compiling,
            // no targets): the skeletons its faces build again, `Faces::hand_back`
            faces.hand_back();
        }
        mark(&mut encoder, MARK_CONTACT_END);
        // ---- soft sun shadows: the shadow of each pixel of the prepass (or
        // of the occlusion depth, with the blended faces opaque enough in it)
        if let (true, Some(soft), Some(t)) = (self.soft_now, &self.soft, &self.targets.soft) {
            let photo = self.snapshot_window.is_some() || f.photo_scale > 1.0;
            soft.write(
                &self.queue,
                t,
                &crate::soft_shadows::Frame {
                    cascades,
                    splits,
                    proj: fu.proj,
                    view: fu.view,
                    softness: f.shadow_softness,
                    // the TAA accumulates a new pattern each frame (a photo
                    // keeps one, which its tiles share)
                    phase: if self.taa.is_some() && !photo {
                        (self.frame_index % 16) as u32
                    } else {
                        0
                    },
                    photo,
                    tile: photo_part(f.photo_tile),
                },
            );
            soft.encode(&mut encoder, t, blend_in_ao_depth);
        }
        mark(&mut encoder, MARK_SOFT_END);
        // TAA moves a pixel without motion by the camera, through the
        // occlusion's depth: the impostor cards, drawn in scene pass A, have
        // no prepass, so their depth is drawn here (as for the contact
        // shadows). Before the blended faces' motion below: a blended face
        // behind a card fails the depth test there and leaves the card's
        // pixel without its motion. (Not what was drawn before the cards:
        // a moving prepass surface behind one, or with the occlusion or ray
        // tracing on a blended face from `SCREEN_BLEND_ALPHA`, still gives
        // that pixel its motion)
        if let (Some((_, view)), true, true) = (
            &self.targets.ao_depth,
            n_sprites > 0 && taa_blend_motion(),
            self.taa.as_ref().is_some_and(|t| t.fsr.is_none()),
        ) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("taa impostor cards depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.a);
            pass.set_pipeline(&self.impostors.sprite_depth);
            pass.set_bind_group(3, &self.impostors.bind_group, &[]);
            pass.set_vertex_buffer(0, self.impostors.sprites.slice(..));
            pass.draw(0..6, 0..n_sprites as u32);
        }
        // ---- FSR and TAA: the blended faces drawn over what lies behind
        // them, even faint glass, give their own depth and motion, so they
        // keep their history (the occlusion and the contact shadows have read
        // that depth; GTAO those normals). Without them TAA moved a blended
        // pixel as the surface behind it, and blended hair trailed beside
        // the head while the camera turned (#5681). Under DLSS too: its display
        // depth is FSR's (`encode_depth`), which DOF and the other passes
        // at the display size read; Ray Reconstruction's depth, motion and
        // guides are its own copies, taken before (`RrInputs`)
        if let (pipe, Some((_, view)), true, true) = (
            &self.pipelines.fsr_blend_normal,
            &self.targets.ao_depth,
            normals.is_some() && n_blend > 0,
            self.taa
                .as_ref()
                .is_some_and(|t| if t.fsr.is_some() { fsr_blend_motion() } else { taa_blend_motion() }),
        ) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fsr blended faces motion"),
                color_attachments: normal_target(wgpu::LoadOp::Load).as_slice(),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.a);
            draw_sided(&mut pass, pipe, rg.blend, 0);
            draw_under(&mut pass, pipe, rg.blend_under);
        }
        self.water_effects.encode(&mut encoder);
        // ---- planar reflections
        let refl_passes = [
            (
                do_water_refl,
                self.targets.water_refl.as_ref(),
                &self.groups.refl[0],
                "water reflection",
                rg.refl_water,
                (rg.refl_terrain_water, rg.refl_terrain_pbr_water),
                BIN_REFL_WATER,
                [(0, 0); 2],
            ),
            (
                mirror.is_some(),
                self.targets.mirror.as_ref(),
                &self.groups.refl[1],
                "mirror",
                rg.refl_mirror,
                (rg.refl_terrain_mirror, rg.refl_terrain_pbr_mirror),
                BIN_REFL_MIRROR,
                rg.refl_mirror_blend,
            ),
        ];
        for (enabled, target, bg, label, objects, terrain, bin, blended) in refl_passes {
            let (true, Some(t)) = (enabled, target) else {
                continue;
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(0.0, 0.0, t.width as f32, t.height as f32, 0.0, 1.0);
            bind_mesh(&mut pass, bg);
            pass.set_pipeline(&self.pipelines.refl_sky);
            pass.draw(0..3, 0..1);
            draw(&mut pass, &self.pipelines.refl_terrain, terrain.0);
            draw(&mut pass, &self.pipelines.refl_terrain_pbr, terrain.1);
            draw(&mut pass, &self.pipelines.refl_obj, objects);
            draw_bin(&mut pass, Some(&self.pipelines.refl_obj), bin, bin);
            draw(&mut pass, &self.pipelines.refl_blend_rigged, blended[0]);
            draw(&mut pass, &self.pipelines.refl_blend, blended[1]);
        }

        mark(&mut encoder, MARK_WATER_AIR_BEGIN);
        if let (true, Some(t)) = (do_water_air, &self.targets.water_air) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water exterior"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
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
            pass.set_viewport(0.0, 0.0, t.width as f32, t.height as f32, 0.0, 1.0);
            bind_mesh(&mut pass, &self.groups.refl[7]);
            pass.set_pipeline(&self.pipelines.refl_sky);
            pass.draw(0..3, 0..1);
            draw(&mut pass, &self.pipelines.refl_terrain, rg.water_air_terrain);
            draw(&mut pass, &self.pipelines.refl_terrain_pbr, rg.water_air_terrain_pbr);
            draw(&mut pass, &self.pipelines.refl_obj, rg.water_air);
            draw_bin(&mut pass, Some(&self.pipelines.refl_obj), BIN_REFL_WATER, BIN_REFL_WATER);
        }
        mark(&mut encoder, MARK_WATER_AIR_END);

        // ---- reflection probe: one cube face (LLReflectionMap::update ->
        // cubeSnapshot), then the radiance filtering after the sixth
        if let Some(c) = &capture {
            if probe_shadow_now.is_some() {
                let size = crate::probes::SHADOW_SIZE;
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("probe shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.probe_shadow_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(1, &self.records_bind_group, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.set_vertex_buffer(0, scene.vertices.slice(..));
                pass.set_vertex_buffer(1, scene.skin.slice(..));
                pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.set_viewport(0.0, 0.0, size as f32, size as f32, 0.0, 1.0);
                pass.set_scissor_rect(0, 0, size, size);
                pass.set_bind_group(3, &self.probe_shadow_group, &[]);
                pass.set_pipeline(&self.pipelines.shadow);
                let (off, count) = rg.probe_shadow;
                if count > 0 {
                    pass.multi_draw_indexed_indirect(&self.indirect, off, count);
                    calls.set(calls.get() + 1);
                }
                draw_bin(&mut pass, None, BIN_PROBE_SHADOW, BIN_PROBE_SHADOW);
                draw(&mut pass, &self.pipelines.shadow_terrain, rg.probe_shadow_terrain);
            }
            // the radiance face, then (a sky with a probe ambiance) the same
            // face of the irradiance capture
            let radiance = (
                self.probes.capture_target(c.face),
                &self.probes.depth,
                &self.groups.refl[2],
                "probe capture",
            );
            let irradiance = (
                self.probes.irr_capture_target(c.face),
                &self.probes.irr_depth,
                &self.groups.refl[8],
                "probe irradiance capture",
            );
            for (target, depth, group, label) in std::iter::once(radiance).chain(irr_capture.then_some(irradiance)) {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, group);
                pass.set_pipeline(&self.pipelines.refl_sky);
                pass.draw(0..3, 0..1);
                // the default probe sees sky, terrain and water only
                draw(&mut pass, &self.pipelines.refl_terrain, rg.refl_terrain_probe);
                draw(&mut pass, &self.pipelines.refl_terrain_pbr, rg.refl_terrain_pbr_probe);
                if !c.sky_only {
                    draw(&mut pass, &self.pipelines.refl_obj, rg.probe);
                    draw_bin(&mut pass, Some(&self.pipelines.refl_obj), BIN_PROBE, BIN_PROBE);
                }
            }
            if c.finish {
                self.probes
                    .filter(&mut encoder, c.slot, self.probe_irr_faces == 0x3f, self.settings.hdr);
            }
        }

        prof.mark("reflections");
        mark(&mut encoder, MARK_REFL_END);
        // ---- impostor pictures, copied into their atlas tile
        for (i, (c, (opaque, blend))) in imp_caps.iter().zip(&imp_ranges).enumerate() {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("impostor picture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.impostors.scratch_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.impostors.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.refl[3 + i]);
                draw(&mut pass, &self.impostors.capture_opaque, *opaque);
                draw(&mut pass, &self.impostors.capture_blend, *blend);
            }
            let tile = c.tile % IMPOSTOR_TILES;
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.impostors.scratch,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &self.impostors.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: (tile % IMPOSTOR_TILES_PER_ROW) * IMPOSTOR_TILE,
                        y: (tile / IMPOSTOR_TILES_PER_ROW) * IMPOSTOR_TILE,
                        z: c.tile / IMPOSTOR_TILES,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: IMPOSTOR_TILE,
                    height: IMPOSTOR_TILE,
                    depth_or_array_layers: 1,
                },
            );
        }

        prof.mark("impostors");
        // the frame is recorded into three encoders finished in parallel
        // below (wgpu replays and tracks every command in finish())
        let enc_pre = std::mem::replace(
            &mut encoder,
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame scene"),
            }),
        );
        mark(&mut encoder, MARK_SCENE_BEGIN);
        // Keep water and exclusion depths separate from opaque objects. The
        // same mask removes surface shading and above-water haze through a face.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water exclusion mask"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.water_mask,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.water_interface,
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
            bind_mesh(&mut pass, &self.groups.mask);
            draw(&mut pass, &self.pipelines.water_mask, rg.water);
            draw(&mut pass, &self.pipelines.water_exclusion, rg.water_exclusion);
            draw_bin(
                &mut pass,
                Some(&self.pipelines.water_exclusion),
                BIN_WATER_EXCLUSION,
                BIN_WATER_EXCLUSION,
            );
        }
        mark(&mut encoder, MARK_WATER_INTERFACE_END);
        let prepass_wanted = match msaa_prepass() {
            MsaaPrepass::On => true,
            MsaaPrepass::Off => false,
            MsaaPrepass::Alternate => {
                static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
                !START.get_or_init(Instant::now).elapsed().as_secs().is_multiple_of(3)
            }
        };
        // ---- MSAA: depth prepass of the scene pass's own depth. The scene
        // pass cannot test against the single-sample prepass, and without
        // this one it shades every opaque fragment that reaches it, hidden
        // or not. Terrain and opaque faces only, exactly the draws of the
        // scene pass (same lists, so the depth of each sample is the one
        // the scene pass would have ended with and the image is the same).
        // Alpha-masked faces stay out: their coverage comes from
        // alpha-to-coverage in the scene pass, which a depth-only pass
        // cannot reproduce sample for sample; they are drawn after the
        // opaque faces and were already tested against them.
        let msaa_pre = match (&self.pipelines.pre_msaa, &self.targets.depth_msaa) {
            (Some(variants), Some(depth)) if prepass_wanted => {
                let pipes = &variants[usize::from(draw_lists.portal_clipping)];
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("depth prepass msaa"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: depth,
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
                bind_mesh(&mut pass, &self.groups.a);
                if let Some(terrain) = &self.pipelines.pre_terrain_msaa {
                    draw(&mut pass, terrain, rg.terrain_mask);
                }
                draw(&mut pass, &pipes[0], rg.terrain);
                draw(&mut pass, &pipes[0], rg.terrain_pbr);
                for (b, (pipe, r)) in [(&pipes[0], rg.opaque), (&pipes[1], rg.opaque_2s)].into_iter().enumerate() {
                    draw(&mut pass, pipe, r);
                    draw_bin(&mut pass, Some(pipe), b, b);
                }
                true
            }
            _ => false,
        };
        mark(&mut encoder, MARK_DEPTH_MSAA_END);
        // (the variant asked for: without MSAA the two are the same frame,
        // and their times tell how far apart two equal measures fall)
        if let (Some(t), Some(slot)) = (&self.timer, timer_slot) {
            t.slot_prepass[slot].set(prepass_wanted);
        }
        // ---- the northern lights' sky map (aurora_map.rs), read by the sky
        // (the planar reflections and the probes' captures, drawn before, show
        // last frame's)
        if crate::aurora_map::wanted(f.rain_look.aurora, f.sky.sun_dir)
            && let Some(map) = &mut self.aurora_map
        {
            map.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                f.rain_look.aurora,
                f.rain_look.quality.min(2),
                f.time,
                index,
            );
        }
        mark(&mut encoder, MARK_AURORA_END);
        // ---- volumetric clouds: the weather map when its parameters changed,
        // the noise slice, the trace and the reconstruction (clouds.rs)
        let scene_samples = self.targets.depth_msaa_tex.as_ref().map_or(1, |t| t.sample_count());
        let scene_gbuf = self.targets.gbuf.as_ref().map(|view| view.texture().format());
        let scene_albedo = self.targets.albedo.is_some();
        // (until the noise is made `encode` generates it and allocates
        // nothing; after, it needs the targets made above)
        let clouds_encode = self.clouds_now || self.clouds.as_ref().is_some_and(|c| !c.ready());
        if let (Some(clouds), Some(p), true) = (&mut self.clouds, &cloud_params, clouds_encode) {
            if clouds.weather_stale(p.weather_key) {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("cloud weather"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: clouds.weather_target(),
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
                pass.set_pipeline(&self.pipelines.clouds_weather);
                pass.set_bind_group(0, &self.groups.a, &[]);
                pass.set_bind_group(1, &self.records_bind_group, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.draw(0..3, 0..1);
                drop(pass);
                clouds.weather_drawn(p.weather_key);
            }
            clouds.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                p,
                &self.targets.depth_ss,
                cloud_size,
                still,
            );
            clouds.prepare(&self.device, scene_samples, scene_gbuf, scene_albedo, HDR_FORMAT, DEPTH_FORMAT);
        } else if let Some(clouds) = &mut self.clouds {
            clouds.skipped(still.is_some());
        }
        mark(&mut encoder, MARK_CLOUDS_END);
        mark(&mut encoder, MARK_DEBRIS_BEGIN);
        // ---- Aurora Weather's canopy map (debris.rs): the shelter map's
        // casters again, from above, into its own small target: the leaves
        // fall from the foliage, and every debris through it to the floor
        // under it (with its draws, this frame's)
        if shelter_drawn_now
            && still.is_none()
            && f.debris.is_some()
            && let Some(debris) = &mut self.debris
        {
            let [canopy, floor, depth] = debris.canopy_targets();
            // the canopy: the top of the foliage (its own depth, let go);
            // then the floor: the topmost of the rest and the terrain, its
            // depth kept for the simulation
            for floor_pass in [false, true] {
                let (color, depth_view, store) = if floor_pass {
                    (None, floor, wgpu::StoreOp::Store)
                } else {
                    (Some(canopy), depth, wgpu::StoreOp::Discard)
                };
                let color_attachments = [color.map(|view| wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })];
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(if floor_pass { "debris floor" } else { "debris canopy" }),
                    color_attachments: if floor_pass { &[] } else { &color_attachments },
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(1, &self.records_bind_group, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.set_vertex_buffer(0, scene.vertices.slice(..));
                pass.set_vertex_buffer(1, scene.skin.slice(..));
                pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
                let k = self.shelter_slot;
                pass.set_bind_group(3, &self.shadow_bind_groups[CASCADES + k], &[]);
                if floor_pass {
                    draw(&mut pass, &self.pipelines.shelter_terrain, rg.spot_terrain[k]);
                }
                pass.set_pipeline(if floor_pass {
                    &self.pipelines.canopy_floor
                } else {
                    &self.pipelines.canopy
                });
                let (off, count) = rg.spot[k];
                if count > 0 {
                    pass.multi_draw_indexed_indirect(&self.indirect, off, count);
                    calls.set(calls.get() + 1);
                }
                draw_bin(&mut pass, None, BIN_SPOT + k, BIN_SPOT + k);
            }
        }
        // ---- Aurora Weather's debris (debris.rs): after the shadows (the
        // shelter map it lands on), before the scene that draws it
        // (not between a photo's tiles: the particles would move across
        // their seams)
        if let (Some(look), Some(debris)) = (
            f.debris.filter(|_| !f.cutout && debris_shelter && still.is_none()),
            &mut self.debris,
        ) {
            debris.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                &self.frame_buffer,
                &self.shadow_view,
                &look,
                f.camera_pos,
                (Vec2::from(f.rain_look.wind), f.rain_look.gust),
                f.time,
                self.debris_dt,
            );
        }
        // ---- Aurora Weather's fog volume (fog.rs): after the shadows it
        // reads, before the scene that reads it; then the sky's pipeline
        mark(&mut encoder, MARK_FOG_BEGIN);
        if let Some(fog) = &mut self.fog {
            // its walls, drawn with the shelter map's casters into the flow
            // grid when due (the shelter map's draws are this frame's)
            if self.fog_volume_now && shelter_drawn_now && still.is_none() && fog.walls_due(&self.queue, self.anim_now) {
                let walls = fog.walls();
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("fog walls"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: walls.target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Discard,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(1, &self.records_bind_group, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.set_vertex_buffer(0, scene.vertices.slice(..));
                pass.set_vertex_buffer(1, scene.skin.slice(..));
                pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.set_pipeline(&self.pipelines.fog_voxel);
                let k = self.shelter_slot;
                for (group, (w, h)) in walls.views {
                    pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
                    pass.set_scissor_rect(0, 0, w, h);
                    pass.set_bind_group(3, group, &[]);
                    let (off, count) = rg.spot[k];
                    if count > 0 {
                        pass.multi_draw_indexed_indirect(&self.indirect, off, count);
                        calls.set(calls.get() + 1);
                    }
                    draw_bin(&mut pass, None, BIN_SPOT + k, BIN_SPOT + k);
                }
            }
            match (&self.fog_terms, self.fog_volume_now) {
                (Some((look, _)), true) => fog.encode(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    &self.frame_buffer,
                    &self.shadow_view,
                    &self.shadow_sampler,
                    &self.lin_clamp,
                    look,
                    fu.view,
                    fu.proj,
                    fu.camera_pos,
                    still.is_some(),
                ),
                _ => fog.skipped(),
            }
            if self.fog_terms.is_some() {
                fog.prepare_sky(
                    &self.device,
                    &self.frame_buffer,
                    &self.lin_clamp,
                    &self.dummies.volume,
                    scene_samples,
                    scene_gbuf,
                    scene_albedo,
                    HDR_FORMAT,
                    DEPTH_FORMAT,
                );
            }
        }
        mark(&mut encoder, MARK_FOG_END);
        // ---- the far terrain's patches (before the pass that draws them)
        // (nor on a cut-out photo, whose background is empty)
        match f.far_terrain.as_ref().filter(|_| !f.cutout) {
            Some(wanted) => {
                // (the anti-aliasing over time averages a dither that moves)
                let jitter = if self.taa_jitter == glam::Vec2::ZERO {
                    0.0
                } else {
                    (self.frame_index % 64) as f32 * 0.618_034 % 1.0
                };
                self.far_terrain
                    .get_or_insert_with(|| crate::far_terrain::FarTerrain::new(&self.device, &self.queue))
                    .prepare(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        [&self.frame_layout, &self.records_layout, &self.tex_layout],
                        crate::far_terrain::Key {
                            samples: scene_samples,
                            gbuf: scene_gbuf,
                            albedo: scene_albedo,
                            paths: self.shader_paths,
                        },
                        crate::far_terrain::Formats {
                            color: HDR_FORMAT,
                            depth: DEPTH_FORMAT,
                        },
                        wanted,
                        crate::far_terrain::View {
                            view_proj: main_vp,
                            eye: f.camera_pos,
                            pixels_per_radian: world_size.1 as f32 / f.fov_y.max(0.01),
                            curvature: Curvature::new(f.camera_pos, f.curvature).inv_2r,
                            jitter,
                        },
                        f.photo_job,
                    );
            }
            None => {
                self.far_terrain = None;
                self.far_survey = None;
            }
        }
        // ---- a square of the land around, from above (not on a photo)
        if f.far_terrain.is_some() && !f.photo_job {
            let surveyor = self
                .far_survey
                .get_or_insert_with(|| crate::far_survey::Surveyor::new(&self.device));
            surveyor.deliver();
            if let Some(survey) = &survey_now {
                surveyor.encode(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    survey,
                    &crate::far_survey::Scene {
                        frame: &self.groups.refl[9],
                        records: &self.records_bind_group,
                        textures: &scene.textures,
                        vertices: &scene.vertices,
                        skin: &scene.skin,
                        indices: &scene.indices,
                        index_limit,
                    },
                );
            }
        }
        // ---- scene pass A: sky, terrain, opaque, masked
        {
            let (view, resolve) = match &self.targets.color_msaa {
                Some(msaa) => (msaa, Some(&self.targets.color)),
                None => (&self.targets.color, None),
            };
            // (a cut-out photo starts from black: what is drawn over it is
            // then premultiplied by its coverage)
            let cc = if f.cutout { glam::Vec4::ZERO } else { f.clear_color };
            let mut atts = vec![Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: cc.x as f64,
                        g: cc.y as f64,
                        b: cc.z as f64,
                        // the alpha accumulates the glow amount
                        a: 0.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })];
            if let Some(g) = &self.targets.gbuf {
                let (gv, gr) = match &self.targets.gbuf_msaa {
                    Some(m) => (m, Some(g)),
                    None => (g, None),
                };
                atts.push(Some(wgpu::RenderPassColorAttachment {
                    view: gv,
                    depth_slice: None,
                    resolve_target: gr,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.5,
                            g: 0.5,
                            b: 1.0,
                            a: 0.0,
                        }),
                        store: if gr.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                }));
                if let Some(al) = &self.targets.albedo {
                    let (av, ar) = match &self.targets.albedo_msaa {
                        Some(m) => (m, Some(al)),
                        None => (al, None),
                    };
                    atts.push(Some(wgpu::RenderPassColorAttachment {
                        view: av,
                        depth_slice: None,
                        resolve_target: ar,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: if ar.is_some() {
                                wgpu::StoreOp::Discard
                            } else {
                                wgpu::StoreOp::Store
                            },
                        },
                    }));
                }
            }
            // start from a prepass depth (early-z, no overdraw): the
            // single-sample one, or with MSAA the multisampled one above
            let (depth, load) = match &self.targets.depth_msaa {
                Some(d) if msaa_pre => (d, wgpu::LoadOp::Load),
                Some(d) => (d, wgpu::LoadOp::Clear(0.0)),
                None => (&self.targets.depth_ss, wgpu::LoadOp::Load),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene a"),
                color_attachments: &atts,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.a);
            if !f.cutout && !f.hide_sky {
                pass.set_pipeline(folded.map_or(&self.pipelines.sky, |s| &s.sky));
                pass.draw(0..3, 0..1);
                // the clouds over the sky: dst * T + L
                if self.clouds_now
                    && let Some(clouds) = &self.clouds
                {
                    clouds.draw(&mut pass, scene_samples, scene_gbuf, scene_albedo);
                    // (the composite has its own group 0)
                    pass.set_bind_group(0, &self.groups.a, &[]);
                }
                // the weather's fog over the sky and the clouds: dst * T + L
                if self.fog_terms.is_some()
                    && let Some(fog) = &self.fog
                {
                    fog.draw_sky(&mut pass, scene_samples, scene_gbuf, scene_albedo);
                    pass.set_bind_group(0, &self.groups.a, &[]);
                }
            }
            pass_mark(&mut pass, MARK_SKY_END);
            // (compiled for the frame's switches where that set is made)
            let p = &self.pipelines;
            let [terrain, terrain_pbr, opaque, opaque_2s, mask, mask_2s] = match folded {
                Some(s) => [&s.terrain, &s.terrain_pbr, &s.opaque, &s.opaque_2s, &s.mask, &s.mask_2s],
                None => [&p.terrain, &p.terrain_pbr, &p.opaque, &p.opaque_2s, &p.mask, &p.mask_2s],
            };
            draw(&mut pass, terrain, rg.terrain);
            draw(&mut pass, terrain_pbr, rg.terrain_pbr);
            draw(&mut pass, terrain_pbr, rg.terrain_mask);
            pass_mark(&mut pass, MARK_TERRAIN_END);
            let scene_pipes = [
                (opaque, rg.opaque),
                (opaque_2s, rg.opaque_2s),
                (mask, rg.mask),
                (mask_2s, rg.mask_2s),
            ];
            for (b, (pipe, r)) in scene_pipes.into_iter().enumerate() {
                draw(&mut pass, pipe, r);
                draw_bin(&mut pass, Some(pipe), b, b);
            }
            pass_mark(&mut pass, MARK_OBJECTS_END);
            // impostor cards (last: they rebind vertex buffer 0)
            if n_sprites > 0 {
                pass.set_pipeline(&self.impostors.sprite);
                pass.set_bind_group(3, &self.impostors.bind_group, &[]);
                pass.set_vertex_buffer(0, self.impostors.sprites.slice(..));
                pass.draw(0..6, 0..n_sprites as u32);
            }
            // the far terrain last: what stands before it is drawn
            pass_mark(&mut pass, MARK_FAR_BEGIN);
            if let Some(far) = &self.far_terrain {
                far.draw(&mut pass);
            }
        }

        prof.mark("scene_a");
        mark(&mut encoder, MARK_SCENE_A_END);
        // Ray Reconstruction's depth: the surface scene pass A drew into the
        // G-buffer, the impostor cards included, before the blended passes
        // write theirs; then the blended faces opaque to the eye over it,
        // into that depth and the motion, their normal marked for the
        // guides (`RrInputs`)
        if let Some(rr) = &self.targets.rr_inputs {
            encoder.copy_texture_to_texture(
                self.targets.depth_ss_tex.as_image_copy(),
                rr.depth.0.as_image_copy(),
                self.targets.depth_ss_tex.size(),
            );
            let faces = n_blend > 0 && normals.is_some() && !rr_inputs_behind();
            if let (true, Some(rr_blend)) = (faces, &self.pipelines.rr_blend) {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("dlss rr blended faces"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &rr.motion.1,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &rr.depth.1,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                draw_sided(&mut pass, rr_blend, rg.blend, 0);
                draw_under(&mut pass, rr_blend, rg.blend_under);
            }
        }
        // a cut-out photo: what shows through, from the depth the scene
        // pass ended with (cutout.rs)
        if f.cutout {
            let t = &self.targets;
            let (color, depth, samples) = match (&t.color_msaa, &t.depth_msaa, &t.depth_msaa_tex) {
                (Some(c), Some(d), Some(tex)) => (c, d, tex.sample_count()),
                _ => (&t.color, &t.depth_ss, 1),
            };
            self.cutout
                .get_or_insert_with(|| crate::cutout::Cutout::new(&self.device, HDR_FORMAT))
                .encode(&self.device, &mut encoder, color, depth, HDR_FORMAT, samples);
        }
        let water_particles = if f.cutout { 0 } else { self.water_effects.particles };
        let rain_drops = if f.cutout || f.scene_paused {
            0
        } else {
            rain_drops(f.rain, f.rain_look.quality)
        };
        // the debris drawn when it moved this frame (debris.rs)
        let debris_draw = self
            .debris
            .as_ref()
            .filter(|_| f.debris.is_some() && !f.cutout && self.rain_shelter_map(f).is_some());
        // rain prototype: the wetness memory, from the last one and the
        // shelter map, then copied where it is read
        let rain_wet = !f.cutout && !f.scene_paused && self.rain_wet.active();
        mark(&mut encoder, MARK_WEATHER_MEMORY_BEGIN);
        if rain_wet {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("rain wetness"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.water_effects.rain_wet_target_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(&self.pipelines.rain_wet_update);
                pass.draw(0..3, 0..1);
            }
            let size = wgpu::Extent3d {
                width: self.water_effects.rain_wet_size,
                height: self.water_effects.rain_wet_size,
                depth_or_array_layers: 1,
            };
            encoder.copy_texture_to_texture(
                self.water_effects.rain_wet_target.as_image_copy(),
                self.water_effects.rain_wet.as_image_copy(),
                size,
            );
        }
        // (again only when what it is drawn from changed, `SnowTrail::redraw`)
        let prints_drawn = self.snow_trail.prints.as_ref().map_or(u64::MAX, |p| p.1);
        let shelter_now = self.shelter_drawn;
        if self.snow_trail.active() && !f.scene_paused && self.snow_trail.redraw(prints_drawn, shelter_now) {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("snow footprints"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.water_effects.snow_trail_target_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if let Some((buffer, _, n)) = self.snow_trail.prints.as_ref().filter(|p| p.2 > 0) {
                    bind_mesh(&mut pass, &self.groups.a);
                    pass.set_pipeline(&self.pipelines.snow_trail_update);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..6, 0..*n);
                }
            }
            let size = wgpu::Extent3d {
                width: crate::water_effects::SNOW_TRAIL_SIZE,
                height: crate::water_effects::SNOW_TRAIL_SIZE,
                depth_or_array_layers: 1,
            };
            encoder.copy_texture_to_texture(
                self.water_effects.snow_trail_target.as_image_copy(),
                self.water_effects.snow_trail.as_image_copy(),
                size,
            );
        }
        // what deep snow lies on, from the shelter map
        // (again only when that was drawn again, or my avatar walked on)
        // (its corner as the frame's uniform has it, `snow_base_corner`: by
        // another rounding, it could move without the map being redrawn)
        let base_corner = snow_base_corner(f.rain_look.trail_centre);
        let base_now = (self.shelter_drawn, base_corner);
        let base_due = self
            .snow_base_drawn
            .is_none_or(|(shelter, corner, at)| (shelter, corner) != base_now || at.elapsed() > SHELTER_REFRESH);
        let base_made = self.water_effects.snow_base_size == crate::water_effects::SNOW_BASE_SIZE;
        if base_due && base_made && rain_wet && f.rain_look.deep_snow && self.rain_shelter(f) {
            self.snow_base_drawn = Some((base_now.0, base_now.1, Instant::now()));
            let reach = DeepSnowMesh::new(f.rain_look.quality, f.rain_look.deep_reach).reach;
            let drawn = snow_base_drawn_rect(f.rain_look.trail_centre, base_corner, reach);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("snow base"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.water_effects.snow_base_target_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(&self.pipelines.snow_base);
                // (only as far as deep snow reaches: the rest left clear, none)
                pass.set_scissor_rect(drawn[0], drawn[1], drawn[2].max(1), drawn[3].max(1));
                pass.draw(0..3, 0..1);
            }
            let size = wgpu::Extent3d {
                width: crate::water_effects::SNOW_BASE_SIZE,
                height: crate::water_effects::SNOW_BASE_SIZE,
                depth_or_array_layers: 1,
            };
            encoder.copy_texture_to_texture(
                self.water_effects.snow_base_target.as_image_copy(),
                self.water_effects.snow_base.as_image_copy(),
                size,
            );
        }
        // deep snow's grid points, for its draw below (`fs_snow_points`)
        let points_on = (f.rain_look.snow > 0.0 || self.rain_wet.snow > RAIN_WET_DRY)
            && f.rain_look.deep_snow
            && !f.cutout
            && base_made
            && self.rain_shelter(f);
        if points_on {
            // (only the texels of the levels drawn: the textures are made for
            // 8 levels of 192 cells, and deep snow draws 3 at the default
            // reach. The rest is cleared, and nothing reads it)
            let mesh = DeepSnowMesh::new(f.rain_look.quality, f.rain_look.deep_reach);
            let size = wgpu::Extent3d {
                width: (mesh.cells + 1).min(crate::water_effects::SNOW_POINTS_WIDE),
                height: ((mesh.cells + 1) * mesh.levels).min(crate::water_effects::SNOW_POINTS_TALL),
                depth_or_array_layers: 1,
            };
            let cells_size = wgpu::Extent3d {
                width: (mesh.cells * 2).min(crate::water_effects::SNOW_CELLS_WIDE),
                height: (mesh.cells * mesh.levels).min(crate::water_effects::SNOW_CELLS_TALL),
                depth_or_array_layers: 1,
            };
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("snow points"),
                    color_attachments: &[
                        Some(wgpu::RenderPassColorAttachment {
                            view: &self.water_effects.snow_points_target_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                        Some(wgpu::RenderPassColorAttachment {
                            view: &self.water_effects.snow_ground_target_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                    ],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(&self.pipelines.snow_points);
                pass.set_scissor_rect(0, 0, size.width, size.height);
                pass.draw(0..3, 0..1);
            }
            encoder.copy_texture_to_texture(
                self.water_effects.snow_points_target.as_image_copy(),
                self.water_effects.snow_points.as_image_copy(),
                size,
            );
            encoder.copy_texture_to_texture(
                self.water_effects.snow_ground_target.as_image_copy(),
                self.water_effects.snow_ground.as_image_copy(),
                size,
            );
            // their pillows and banks (`fs_snow_point_shape`)
            {
                let ops = wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("snow point shape"),
                    color_attachments: &[
                        Some(wgpu::RenderPassColorAttachment {
                            view: &self.water_effects.snow_pillow_target_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops,
                        }),
                        Some(wgpu::RenderPassColorAttachment {
                            view: &self.water_effects.snow_bank_target_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops,
                        }),
                    ],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(&self.pipelines.snow_point_shape);
                pass.set_scissor_rect(0, 0, size.width, size.height);
                pass.draw(0..3, 0..1);
            }
            encoder.copy_texture_to_texture(
                self.water_effects.snow_pillow_target.as_image_copy(),
                self.water_effects.snow_pillow.as_image_copy(),
                size,
            );
            encoder.copy_texture_to_texture(
                self.water_effects.snow_bank_target.as_image_copy(),
                self.water_effects.snow_bank.as_image_copy(),
                size,
            );
            // and its triangles, from those points (`fs_snow_cells`)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("snow cells"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.water_effects.snow_cells_target_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(&self.pipelines.snow_cells);
                pass.set_scissor_rect(0, 0, cells_size.width, cells_size.height);
                pass.draw(0..3, 0..1);
            }
            encoder.copy_texture_to_texture(
                self.water_effects.snow_cells_target.as_image_copy(),
                self.water_effects.snow_cells.as_image_copy(),
                cells_size,
            );
        }
        mark(&mut encoder, MARK_WEATHER_MEMORY_END);
        if water_particles > 0 && above_water_possible {
            let mut pass = begin_scene_b(&mut encoder, &self.targets, "submerged water particles", false, false);
            bind_mesh(&mut pass, &self.groups.a);
            pass.set_pipeline(&self.pipelines.water_particles_under);
            pass.draw(0..crate::water_effects::WATER_PARTICLE_VERTICES, 0..water_particles);
        }
        if water_particles > 0 && self.targets.color_msaa.is_some() && above_water_possible {
            let _resolve = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("resolve submerged particles"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.targets.color_msaa.as_ref().unwrap_or(&self.targets.color),
                    depth_slice: None,
                    resolve_target: Some(&self.targets.color),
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
        }
        // ---- the blended faces under the water (POOL_ALPHA_PRE_WATER), while
        // the camera is above it: before the water and the copy it refracts,
        // without glow, each clipped to the far side of the surface
        // (`DrawLists::blend_under_water`). The water's refraction and fog
        // then cover them, instead of their being drawn over it. Their
        // colour writes no depth, so that none hides another whatever their
        // order; their depth, from 1/255, follows in passes of its own, for
        // the water and what is drawn after it.
        // (The frame group without the scene copy and the depth: the depth
        // passes write it.)
        let (_, n_under) = rg.blend_under;
        if n_under > 0 {
            let under_depth =
                |encoder: &mut wgpu::CommandEncoder, label: &'static str, view: &wgpu::TextureView, pipes: &SidedPipelines| {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some(label),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    bind_mesh(&mut pass, &self.groups.a);
                    draw_under(&mut pass, pipes, rg.blend_under);
                };
            {
                let mut pass = begin_scene_b(&mut encoder, &self.targets, "blend under water", false, false);
                bind_mesh(&mut pass, &self.groups.a);
                draw_under(&mut pass, &self.pipelines.blend_under, rg.blend_under);
            }
            match (&self.targets.depth_msaa, &self.pipelines.blend_under_depth_msaa) {
                (Some(view), Some(pipes)) => under_depth(&mut encoder, "blend under water msaa depth", view, pipes),
                _ => under_depth(
                    &mut encoder,
                    "blend under water depth",
                    &self.targets.depth_ss,
                    &self.pipelines.blend_under_depth_ss,
                ),
            }
            if self.targets.color_msaa.is_some() {
                // the copy reads the resolved colour, and the water samples
                // the single-sampled depth
                let _resolve = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("resolve blend under water"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: self.targets.color_msaa.as_ref().unwrap_or(&self.targets.color),
                        depth_slice: None,
                        resolve_target: Some(&self.targets.color),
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
                drop(_resolve);
                under_depth(
                    &mut encoder,
                    "blend under water depth",
                    &self.targets.depth_ss,
                    &self.pipelines.blend_under_depth_ss,
                );
            }
        }
        // ---- scene copy (refraction / SSR source)
        let size = wgpu::Extent3d {
            width: world_size.0,
            height: world_size.1,
            depth_or_array_layers: 1,
        };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.targets.color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &self.targets.scene_copy_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            size,
        );
        // the traced reflections, in SSR's place: they read the copy where
        // the view sees what they hit
        let rt_reflect = self.settings.ssr && self.rt_now && self.pipelines.ssr_rt.is_some();
        let rt_reflect = rt_reflect
            && match (&mut self.rt, &self.targets.rt, &self.targets.gbuf) {
                (Some(rt), Some(t), Some(gbuf)) if rt.reflects() => {
                    let light = crate::rt_shadows::TraceLight {
                        light_sets: traced_light_sets,
                        clip_from_world: rt_clip_from_world,
                        unjittered: unjittered_vp,
                        camera: fu_camera,
                        jitter: clip_jitter,
                        sun_dir: f.sun_dir,
                        sun_up: traced_light_up(f.sun_dir),
                        sun_color: fu_sun_color,
                        sky_zenith: fu_sky[0],
                        sky_horizon: fu_sky[1],
                        ground_color: fu_sky[2],
                        pbr_occlusion: pbr_occlusion_now(),
                        sky_rows: fu_sky_rows,
                        indirect_strength: crate::gtao::intensity_override().unwrap_or(self.settings.screen_indirect_intensity),
                    };
                    rt.encode_reflections(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        t,
                        &light,
                        &self.targets.depth_ss,
                        gbuf,
                        motion_view(
                            self.motion_now,
                            &self.targets,
                            self.taa.as_ref(),
                            self.prepass_motion.as_ref().map(|(_, v)| v),
                        ),
                        &self.dummies.black,
                        &self.targets.scene_copy,
                        &scene,
                        &self.probes,
                        rt_still,
                    );
                    true
                }
                _ => false,
            };

        mark(&mut encoder, MARK_COPY_END);

        // the copy of the depth `RiggedBlendDepth::Layered` and `Layers`
        // draw into, and `Exact` writes its cut into, made on its first use
        // (the size and samples of the scene depth)
        let layers_wanted = match lists.blend_depth_mode {
            RiggedBlendDepth::Layered | RiggedBlendDepth::Layers => lists.blend_depth > 0,
            _ => false,
        };
        if layers_wanted && self.targets.blend_layers.is_none() {
            let size = self.targets.depth_ss_tex.size();
            let samples = self.targets.depth_msaa_tex.as_ref().map_or(1, |t| t.sample_count());
            let (layers, refused) = crate::gpu_alloc::scoped(&self.device, || {
                make_view(
                    &self.device,
                    "rigged blend layers depth",
                    size.width,
                    size.height,
                    DEPTH_FORMAT,
                    samples,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
                )
            });
            self.targets.blend_layers = Some(layers);
            // refused, this frame is lost; the next ones make every target
            // again
            first_use(&mut self.oom, "rigged blend layers depth", true, refused && !self.lost.get());
        }
        // the fronts of `RiggedBlendDepth::Exact`, made on their first use
        // (the size of the scene depth)
        let exact_mode = matches!(lists.blend_depth_mode, RiggedBlendDepth::Exact);
        if exact_mode && rg.blend.1 > 0 && self.targets.blend_exact.is_none() {
            let size = self.targets.depth_ss_tex.size();
            let (order, refused) = crate::gpu_alloc::scoped(&self.device, || {
                crate::blend_exact::Lists::new(&self.device, (size.width, size.height), DEPTH_FORMAT)
            });
            self.targets.blend_exact = order;
            first_use(&mut self.oom, "blend order fronts", true, refused && !self.lost.get());
        }
        // their pool follows what the views take of it: larger where many
        // pixels have many layers, smaller again once they are gone. (The
        // views until the larger one is there mix what found no page.)
        let pool = self
            .targets
            .blend_exact
            .as_ref()
            .filter(|_| exact_mode)
            .and_then(|order| Some((order.size(), order.pool_wanted(&self.device)?)));
        if let Some((size, pages)) = pool {
            let (order, refused) = crate::gpu_alloc::scoped(&self.device, || {
                crate::blend_exact::Lists::with_pool(&self.device, size, DEPTH_FORMAT, pages)
            });
            match order {
                Some(order) if !refused => {
                    log::info!("blend order: a pool of {pages} pages");
                    self.targets.blend_exact = Some(order);
                }
                _ => {
                    log::warn!("blend order: no memory for a pool of {pages} pages, the one there is kept");
                    if let Some(order) = &self.targets.blend_exact {
                        order.pool_refused();
                    }
                }
            }
        }
        // ---- scene pass B: SSR, water, blended faces, particles. The
        // blended faces of rigged meshes come first and write depth
        // (`DrawLists::blend_depth`, LLDrawPoolAlpha::forwardRender(true)):
        // the pass is cut around them, the rest of it only reads the depth.
        let stride = std::mem::size_of::<DrawIndexedIndirect>() as u64;
        let (b0, bn) = rg.blend;
        let n_depth = (lists.blend_depth as u32).min(bn);
        // Order-independent transparency (oit_stochastic.rs): the blended
        // faces, rigged or not, drawn with depth-based stochastic
        // transparency (in every anti-aliasing mode: its passes have their
        // own multisampled targets) instead of the sorted order below. The
        // plain main view only: a photo, its tiles and a snapshot have a
        // size and a history of their own.
        let method = crate::oit_stochastic::method(self.settings.oit);
        let plain_view =
            f.photo_tile == Mat4::IDENTITY && f.photo_context == crate::types::PhotoContext::None && self.snapshot_window.is_none();
        let want_st = crate::oit_stochastic::frame_wants_method(method, bn, plain_view);
        // the glowing blended faces (their glow accumulated with the
        // method, as `blended` adds it after each face in order)
        let st_glow: Vec<u32> = if want_st && glow_on && glow_skip & 8 == 0 {
            (0..bn)
                .filter(|&i| lists.blend_glow.get(i as usize).copied().unwrap_or(false))
                .collect()
        } else {
            Vec::new()
        };
        let st_on = want_st && {
            let size = self.targets.depth_ss_tex.size();
            let samples = self.targets.depth_msaa_tex.as_ref().map_or(1, |t| t.sample_count());
            // the scene's own history, after the composite (FSR runs at
            // the render size like the scene, its reactive mask comparing
            // the scene copy with the composited colour as with the
            // sorted order)
            let history = match self.settings.aa {
                AntiAliasing::Taa => crate::oit_stochastic::SceneHistory::Taa,
                AntiAliasing::Fsr(_) if self.taa.as_ref().and_then(|t| t.dlss.as_ref()).is_some_and(|(d, _)| d.on()) => {
                    crate::oit_stochastic::SceneHistory::Dlss
                }
                AntiAliasing::Fsr(_) => crate::oit_stochastic::SceneHistory::Fsr,
                _ => crate::oit_stochastic::SceneHistory::None,
            };
            let frame = crate::oit_stochastic::Frame {
                width: size.width,
                height: size.height,
                samples,
                reproj: main.motion_reproj,
                glow: !st_glow.is_empty(),
                history,
                cut: self.motion_cut,
            };
            Self::ensure_st(
                &mut self.st,
                &mut self.st_pipes,
                &self.st_init,
                &self.device,
                &self.frame_layout,
                &self.records_layout,
                &self.tex_layout,
                samples,
            ) && self.st.as_mut().is_some_and(|s| s.prepare(&self.device, &self.queue, &frame))
        };
        // the targets go with the method (as `Bloom::release`), with a photo
        // or a snapshot (its memory is planned without them), and after a
        // while without a blended face
        if let Some(s) = &mut self.st {
            if method != crate::oit_stochastic::Method::Stochastic && plain_view && crate::oit_stochastic::alternates() {
                s.pause();
            } else if method != crate::oit_stochastic::Method::Stochastic || !plain_view {
                s.release();
            } else if !st_on {
                s.unused_frame();
            }
        }
        // (without the stochastic method:) every blended face in the true
        // order of its fragments
        // (blend_exact.rs), in passes of their own like the rigged ones
        // (not with MSAA yet: the pass of the blended faces has targets of
        // its own, of one sample)
        let exact = self
            .targets
            .blend_exact
            .as_ref()
            .filter(|_| exact_mode && bn > 0 && self.targets.depth_msaa.is_none() && !st_on);
        let split = (n_depth > 0 || exact.is_some()) && !st_on;
        // the first blended face the last part still draws over the others
        let rest_from = if exact.is_some() { bn } else { n_depth };
        let blend_pipe = self
            .pipelines
            .blend_late
            .as_ref()
            .filter(|_| f.blend_late_discard)
            .unwrap_or(&self.pipelines.blend);
        // blended faces `from..to`, back to front; a glowing one adds its glow
        // right after itself, so later layers in front dim it (LLDrawPoolAlpha)
        let blended = |pass: &mut wgpu::RenderPass, pipe: &SidedPipelines, from: u32, to: u32| {
            let mut start = from;
            for i in from..to {
                if !(glow_on && glow_skip & 8 == 0 && lists.blend_glow.get(i as usize).copied().unwrap_or(false)) {
                    continue;
                }
                draw_sided(pass, pipe, (b0 + start as u64 * stride, i + 1 - start), start);
                draw(pass, &self.pipelines.glow_water, (b0 + i as u64 * stride, 1));
                start = i + 1;
            }
            draw_sided(pass, pipe, (b0 + start as u64 * stride, to - start), start);
        };
        // the other blended faces, the overlays and the particles
        let rest = |pass: &mut wgpu::RenderPass| {
            if !st_on {
                // The local hologram leaves world depth and the SSR G-buffer
                // untouched; transparent world faces still cover it normally.
                // (With `st_on` or the exact order, drawn before their
                // composite.)
                if exact.is_none() {
                    draw(pass, &self.pipelines.creation_preview, rg.creation_preview);
                }
                blended(pass, blend_pipe, rest_from, bn);
            }
            // the face-select pattern, whatever "Show highlight" gives the
            // halo: LL's renderHighlights calls renderSelectedFaces without
            // reading RenderHighlightSelections, right before renderDebug
            draw(pass, &self.pipelines.selection_pattern_hdr, rg.select_pattern);
            // debug overlays (before the particles, which rebind vertex buffer 0)
            draw(pass, &self.pipelines.land_overlay, rg.land_overlay);
            draw(pass, &self.pipelines.debug_red, rg.debug_red);
            draw(pass, &self.pipelines.debug_blue, rg.debug_blue);
            draw(pass, &self.pipelines.debug_green, rg.debug_green);
            draw(pass, &self.pipelines.debug_yellow, rg.debug_yellow);
            draw(pass, &self.pipelines.physics_fill, rg.physics_shapes);
            if let Some(wire) = &self.pipelines.physics_wire {
                draw(pass, wire, rg.physics_shapes);
            }
            draw_selection_wire(
                pass,
                &self.pipelines.select_wire,
                rg.select_child,
                rg.select_root,
                [world_size.0, world_size.1],
            );
            if let (true, Some(wire)) = (f.wireframe, &self.pipelines.debug_wire) {
                for r in [
                    rg.terrain,
                    rg.terrain_pbr,
                    rg.terrain_mask,
                    rg.opaque,
                    rg.opaque_2s,
                    rg.mask,
                    rg.mask_2s,
                    rg.blend,
                    rg.blend_under,
                ] {
                    draw(pass, wire, r);
                }
                for b in 0..MAIN_BINS {
                    draw_bin(pass, Some(wire), b, b);
                }
            }
            pass_mark(pass, MARK_BLEND_END);
            if water_particles > 0 {
                pass.set_pipeline(&self.pipelines.water_particles);
                pass.draw(0..crate::water_effects::WATER_PARTICLE_VERTICES, 0..water_particles);
            }
            pass_mark(pass, MARK_RAIN_BEGIN);
            if rain_drops > 0 {
                pass.set_pipeline(&self.pipelines.rain);
                pass.draw(0..6, 0..rain_drops);
                // splashes: 6 droplets of 6 vertices; up to 9,000 places
                // (none in snow)
                // in snow: the flakes that land and melt
                {
                    pass.set_pipeline(&self.pipelines.rain_splash);
                    // snow: one flake a place, as many as land (a 24 m square,
                    // up to about two a square metre at once)
                    let places = if f.rain_look.snow > 0.0 { 1_200.0 } else { 9_000.0 };
                    pass.draw(0..36, 0..(f.rain.clamp(0.0, 1.0) * places * rain_share(f.rain_look.quality)) as u32);
                }
                // beyond the drops' box: the distant rain's layers
                pass.set_pipeline(&self.pipelines.rain_far);
                pass.draw(0..3, 0..1);
            }
            // the debris (its GPU time in the drops', `g_drops`)
            if let Some(debris) = debris_draw {
                pass.set_pipeline(&self.pipelines.debris);
                pass.set_vertex_buffer(0, debris.instances().slice(..));
                pass.draw(0..crate::debris::VERTICES, 0..debris.pool());
            }
            pass_mark(pass, MARK_RAIN_END);
            // particles last: they rebind vertex buffer 0
            if n_particles > 0 {
                pass.set_pipeline(&self.pipelines.particles);
                pass.set_vertex_buffer(0, self.particle_buffer.slice(..));
                pass.draw(0..6, 0..n_particles);
            }
        };
        let exact_glow = glow_on && glow_skip & 8 == 0;
        {
            // deep snow: its surface, before the rest of pass B (what is
            // drawn there, the wet pass and the blended faces, comes over
            // it); it writes the depth, so the frame group without it
            let snow_on = f.rain_look.snow > 0.0 || self.rain_wet.snow > RAIN_WET_DRY;
            if f.rain_look.deep_snow && snow_on && !f.cutout && self.rain_shelter(f) && points_on {
                let mesh = DeepSnowMesh::new(f.rain_look.quality, f.rain_look.deep_reach);
                let mut pass = begin_scene_b(&mut encoder, &self.targets, "deep snow", false, true);
                bind_mesh(&mut pass, &self.groups.a);
                pass.set_pipeline(&self.pipelines.snow_mesh);
                // twice: an edge's lower side and its upper one
                pass.draw(0..mesh.vertices(), 0..2);
            }
            let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b", !split && !st_on, false);
            bind_mesh(&mut pass, &self.groups.b);
            let ssr_pipe = if rt_reflect { &self.pipelines.ssr_rt } else { &self.pipelines.ssr };
            if let (true, Some(ssr), Some(gbg)) = (self.settings.ssr, ssr_pipe, &self.gbuf_group) {
                pass.set_pipeline(ssr);
                pass.set_bind_group(3, gbg, &[]);
                pass.draw(0..3, 0..1);
            }
            // rain prototype: wet ground and puddles, under the transparent
            // things drawn after
            pass_mark(&mut pass, MARK_WET_BEGIN);
            if rain_wet {
                match (&self.pipelines.rain_wet_g, &self.gbuf_group) {
                    (Some(pipe), Some(gbg)) => {
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(3, gbg, &[]);
                    }
                    _ => pass.set_pipeline(&self.pipelines.rain_wet),
                }
                pass.draw(0..3, 0..1);
            }
            pass_mark(&mut pass, MARK_SSR_END);
            let water_pipe = self
                .pipelines
                .water_unclipped
                .as_ref()
                .filter(|_| water_near)
                .unwrap_or(&self.pipelines.water);
            draw(&mut pass, water_pipe, rg.water);
            pass_mark(&mut pass, MARK_WATER_END);
            if glow_on {
                draw(&mut pass, &self.pipelines.glow_max, rg.creation_preview);
                if glow_skip & 2 == 0 {
                    draw(&mut pass, &self.pipelines.glow_max, rg.glow);
                }
                let (g0, gn) = rg.glow_alpha;
                for i in 0..(if glow_skip & 4 == 0 { gn as u64 } else { 0 }) {
                    draw(&mut pass, &self.pipelines.glow_suppress, (g0 + i * stride, 1));
                    draw(&mut pass, &self.pipelines.glow, (g0 + i * stride, 1));
                }
            }
            pass_mark(&mut pass, MARK_GLOW_END);
            if exact.is_some() {
                // before the blended faces, which dim it as they dim the
                // rest of what is drawn
                draw(&mut pass, &self.pipelines.creation_preview, rg.creation_preview);
            }
            if !split && !st_on {
                rest(&mut pass);
            }
        }
        if let (true, Some(st), Some(st_pipes)) = (st_on, &self.st, &self.st_pipes) {
            let (pipes, resolve) = (&st_pipes.scene, &st_pipes.resolve);
            let t = &self.targets;
            let scene_depth_tex = t.depth_msaa_tex.as_ref().unwrap_or(&t.depth_ss_tex);
            let scene_depth = t.depth_msaa.as_ref().unwrap_or(&t.depth_ss);
            // the rigged faces first in the blended range (Greater against
            // the opaque depth), then the others (GreaterEqual, as the
            // sorted order)
            let rigged = (b0, n_depth);
            let others = (b0 + u64::from(n_depth) * stride, bn - n_depth);
            mark(&mut encoder, MARK_ST_BEGIN);
            // 2. the total alpha of every sample
            if let Some(mut pass) = st.begin_alpha(&mut encoder, scene_depth) {
                bind_mesh(&mut pass, &self.groups.b);
                pass.set_bind_group(3, st.face_group(), &[]);
                draw_sided(&mut pass, &pipes.alpha[0], rigged, 0);
                draw_sided(&mut pass, &pipes.alpha[1], others, n_depth);
            }
            // (the tiles with a blended face: what follows runs on those)
            st.mark_tiles(&mut encoder, resolve);
            mark(&mut encoder, MARK_ST_ALPHA_END);
            // 3 and 4: the stochastic depth, then the accumulation
            st.begin_iteration(&self.device, &mut encoder, (scene_depth_tex, scene_depth), resolve, true);
            if let Some(mut pass) = st.begin_depth(&mut encoder) {
                bind_mesh(&mut pass, &self.groups.b);
                pass.set_bind_group(3, st.face_group(), &[]);
                draw_sided(&mut pass, &pipes.depth[0], rigged, 0);
                draw_sided(&mut pass, &pipes.depth[1], others, n_depth);
            }
            mark(&mut encoder, MARK_ST_DEPTH_END);
            if let Some(mut pass) = st.begin_accum(&mut encoder) {
                bind_mesh(&mut pass, &self.groups.b);
                draw_sided(&mut pass, &pipes.accum, (b0, bn), 0);
            }
            if !st_glow.is_empty()
                && let Some(mut pass) = st.begin_glow(&mut encoder)
            {
                bind_mesh(&mut pass, &self.groups.b);
                for &g in &st_glow {
                    draw(&mut pass, &pipes.glow, (b0 + u64::from(g) * stride, 1));
                }
            }
            mark(&mut encoder, MARK_ST_ACCUM_END);
            // 5. the resolve, then the composite over the scene (the
            // creation preview under it, as under the blended faces)
            st.resolve(&mut encoder, resolve);
            {
                let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b stochastic composite", false, false);
                bind_mesh(&mut pass, &self.groups.b);
                draw(&mut pass, &self.pipelines.creation_preview, rg.creation_preview);
                st.composite(&mut pass, resolve);
            }
            mark(&mut encoder, MARK_ST_COMPOSITE_END);
            // the rigged faces' depth for what follows, as the sorted
            // order leaves it (`DrawLists::blend_depth_mode`): where at
            // least half covered for the modes that keep the scene depth
            // clear of the fringes (#556), from 1/255 as the Legacy Viewer
            // for `Write` and `Split`
            if n_depth > 0 {
                let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b rigged blend depth", false, true);
                bind_mesh(&mut pass, &self.groups.a);
                let pipe = match lists.blend_depth_mode {
                    RiggedBlendDepth::Write | RiggedBlendDepth::Split => &self.pipelines.blend_depth_fringe_depth,
                    RiggedBlendDepth::HalfCovered
                    | RiggedBlendDepth::Layered
                    | RiggedBlendDepth::Runs
                    | RiggedBlendDepth::Layers
                    | RiggedBlendDepth::Exact => &self.pipelines.blend_depth_mask,
                };
                draw_sided(&mut pass, pipe, rigged, 0);
            }
            let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b blend", true, false);
            bind_mesh(&mut pass, &self.groups.b);
            rest(&mut pass);
        }
        // `Exact`: every blended face once, lit and filed pixel by pixel,
        // into the targets of the haze, against the depth of the opaque
        // scene
        if let Some(order) = exact {
            let t = &self.targets;
            order.set_faint(&self.queue, lists.blend_precision.faint());
            order.clear(&mut encoder);
            encoder.copy_texture_to_texture(
                t.depth_ss_tex.as_image_copy(),
                order.depth_tex.as_image_copy(),
                t.depth_ss_tex.size(),
            );
            {
                let haze = |view| {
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
                    label: Some("scene b blend once"),
                    color_attachments: &[haze(&order.haze), haze(&order.range)],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &order.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                bind_mesh(&mut pass, &self.groups.b);
                pass.set_bind_group(3, &order.write, &[]);
                // the faces come nearest first: between runs of them, the cut
                // of each pixel goes into the depth, and what lies under it
                // in the next runs is left out before its shader
                let stride = std::mem::size_of::<DrawIndexedIndirect>() as u64;
                let mut from = 0u32;
                for to in crate::blend_exact::runs(bn) {
                    if from > 0 {
                        pass.set_pipeline(&self.pipelines.blend_cut);
                        pass.draw(0..3, 0..1);
                        calls.set(calls.get() + 1);
                    }
                    draw_sided(
                        &mut pass,
                        folded.map_or(&self.pipelines.blend_once, |s| &s.blend_once),
                        (b0 + u64::from(from) * stride, to - from),
                        from,
                    );
                    from = to;
                }
            }
            order.count_pool(&mut encoder);
            // the rigged faces in the scene depth where at least half
            // covered, for the particles drawn after them (#556)
            if n_depth > 0 {
                let mut pass = begin_scene_b(&mut encoder, t, "scene b rigged blend depth", false, true);
                bind_mesh(&mut pass, &self.groups.a);
                draw_sided(&mut pass, &self.pipelines.blend_depth_mask, (b0, n_depth), 0);
            }
        } else if split {
            // (the frame group without the scene copy and the depth: the
            // depth is written here, and fs_blend reads neither; with the
            // occlusion's depth, which is not written here)
            match lists.blend_depth_mode {
                // the lists could not be made: as the Legacy Viewer
                RiggedBlendDepth::Write | RiggedBlendDepth::Exact => {
                    let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b rigged blend", false, true);
                    bind_mesh(&mut pass, &self.groups.blend);
                    blended(&mut pass, &self.pipelines.blend_depth, 0, n_depth);
                }
                RiggedBlendDepth::HalfCovered => {
                    let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b rigged blend", false, true);
                    bind_mesh(&mut pass, &self.groups.blend);
                    draw_sided(&mut pass, &self.pipelines.blend_depth_mask, (b0, n_depth), 0);
                    blended(&mut pass, &self.pipelines.blend_depth_color, 0, n_depth);
                }
                RiggedBlendDepth::Layered => {
                    // their colour as the Legacy Viewer draws it, each
                    // fragment from 1/255 hiding the layers drawn after it
                    // behind it, on a copy of the depth...
                    let t = &self.targets;
                    if let Some((layers_tex, layers)) = &t.blend_layers {
                        let scene_depth = t.depth_msaa_tex.as_ref().unwrap_or(&t.depth_ss_tex);
                        encoder.copy_texture_to_texture(scene_depth.as_image_copy(), layers_tex.as_image_copy(), scene_depth.size());
                        let mut pass = begin_scene_b_on(&mut encoder, t, "scene b rigged blend", false, true, layers);
                        bind_mesh(&mut pass, &self.groups.blend);
                        blended(&mut pass, &self.pipelines.blend_depth, 0, n_depth);
                    }
                    // ...and in the scene depth only where at least half
                    // covered, for what is drawn after them (#556)
                    let mut pass = begin_scene_b(&mut encoder, t, "scene b rigged blend depth", false, true);
                    bind_mesh(&mut pass, &self.groups.blend);
                    draw_sided(&mut pass, &self.pipelines.blend_depth_mask, (b0, n_depth), 0);
                }
                RiggedBlendDepth::Split => {
                    // object by object in their drawing order, what is at
                    // least half covered, hiding what is drawn after it
                    // behind it, then the object's fringes (#935); the glow
                    // once, with the first
                    let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b rigged blend", false, true);
                    bind_mesh(&mut pass, &self.groups.blend);
                    let mut from = 0;
                    for end in lists.blend_depth_runs.iter().map(|&e| e.min(n_depth)).chain([n_depth]) {
                        if end <= from {
                            continue;
                        }
                        blended(&mut pass, &self.pipelines.blend_depth_solid, from, end);
                        draw_sided(
                            &mut pass,
                            &self.pipelines.blend_depth_fringe,
                            (b0 + from as u64 * stride, end - from),
                            from,
                        );
                        from = end;
                    }
                }
                RiggedBlendDepth::Layers => {
                    // object by object as `Split`, on a copy of the depth,
                    // each object's fringes then hiding behind them what is
                    // drawn after them (#1300)...
                    let t = &self.targets;
                    if let Some((layers_tex, layers)) = &t.blend_layers {
                        let scene_depth = t.depth_msaa_tex.as_ref().unwrap_or(&t.depth_ss_tex);
                        encoder.copy_texture_to_texture(scene_depth.as_image_copy(), layers_tex.as_image_copy(), scene_depth.size());
                        let mut pass = begin_scene_b_on(&mut encoder, t, "scene b rigged blend", false, true, layers);
                        bind_mesh(&mut pass, &self.groups.blend);
                        let mut from = 0;
                        for end in lists.blend_depth_runs.iter().map(|&e| e.min(n_depth)).chain([n_depth]) {
                            if end <= from {
                                continue;
                            }
                            let run = (b0 + from as u64 * stride, end - from);
                            if lists.blend_depth_quiet.binary_search(&end).is_ok() {
                                // eyelashes and brows, drawn before the hair:
                                // their depth where nearly opaque only (a
                                // lash itself, in front of a strand), then
                                // their colour, so that neither their
                                // card's nearly empty part nor their lashes
                                // blurred into a band by the mipmaps cut
                                // the hair drawn after them in straight
                                // edges (#2121)
                                draw_sided(&mut pass, &self.pipelines.blend_depth_opaque, run, from);
                                blended(&mut pass, &self.pipelines.blend_depth_color, from, end);
                            } else {
                                blended(&mut pass, &self.pipelines.blend_depth_solid, from, end);
                                draw_sided(&mut pass, &self.pipelines.blend_depth_fringe, run, from);
                                draw_sided(&mut pass, &self.pipelines.blend_depth_fringe_depth, run, from);
                            }
                            from = end;
                        }
                    }
                    // ...and in the scene depth only where at least half
                    // covered, for what is drawn after them (#556)
                    let mut pass = begin_scene_b(&mut encoder, t, "scene b rigged blend depth", false, true);
                    bind_mesh(&mut pass, &self.groups.blend);
                    draw_sided(&mut pass, &self.pipelines.blend_depth_mask, (b0, n_depth), 0);
                }
                RiggedBlendDepth::Runs => {
                    // their depth where nearly opaque, then run by run
                    // their colour and their depth where half covered (#935)
                    let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b rigged blend", false, true);
                    bind_mesh(&mut pass, &self.groups.blend);
                    draw_sided(&mut pass, &self.pipelines.blend_depth_opaque, (b0, n_depth), 0);
                    let mut from = 0;
                    for end in lists.blend_depth_runs.iter().map(|&e| e.min(n_depth)).chain([n_depth]) {
                        if end <= from {
                            continue;
                        }
                        blended(&mut pass, &self.pipelines.blend_depth_color, from, end);
                        draw_sided(
                            &mut pass,
                            &self.pipelines.blend_depth_mask,
                            (b0 + from as u64 * stride, end - from),
                            from,
                        );
                        from = end;
                    }
                }
            }
        }
        if split {
            let mut pass = begin_scene_b(&mut encoder, &self.targets, "scene b blend", true, false);
            bind_mesh(&mut pass, &self.groups.b);
            if let Some(order) = exact {
                // the fronts sorted and laid over what is drawn
                pass.set_bind_group(3, &order.read, &[]);
                if let Some(both) = self.pipelines.blend_both.as_ref().filter(|_| exact_glow) {
                    pass.set_pipeline(both);
                    pass.draw(0..3, 0..1);
                    calls.set(calls.get() + 1);
                } else {
                    pass.set_pipeline(&self.pipelines.blend_over);
                    pass.draw(0..3, 0..1);
                    calls.set(calls.get() + 1);
                    if exact_glow {
                        pass.set_pipeline(&self.pipelines.blend_glow);
                        pass.draw(0..3, 0..1);
                        calls.set(calls.get() + 1);
                    }
                }
            }
            rest(&mut pass);
        }

        prof.mark("scene_b");
        let st_ran = st_on && self.st.is_some() && self.st_pipes.is_some();
        if let (Some(t), Some(slot)) = (&self.timer, timer_slot) {
            t.slot_st[slot].set(st_ran);
        }
        if !st_ran {
            // every mark is written each frame (empty spans, after the rain
            // when the stochastic transparency is off), so every timestamp
            // is fresh each frame
            for m in [
                MARK_ST_BEGIN,
                MARK_ST_ALPHA_END,
                MARK_ST_DEPTH_END,
                MARK_ST_ACCUM_END,
                MARK_ST_COMPOSITE_END,
            ] {
                mark(&mut encoder, m);
            }
        }
        mark(&mut encoder, MARK_SCENE_END);
        if let Some((_, _, mode)) = drawn_px
            && !mode.through_ignored()
        {
            draw_pick(&mut encoder, mode);
        }
        // depth under the cursor, read back in a later frame, with the
        // still camera: the hover's caches compare this point from frame to
        // frame, and the jitter would move it by up to a texel at each one
        // (picks take the jittered one, `last_inv_vp`)
        self.depth_pick.encode_hover(
            &self.device,
            &self.queue,
            &mut encoder,
            &self.targets.depth_ss,
            world_size,
            unjittered_vp.inverse(),
            Curvature::new(f.camera_pos, f.curvature),
        );
        let enc_scene = std::mem::replace(
            &mut encoder,
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame post") }),
        );
        // ---- temporal anti-aliasing
        let mut post_bg = &self.targets.post_bind_group;
        let mut post_src = &self.targets.color;
        // the scene's depth at the size of the image the passes below read
        let mut post_depth = &self.targets.depth_ss;
        // the history the TAA pass wrote; read below, once the passes are
        // recorded, through a shared borrow
        let mut taa_written = None;
        // DLSS's frame: the encoder its inputs were drawn in and its own
        // commands, submitted in that order with nothing between (dlss.rs)
        let mut dlss_cmds = None;
        // MetalFX's frame on a Mac, the same way (metalfx.rs)
        let mut metalfx_cmds = None;
        // (what this frame's upscale picks: its stats say it, a skipped
        // frame's the last one's, set at the frame's start)
        self.dlss_drew = None;
        stats.dlss_drawing = None;
        if let Some(taa) = &mut self.taa {
            if let Some((fsr, _)) = &mut taa.fsr {
                let reset = taa.reset || self.prev_view_proj.is_none();
                let was_on = taa.dlss.as_ref().is_some_and(|(dlss, _)| dlss.on()) || taa.metalfx.is_some();
                let drawn = taa.dlss.as_mut().filter(|(dlss, _)| dlss.on()).and_then(|(dlss, _)| {
                    fsr.encode_depth(&self.queue, &mut encoder);
                    dlss.encode(
                        &self.queue,
                        &mut encoder,
                        &crate::dlss::Frame {
                            motion_reproj: main.motion_reproj,
                            jitter: self.taa_jitter,
                            // a teleport or a region move: nothing of the old place is kept
                            reset: reset || self.motion_cut,
                            motion_on: taa_motion_now(),
                            proj: f.proj,
                            view: f.view,
                            camera_pos: f.camera_pos,
                            near: f.near,
                            far: f.far,
                            fov_y: f.fov_y,
                        },
                    )
                });
                // a snapshot's DLSS set aside and not asked for again:
                // no film frame follows, and it holds its feature and
                // textures at the photo's size
                if self.snapshot_window.is_none() && self.dlss_aside.as_ref().is_some_and(|(_, at)| at.elapsed() > DLSS_ASIDE) {
                    self.dlss_aside = None;
                }
                // a DLSS given up for this size lets go of its feature and
                // its textures at the display size (once its frames are
                // done, Dlss::retire): FSR draws until the targets are made
                // again
                // (a capture's Ray Reconstruction given up is refused for
                // every capture, dlss.rs: the next one compiles super
                // resolution's pipelines first, `rebuild_targets`, and the
                // window's are left as they are; this frame is FSR's)
                if taa.dlss.as_ref().is_some_and(|(dlss, _)| dlss.failed()) {
                    taa.dlss = None;
                }
                // MetalFX where DLSS is not (never on the same device)
                let metalfx_drawn = match (&drawn, taa.metalfx.as_mut()) {
                    (None, Some((metalfx, _))) => {
                        fsr.encode_depth(&self.queue, &mut encoder);
                        if metalfx.reads_reactive() {
                            fsr.encode_reactive(&self.queue, &mut encoder);
                        }
                        let frame = crate::metalfx::Frame {
                            motion_reproj: main.motion_reproj,
                            jitter: self.taa_jitter,
                            // a teleport or a region move: nothing of the old place is kept
                            reset: reset || self.motion_cut,
                            motion_on: taa_motion_now(),
                        };
                        metalfx.encode(&self.device, &self.queue, &mut encoder, &frame)
                    }
                    _ => None,
                };
                // (one that could not encode is not asked again: FSR draws
                // until the targets are made again)
                if metalfx_drawn.is_none() {
                    taa.metalfx = None;
                }
                if let Some(commands) = metalfx_drawn {
                    let inputs = std::mem::replace(
                        &mut encoder,
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame post") }),
                    );
                    metalfx_cmds = Some((inputs, commands));
                    // the scene's alpha over MetalFX's, after its commands
                    if let Some((metalfx, _)) = &taa.metalfx {
                        metalfx.encode_alpha(&mut encoder);
                        self.dlss_drew = Some(crate::DlssDrawing::MetalFx);
                        stats.dlss_drawing = self.dlss_drew;
                    }
                } else if let Some(commands) = drawn {
                    let inputs = std::mem::replace(
                        &mut encoder,
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame post") }),
                    );
                    dlss_cmds = Some((inputs, commands));
                    // the scene's alpha over DLSS's, after its commands
                    if let Some((dlss, _)) = &taa.dlss {
                        dlss.encode_alpha(&mut encoder);
                        self.dlss_drew = Some(if dlss.rr_on() {
                            crate::DlssDrawing::Rr
                        } else if dlss.dlaa() {
                            crate::DlssDrawing::Dlaa
                        } else {
                            crate::DlssDrawing::Dlss
                        });
                        stats.dlss_drawing = self.dlss_drew;
                    }
                } else {
                    // DLSS chosen at the frame's start but not drawn (its
                    // evaluate failed, or it was given up): FSR's RCAS
                    // sharpens this frame, so CAS chosen for DLSS above is
                    // taken back, before the post pass is submitted
                    if was_on && matches!(self.settings.aa, AntiAliasing::Fsr(_)) && (post.sharpen != 0.0 || upscale_sharpen != 0.0) {
                        post.sharpen = 0.0;
                        upscale_sharpen = 0.0;
                        self.queue.write_buffer(&self.post_buffer, 0, bytemuck::bytes_of(&post));
                    }
                    // FSR 3.1 instead of the TAA pass, from the same inputs
                    // (from nothing on the frame DLSS gave up). A lean one,
                    // on the frame MetalFX failed to encode, draws nothing:
                    // the scene is shown as it is, and the next frame's
                    // `follow_metalfx` makes FSR whole
                    if !fsr.lean() {
                        fsr.encode(
                            &self.queue,
                            &mut encoder,
                            &crate::fsr::FrameInputs {
                                motion_reproj: main.motion_reproj,
                                proj: f.proj,
                                jitter: self.taa_jitter,
                                reset: reset || was_on,
                                motion_on: taa_motion_now(),
                                sharpness: self.settings.fsr_sharpness,
                            },
                        );
                    }
                }
                taa.reset = false;
            } else {
                let w = taa.parity;
                let u = taa_uniform(
                    Mat4::from_cols_array_2d(&main.motion_reproj),
                    // a cut frame reprojects through the identity: after a
                    // camera jump the history is another view, so drop it (as
                    // DLSS does)
                    taa.reset || self.prev_view_proj.is_none() || self.motion_cut,
                    world_size,
                    taa_motion_now(),
                    self.taa_jitter,
                );
                self.queue.write_buffer(&taa.buffer, 0, bytemuck::bytes_of(&u));
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("taa"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &taa.history[w],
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
                    pass.set_pipeline(&taa.pipeline);
                    pass.set_bind_group(0, &taa.bind_groups[w], &[]);
                    pass.draw(0..3, 0..1);
                }
                let _ = &taa.layout;
                taa.reset = false;
                taa.parity = 1 - w;
                taa_written = Some(w);
            }
        }
        if let Some(taa) = &self.taa {
            if let Some((fsr, fsr_post)) = &taa.fsr {
                match (&taa.dlss, &taa.metalfx) {
                    (Some((dlss, dlss_post)), _) if dlss_cmds.is_some() => {
                        post_bg = dlss_post;
                        post_src = dlss.output();
                    }
                    (_, Some((metalfx, metalfx_post))) if metalfx_cmds.is_some() => {
                        post_bg = metalfx_post;
                        post_src = metalfx.output();
                    }
                    _ if !fsr.lean() => {
                        post_bg = fsr_post;
                        post_src = fsr.output();
                    }
                    // (a lean FSR that drew nothing: the scene at its own
                    // size, with its own depth)
                    _ => {}
                }
                let upscaled = dlss_cmds.is_some() || metalfx_cmds.is_some() || !fsr.lean();
                if let Some(depth) = fsr.display_depth().filter(|_| upscaled) {
                    post_depth = depth;
                }
            } else if let Some(w) = taa_written {
                post_bg = &taa.post_bgs[w];
                post_src = &taa.history[w];
            }
        }
        // ---- depth of field, on the resolved (and TAA-steady) image,
        // before the glow and the tone mapping (not in probe captures)
        match &f.dof {
            Some(params)
                if dof_targets(
                    &mut self.oom,
                    &mut self.dof,
                    &self.device,
                    &crate::dof::PostInputs {
                        layout: &self.post_layout,
                        sampler: &self.post_sampler,
                        buffer: &self.post_buffer,
                        glow: &self.glow.views[1],
                    },
                    post_size,
                    self.lost.get(),
                ) =>
            {
                let dof = self.dof.as_mut().expect("made by dof_targets");
                post_bg = dof.encode(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    post_src,
                    post_depth,
                    f.proj,
                    post_size,
                    params,
                    HDR_FORMAT,
                    &crate::dof::PostInputs {
                        layout: &self.post_layout,
                        sampler: &self.post_sampler,
                        buffer: &self.post_buffer,
                        glow: &self.glow.views[1],
                    },
                    f.cutout,
                );
            }
            // (refused by a full video memory: the frame goes without it)
            Some(_) => {}
            None => {
                if let Some(dof) = &mut self.dof {
                    dof.release();
                }
            }
        }
        // ---- motion blur, on the resolved image and its depth of field,
        // before the glow, the bloom and the tone mapping (not on a photo,
        // an offline film's frame nor the first frame after a cut)
        match (&f.motion_blur, self.prev_view_proj) {
            (Some(params), Some(prev))
                if self.blur_now
                    && !self.motion_cut
                    && motion_blur_targets(
                        &mut self.oom,
                        &mut self.motion_blur,
                        &self.device,
                        &crate::dof::PostInputs {
                            layout: &self.post_layout,
                            sampler: &self.post_sampler,
                            buffer: &self.post_buffer,
                            glow: &self.glow.views[1],
                        },
                        post_size,
                        self.lost.get(),
                    ) =>
            {
                let motion = motion_view(
                    self.motion_now,
                    &self.targets,
                    self.taa.as_ref(),
                    self.prepass_motion.as_ref().map(|(_, v)| v),
                );
                let blur = self.motion_blur.as_mut().expect("made by motion_blur_targets");
                post_bg = blur.encode(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    post_src,
                    post_depth,
                    motion,
                    &crate::motion_blur::Cameras {
                        view_proj: unjittered_vp,
                        prev_view_proj: prev,
                        proj: f.proj,
                    },
                    post_size,
                    params,
                    HDR_FORMAT,
                    &crate::dof::PostInputs {
                        layout: &self.post_layout,
                        sampler: &self.post_sampler,
                        buffer: &self.post_buffer,
                        glow: &self.glow.views[1],
                    },
                );
            }
            // (refused by a full video memory, or a frame without it)
            (Some(_), _) => {}
            (None, _) => {
                if let Some(blur) = &mut self.motion_blur {
                    blur.release();
                }
            }
        }
        self.prev_view_proj = Some(unjittered_vp);
        self.prev_motion_view = Some((f.proj, f.view));
        // the camera the depth was drawn with, jitter included: unprojected
        // with the still one, a texel's depth lands up to half a texel
        // beside the point drawn there, off the surface of a face seen at
        // an angle (#4869)
        self.last_inv_vp = (fu.proj * fu.view).inverse();
        self.last_curvature = Curvature::new(f.camera_pos, f.curvature);

        // ---- automatic exposure, from the resolved scene and the glow of
        // the last frame, into the post uniforms the glow, the bloom and the
        // tone mapping read
        self.exposure.encode(
            &self.queue,
            &mut encoder,
            &crate::exposure::FrameExposure {
                // (no generateExposure without HDR: the exposure stays 1)
                tone_mapped: !f.sky.no_post && self.settings.hdr,
                hdr: self.settings.hdr,
                hdr_scale: f.sky.hdr_scale,
                // (a cut-out photo's empty background would raise it: the
                // subject keeps the exposure the whole scene gave it;
                // without HDR there is none to keep)
                hold: (snapshot.is_some() || f.exposure_lock || f.cutout) && self.settings.hdr,
                glow: self.glow_drawn,
            },
            &self.post_buffer,
            POST_AUTO_EXPOSURE_OFFSET,
        );
        // the viewfinder's histogram, of the live view only
        if let Some(exposure) = histogram
            && snapshot.is_none()
        {
            self.histogram.encode(&self.queue, &mut encoder, exposure);
        }
        self.glow_drawn = glow_on;
        if glow_on {
            self.glow.encode(&mut encoder, post_bg);
        }
        mark(&mut encoder, MARK_BLOOM_BEGIN);
        // ---- the sun's and the moon's shafts (sun_shafts.rs), into the
        // image the bloom and the tone mapping read (after the exposure,
        // which their mask is measured with, and the glow of faces, which
        // they leave as it is; timed with the bloom). None under a debug
        // view (it replaces the image), on a cut-out photo (its empty
        // background is no sky) or a photo drawn in tiles (each tile's
        // streaks would end at its seams); kept ready while the light is
        // merely out of view.
        let shafts = crate::sun_shafts::strength(f.sun_rays);
        let debug_view = f.debug_glow || f.debug.shadows || f.debug.ambient_occlusion;
        if shafts > 0.0 && !debug_view && !f.cutout && f.photo_tile == Mat4::IDENTITY {
            let post = crate::dof::PostInputs {
                layout: &self.post_layout,
                sampler: &self.post_sampler,
                buffer: &self.post_buffer,
                glow: &self.glow.views[1],
            };
            let ready = shafts_targets(&mut self.oom, &mut self.sun_shafts, &self.device, &post, post_size, self.lost.get());
            let forward = crate::light_tiles::view_forward(f.view);
            if ready
                && let Some(sun) = crate::sun_shafts::sun_on_image(unjittered_vp, forward, f.sun_dir, f.sun_visible)
                && let Some(s) = &self.sun_shafts
                && let Some(bg) = s.encode(&self.device, &self.queue, &mut encoder, post_bg, post_depth, sun, shafts * sun.fade)
            {
                post_bg = bg;
            }
        } else if let Some(s) = &mut self.sun_shafts {
            s.release();
        }
        // ---- bloom, from the image the post pass reads (after the glow,
        // which it leaves as it is; the shafts included)
        if bloom > 0.0 {
            self.bloom.encode(&mut encoder, post_bg);
        }
        mark(&mut encoder, MARK_BLOOM_END);

        let draw_huds = lists.hud_view.is_some() && self.hud_depth.is_some() && snapshot.is_none_or(|s| s.huds);
        if post_size != (self.config.width, self.config.height) {
            let smooth = spatial_upscale;
            if self
                .rlva_scaled
                .as_ref()
                .is_none_or(|scaled| scaled.size() != post_size || scaled.smooth != smooth)
            {
                let format = self.config.format;
                let (scaled, refused) = crate::gpu_alloc::scoped(&self.device, || {
                    crate::rlva::resolution::Scaled::new(&self.device, format, post_size, smooth)
                });
                // refused, it stays for this frame, which fails as a whole:
                // drawn without it, the frame would show the world at a
                // resolution RLVa does not allow
                self.rlva_scaled = Some(scaled);
                first_use(&mut self.oom, "RLVa reduced scene", true, refused && !self.lost.get());
            }
        } else {
            self.rlva_scaled = None;
        }
        let composed_view = self.rlva_scaled.as_ref().map_or(&surface_view, |scaled| &scaled.view);
        let scene_target = if !f.rlva_spheres.is_empty() {
            let format = self.config.format;
            let spheres = self
                .rlva_spheres
                .get_or_insert_with(|| crate::rlva::Spheres::new(&self.device, format));
            if spheres.needs_targets(post_size) {
                // refused, they stay for this frame, which fails as a
                // whole: drawn without them, it would show what the
                // spheres hide
                let device = &self.device;
                let (_, refused) = crate::gpu_alloc::scoped(device, || {
                    spheres.prepare(device, post_size, format);
                });
                first_use(&mut self.oom, "RLVa vision spheres", true, refused && !self.lost.get());
            }
            spheres.prepare(&self.device, post_size, format)
        } else {
            self.rlva_spheres = None;
            composed_view
        };
        // the catalogue's pictures: made on their first request, let go
        // after a while without one
        match &f.look_thumbs {
            Some(_) => {
                let format = self.config.format;
                if self.look_thumbs.as_ref().is_none_or(|t| t.format != format) {
                    if let Some(old) = self.look_thumbs.take() {
                        old.free(&mut self.egui);
                    }
                    if self.oom.extras_ready(Instant::now()) {
                        let device = &self.device;
                        let egui = &mut self.egui;
                        let (thumbs, refused) =
                            crate::gpu_alloc::scoped(device, || crate::look_thumbs::LookThumbs::new(device, egui, format));
                        if first_use(&mut self.oom, "photo filter pictures", false, refused && !self.lost.get()) {
                            thumbs.free(&mut self.egui);
                        } else {
                            self.look_thumbs = Some(thumbs);
                        }
                    }
                }
                if let Some(thumbs) = &mut self.look_thumbs {
                    thumbs.idle = 0;
                }
            }
            None => {
                if let Some(thumbs) = &mut self.look_thumbs {
                    thumbs.idle += 1;
                    if thumbs.idle > crate::look_thumbs::KEEP_FRAMES
                        && let Some(old) = self.look_thumbs.take()
                    {
                        old.free(&mut self.egui);
                    }
                }
            }
        }
        // a still for them is taken from the look's input: without a look,
        // one that changes nothing routes the frame through it
        let capture = f
            .look_thumbs
            .as_ref()
            .and_then(|t| t.capture)
            .filter(|_| self.look_thumbs.is_some());
        let pass_through;
        // the photo's look: the post pass and SMAA draw into its input,
        // and its passes into the frame
        let look = match f.look.as_ref().filter(|look| look.layers.iter().any(|l| !l.ops.is_empty())) {
            Some(look) => Some(look),
            None if capture.is_some() => {
                pass_through = crate::looks::PhotoLook::pass_through(post_size);
                Some(&pass_through)
            }
            None => None,
        };
        if look.is_some() {
            let format = self.config.format;
            let looks = self.looks.get_or_insert_with(|| crate::looks::Looks::new(&self.device));
            if !looks.needs_targets(format, post_size) {
                looks.prepare(&self.device, format, post_size);
            } else if self.oom.extras_ready(Instant::now()) {
                let device = &self.device;
                let (_, refused) = crate::gpu_alloc::scoped(device, || looks.prepare(device, format, post_size));
                if first_use(&mut self.oom, "photo look", false, refused && !self.lost.get()) {
                    // (no input: the frame is drawn without the look)
                    looks.release();
                }
            } else {
                // waiting: images of another size or format are not drawn
                // through (no input: the frame goes without the look)
                looks.release();
            }
        } else if let Some(looks) = &mut self.looks
            && f.look_thumbs.is_none()
        {
            // (kept while the filters catalogue shows: its stills go
            // through them every few seconds, see `pass_through` above)
            looks.idle();
        }
        let looks = look.and(self.looks.as_ref()).and_then(|looks| Some((looks, looks.input()?)));
        let post_target = looks.map_or(scene_target, |(_, input)| input);
        // the selection outline is drawn only when its images exist (an
        // outline refused by a full video memory is not): the frame's last
        // timestamp goes to whichever pass really ends it
        let draws_selection = rg.select_faces.1 > 0 && self.selection.is_some();
        let draws_solid_outlines = (rg.select_outline_root.1 > 0 || rg.select_outline_child.1 > 0) && self.prim_outlines.is_some();
        let draws_transparent_outlines = !world_outline_layers.is_empty() && self.transparent_prim_outlines.is_some();
        let draws_prim_outlines = draws_solid_outlines || draws_transparent_outlines;
        let draws_part = rg.part_faces.1 > 0 && self.part_lit && self.part.is_some() && self.part_depth.is_some();
        let draws_fit = self.fit_lit && rg.fit_garment.1 > 0 && rg.fit_body.1 > 0 && self.fit_clip.is_some();
        // ---- post (tonemap) to the swapchain
        {
            let ts = match (&self.timer, timer_slot) {
                (Some(t), Some(_)) if !draw_huds && !draws_selection && !draws_prim_outlines && !draws_part && !draws_fit => {
                    Some(wgpu::RenderPassTimestampWrites {
                        query_set: &t.query_set,
                        beginning_of_pass_write_index: None,
                        end_of_pass_write_index: Some(1),
                    })
                }
                _ => None,
            };
            // with SMAA the post pass fills its gamma-encoded input image
            let (post_view, post_pipe, post_ts, smaa_ts) = match &self.smaa_targets {
                Some(st) => (&st.ldr, &self.smaa.post_ldr, None, ts),
                None => (post_target, &self.pipelines.post, ts, None),
            };
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("post"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: post_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: post_ts,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(post_pipe);
                pass.set_bind_group(0, post_bg, &[]);
                pass.set_bind_group(1, self.bloom.post_bg(), &[]);
                pass.draw(0..3, 0..1);
            }
            if let Some(st) = &self.smaa_targets {
                self.smaa.encode(&mut encoder, st, post_target, smaa_ts);
            }
            if let Some(thumbs) = &mut self.look_thumbs {
                if let (Some(rect), Some((_, input))) = (capture, looks) {
                    thumbs.capture(&self.device, &self.queue, &mut encoder, input, post_depth, rect, f.proj);
                }
                if let Some((slot, look)) = f.look_thumbs.as_ref().and_then(|t| t.draw.as_ref()) {
                    calls.set(calls.get() + thumbs.draw(&self.device, &self.queue, &mut encoder, *slot, look));
                }
            }
            if let (Some((looks, _)), Some(look)) = (looks, look) {
                let depth = crate::looks::LookDepth {
                    view: post_depth,
                    proj: f.proj,
                };
                let passes = looks.encode(&self.device, &self.queue, &mut encoder, look, scene_target, Some(depth));
                calls.set(calls.get() + passes);
            }
        }

        if let Some(debug) = &self.motion_debug {
            let motion = motion_view(
                self.motion_now,
                &self.targets,
                self.taa.as_ref(),
                self.prepass_motion.as_ref().map(|(_, v)| v),
            );
            debug.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                motion,
                &self.targets.depth_ss,
                Mat4::from_cols_array_2d(&main.motion_reproj),
                world_size,
                scene_target,
            );
            calls.set(calls.get() + 1);
        }

        let final_timestamp = |last: bool| match (&self.timer, timer_slot) {
            (Some(t), Some(_)) if last => Some(wgpu::RenderPassTimestampWrites {
                query_set: &t.query_set,
                beginning_of_pass_write_index: None,
                end_of_pass_write_index: Some(1),
            }),
            _ => None,
        };
        let draw_prim_outlines = |encoder: &mut wgpu::CommandEncoder,
                                  outlines: &crate::selection::PrimOutlines,
                                  depth: &wgpu::TextureView,
                                  target: &wgpu::TextureView,
                                  group: &wgpu::BindGroup,
                                  root,
                                  child,
                                  last: bool| {
            let mut pass = outlines.begin_mask(encoder, depth);
            bind_mesh(&mut pass, group);
            draw(&mut pass, &self.pipelines.prim_outline_root, root);
            draw(&mut pass, &self.pipelines.prim_outline_child, child);
            drop(pass);
            let timestamps = final_timestamp(last);
            outlines.encode(&self.queue, encoder, target, f.selection_scale, timestamps);
            calls.set(calls.get() + 1);
        };
        let draw_transparent_outlines = |encoder: &mut wgpu::CommandEncoder,
                                         outlines: &crate::selection::PrimOutlines,
                                         depth: &wgpu::TextureView,
                                         target: &wgpu::TextureView,
                                         group: &wgpu::BindGroup,
                                         layers: &[OutlineLayer],
                                         last: bool| {
            outlines.update(&self.queue, f.selection_scale, target);
            let mut chunks = layers.chunks(4).peekable();
            while let Some(chunk) = chunks.next() {
                let mut pass = outlines.begin_transparent(encoder, depth, lists.selection_occlusion);
                bind_mesh(&mut pass, group);
                let [mut left, mut top, mut right, mut bottom] = [outlines.size[0], outlines.size[1], 0, 0];
                for (layer, pipes) in chunk.iter().zip(&self.pipelines.transparent_prim_outlines) {
                    let [x, y, w, h] = layer.scissor;
                    pass.set_scissor_rect(x, y, w, h);
                    left = left.min(x);
                    top = top.min(y);
                    right = right.max(x + w);
                    bottom = bottom.max(y + h);
                    for (pipe, range) in pipes.iter().zip(layer.roles) {
                        draw(&mut pass, pipe, range);
                    }
                }
                drop(pass);
                outlines.composite(
                    encoder,
                    target,
                    final_timestamp(last && chunks.peek().is_none()),
                    [left, top, right - left, bottom - top],
                );
                calls.set(calls.get() + 1);
            }
        };
        let world_outlines_last = !draw_huds && !draws_selection && !draws_part && !draws_fit;
        let world_outline_depth = if lists.selection_occlusion {
            &self.targets.depth_ss
        } else {
            post_depth
        };
        if draws_solid_outlines && let Some(outlines) = &self.prim_outlines {
            draw_prim_outlines(
                &mut encoder,
                outlines,
                world_outline_depth,
                scene_target,
                &self.groups.b,
                rg.select_outline_root,
                rg.select_outline_child,
                world_outlines_last && !draws_transparent_outlines,
            );
        }
        if draws_transparent_outlines && let Some(outlines) = &self.transparent_prim_outlines {
            draw_transparent_outlines(
                &mut encoder,
                outlines,
                world_outline_depth,
                scene_target,
                &self.groups.b,
                &world_outline_layers,
                world_outlines_last,
            );
        }
        if rg.select_faces.1 > 0
            && let Some(selection) = &self.selection
        {
            let mut pass = selection.begin_mask(&mut encoder, post_depth);
            bind_mesh(&mut pass, &self.groups.b);
            draw(&mut pass, &self.pipelines.selection_mask, rg.select_faces);
            drop(pass);
            let timestamps = match (&self.timer, timer_slot) {
                (Some(t), Some(_)) if !draw_huds && !draws_part && !draws_fit => Some(wgpu::RenderPassTimestampWrites {
                    query_set: &t.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
                _ => None,
            };
            selection.encode(&mut encoder, scene_target, timestamps);
            calls.set(calls.get() + 2);
        }

        // Resolve subject coverage against private depth. Without depth
        // writes the last visited face wins, including the body behind a
        // visible unrigged Blend attachment. The scene depth stays intact.
        let part_depth = self.part_depth.as_ref().filter(|_| draws_part || self.part_pick_px.is_some());
        if let Some(depth) = part_depth {
            encoder.copy_texture_to_texture(
                post_depth.texture().as_image_copy(),
                depth.texture().as_image_copy(),
                depth.texture().size(),
            );
        }
        if rg.part_faces.1 > 0
            && let Some(depth) = part_depth
            && let Some((px, tag)) = self.part_pick_px
            && let Some(view) = self.part_pick.begin([post_size.0, post_size.1], px, tag)
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("poser part pick"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            // the cursor's pixel alone is read: only it is rasterized
            pass.set_scissor_rect(px[0], px[1], 1, 1);
            bind_mesh(&mut pass, &self.groups.b);
            draw(&mut pass, &self.pipelines.part_pick, rg.part_faces);
            drop(pass);
            self.part_pick.encode_copy(&mut encoder);
            calls.set(calls.get() + 1);
        }

        if rg.part_faces.1 > 0
            && self.part_lit
            && let Some(depth) = part_depth
            && let Some(part) = &self.part
        {
            let mut pass = part.begin_mask(&mut encoder, depth);
            bind_mesh(&mut pass, &self.groups.b);
            draw(&mut pass, &self.pipelines.part_mask, rg.part_faces);
            drop(pass);
            let timestamps = match (&self.timer, timer_slot) {
                (Some(t), Some(_)) if !draw_huds && !draws_fit => Some(wgpu::RenderPassTimestampWrites {
                    query_set: &t.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
                _ => None,
            };
            part.encode(&mut encoder, scene_target, timestamps);
            calls.set(calls.get() + 2);
        }

        // LiveMesh's Fit lab: where the body pokes through the garment
        if draws_fit && let Some(fit) = &self.fit_clip {
            let mut pass = fit.begin_garment(&mut encoder);
            bind_mesh(&mut pass, &self.groups.b);
            draw(&mut pass, &self.pipelines.fit_garment, rg.fit_garment);
            drop(pass);
            let mut pass = fit.begin_body(&mut encoder, post_depth);
            bind_mesh(&mut pass, &self.groups.b);
            draw(&mut pass, &self.pipelines.fit_body, rg.fit_body);
            drop(pass);
            let timestamps = match (&self.timer, timer_slot) {
                (Some(t), Some(_)) if !draw_huds => Some(wgpu::RenderPassTimestampWrites {
                    query_set: &t.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
                _ => None,
            };
            fit.encode(&self.device, &mut encoder, scene_target, post_depth, timestamps);
            calls.set(calls.get() + 3);
        }

        if let Some(effects) = &mut self.rlva_spheres {
            let passes = effects.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                post_depth,
                unjittered_vp.inverse(),
                post_size,
                &f.rlva_spheres,
                composed_view,
            );
            calls.set(calls.get() + passes as u32);
        }
        if let Some(scaled) = &self.rlva_scaled {
            scaled.encode(&self.queue, &mut encoder, &surface_view, upscale_sharpen);
            calls.set(calls.get() + 1);
        }

        // frame generation: the scene before the interface
        if let Some(fg) = &mut self.frame_gen
            && snapshot.is_none()
            && !external_output
            && self
                .ui_blur
                .as_ref()
                .map_or(surface_tex.texture(), |blur| &blur.source)
                .usage()
                .contains(wgpu::TextureUsages::COPY_SRC)
        {
            let scene_tex = self.ui_blur.as_ref().map_or(surface_tex.texture(), |blur| &blur.source);
            fg.encode(
                &self.device,
                &self.queue,
                &mut encoder,
                crate::frame_gen::FrameInputs {
                    index,
                    scene: scene_tex,
                    depth: self.targets.ao_depth.as_ref().map_or(&self.targets.depth_ss, |(_, view)| view),
                    motion: motion_view(
                        self.motion_now,
                        &self.targets,
                        self.taa.as_ref(),
                        self.prepass_motion.as_ref().map(|(_, v)| v),
                    ),
                    render_size: world_size,
                    reproj: Mat4::from_cols_array_2d(&main.motion_reproj),
                    proj: f.proj,
                    jitter: self.taa_jitter,
                    reset: self.motion_cut,
                    camera_pos: f.camera_pos,
                    view: f.view,
                    time: f.time,
                },
            );
        }

        let mut capture = None;

        prof.mark("post");
        // ---- DLSS frame generation (dlss_fg.rs): the window's image
        // before the interface. Only for a frame DLSS drew,
        // and not under a modal's blur (the image before the interface is
        // not blurred: all of it would differ, as if interface)
        // (sl-ngx's presenter for Reflex alone is handed the real frames
        // only: nothing is generated, `fg_on` false)
        let fg_frame = (fg_held.is_some() || (fg_presented && fg_on)) && dlss_cmds.is_some() && self.ui_blur.is_none();
        if fg_frame {
            if let Some(fg) = &self.fg {
                fg.copy_hudless(&self.device, &mut encoder, &surface_view);
            }
            prof.mark("fg hudless");
        } else if let Some(fg) = &mut self.fg {
            fg.broken();
        }
        // Windows' frame generation: the window's image before the
        // interface, copied as it is (same format, same size), under the
        // same conditions
        #[cfg(windows)]
        let fg_hudless = match &surface_tex {
            FrameTarget::Surface(t)
                if fg_on
                    && self.fg_hold == 0
                    && dlss_cmds.is_some()
                    && self.ui_blur.is_none()
                    && self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) =>
            {
                let (size, format) = (t.texture.size(), t.texture.format());
                let apart = crate::dlss_fg::interface_apart();
                if self.fg_hudless.as_ref().is_none_or(|h| !h.fits(size, format, apart)) && self.fg_hudless_refused != Some(size) {
                    // checked apart: refused, frame generation is off at
                    // this size and the frame presents (the old image once
                    // Streamline is through with it: `fg_hudless_drop`,
                    // field by field as the frame's closures borrow `self`)
                    if let Some(old) = self.fg_hudless.take() {
                        crate::dlss::after_streamline(&self.queue, old);
                    }
                    let (made, refused) =
                        crate::gpu_alloc::scoped(&self.device, || crate::dlss_fg::Interface::new(&self.device, size, format, apart));
                    if self.memory_refused(refused) {
                        log::warn!(
                            "DLSS frame generation: the video memory refused the images before and of the interface: off at this size"
                        );
                        self.fg_hudless_refused = Some(size);
                    } else {
                        (self.fg_hudless, self.fg_hudless_refused) = (Some(made), None);
                    }
                }
                self.fg_hudless.as_ref().is_some_and(|h| {
                    h.copy_hudless(&mut encoder, &t.texture);
                    true
                })
            }
            _ => false,
        };
        // ---- egui: its meshes, and what it painted for the world (name
        // tags, floating texts), which the HUD attachments cover
        let mut extra_cmds = Vec::new();
        let mut window_glass = false;
        let mut meshes_uploaded = false;
        // a loss reported since the frame began: the interface waits for
        // the new renderer (no glass, previews or labels made for it); one
        // that comes later is taken at the upload below (#3844)
        if self.lost.get() {
            ui = None;
        }
        let mut ui_lost = false;
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: ui.as_ref().map_or(1.0, |ui| ui.pixels_per_point),
        };
        if let Some(ui) = &mut ui {
            let size = sd.size_in_pixels;
            let scale = ui.pixels_per_point;
            let glass_supported = self.ui_blur.is_some() || self.config.usage.contains(wgpu::TextureUsages::COPY_SRC);
            let (labels, rest) = ui.primitives.split_at_mut(labels_end);
            // the labels show the scene alone, blurred where they are; the
            // windows show it with its labels and the HUD attachments
            let label_glass = crate::ui_glass::bounds(labels, scale, size).filter(|_| glass_supported);
            window_glass = glass_supported && crate::ui_glass::requested(rest);
            if label_glass.is_some() || window_glass {
                if !self.ui_glass.as_ref().is_some_and(|glass| glass.matches(size, scale)) {
                    if let Some(old) = self.ui_glass.take() {
                        old.free(&mut self.egui);
                    }
                    let now = Instant::now();
                    if self.ui_targets_backoff.ready(now) {
                        let format = self.config.format;
                        let egui = &mut self.egui;
                        let (glass, refused) = crate::gpu_alloc::scoped(&self.device, || {
                            crate::ui_glass::Glass::new(&self.device, egui, format, size, scale)
                        });
                        if self.memory_refused(refused) || crate::gpu_alloc::ui_targets_refused(size) {
                            log::warn!("interface glass: out of video memory, the windows go without it for now");
                            glass.free(&mut self.egui);
                            self.ui_targets_backoff.failed(now);
                        } else {
                            // (the labels' copy below may still be refused)
                            self.ui_targets_backoff.made();
                            self.ui_glass = Some(glass);
                        }
                    }
                }
            } else if let Some(old) = self.ui_glass.take() {
                old.free(&mut self.egui);
            }
            // the labels' copy, made on its first use: checked that once,
            // not on every frame that shows it
            if label_glass.is_some()
                && let Some(glass) = self.ui_glass.as_mut().filter(|glass| !glass.has_under())
            {
                let egui = &mut self.egui;
                let (_, refused) = crate::gpu_alloc::scoped(&self.device, || glass.make_under(&self.device, egui));
                if self.memory_refused(refused)
                    && let Some(old) = self.ui_glass.take()
                {
                    log::warn!("interface glass: out of video memory, the labels go without it for now");
                    old.free(&mut self.egui);
                    self.ui_targets_backoff.failed(Instant::now());
                }
            }
            match (label_glass, &mut self.ui_glass) {
                (Some(area), Some(glass)) => {
                    let scene = self.ui_blur.as_ref().map_or(surface_tex.texture(), |blur| &blur.source);
                    let texture = glass.encode_under(&self.device, &mut self.egui, &mut encoder, scene, area);
                    glass.resolve(labels, scale, texture);
                }
                _ => crate::ui_glass::skip(labels),
            }
            match &self.ui_glass {
                Some(glass) if window_glass => glass.resolve(rest, scale, glass.texture),
                _ => crate::ui_glass::skip(rest),
            }
            if self.label_depth.enabled() {
                // the labels leave egui-wgpu's hands: drawn below behind
                // what the scene has in front of them
                self.label_depth.prepare(
                    &self.device,
                    &self.queue,
                    &self.targets.depth_ss,
                    labels,
                    &crate::label_depth::LabelView {
                        view_proj: unjittered_vp,
                        pixels_per_point: scale,
                        size,
                        jitter: depth_jitter,
                    },
                );
            } else {
                crate::label_depth::skip(labels);
            }
            crate::second_view::replace(&mut ui.primitives, self.second_view_texture());
            self.previews.render(
                crate::preview::Shower::Viewer,
                &self.device,
                &self.queue,
                &mut encoder,
                &mut self.egui,
                &mut ui.primitives,
                scale,
            );
            crate::look_thumbs::resolve(self.look_thumbs.as_ref(), &mut ui.primitives);
            // right before the upload, after the glass, labels and previews
            // that can find a loss first; and the upload itself guarded, as
            // its staging writes can be the call that finds it (#3844)
            let (egui, device, queue, lost) = (&mut self.egui, &self.device, &self.queue, &self.lost);
            let demo_loss = crate::device_lost::demo_upload_loss(index);
            let uploaded = (!lost.get())
                .then(|| {
                    crate::device_lost::ui_upload_guarded(lost, || {
                        if demo_loss {
                            // AURORA_DEMO_GPU_LOST_UPLOAD: lost here, after the checks
                            log::error!("GPU device lost (Unknown): AURORA_DEMO_GPU_LOST_UPLOAD at frame {index}");
                            lost.set_by("demo");
                            device.destroy();
                        }
                        egui.update_buffers(device, queue, &mut encoder, &ui.primitives, &sd)
                    })
                })
                .flatten();
            match uploaded {
                Some(cmds) => {
                    extra_cmds = cmds;
                    meshes_uploaded = crate::ui_frame::meshes_uploaded(&ui.primitives);
                }
                None => ui_lost = true,
            }
        }
        if ui_lost {
            ui = None;
        }
        let draw_ui = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, primitives: &[egui::ClippedPrimitive]| {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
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
            let mut pass = pass.forget_lifetime();
            let jobs = crate::ui_frame::paint_jobs(primitives, meshes_uploaded);
            self.egui.render(&mut pass, &jobs, &sd);
        };
        if !self.label_depth.enabled() {
            // AURORA_LABEL_OCCLUSION=0: over the scene, by egui-wgpu
            if labels_end > 0
                && let Some(ui) = &mut ui
            {
                draw_ui(&mut encoder, &surface_view, &ui.primitives[..labels_end]);
                // egui starts its mesh-buffer iterators at zero on each
                // render. Empty clips advance them without drawing the
                // labels a second time with the rest of the interface.
                for primitive in &mut ui.primitives[..labels_end] {
                    primitive.clip_rect = egui::Rect::NOTHING;
                }
            }
        } else if labels_end > 0 && ui.is_some() && self.label_depth.any() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world labels"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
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
            self.label_depth.render(&mut pass, &self.egui);
        }
        if !f.rlva_overlays.is_empty() {
            self.rlva_overlays
                .get_or_insert_with(|| crate::rlva::overlay::Overlays::new(&self.device, self.config.format, &self.tex_layout))
                .encode(&self.queue, &mut encoder, &surface_view, &scene.textures, &f.rlva_overlays);
            calls.set(calls.get() + 1);
        } else {
            self.rlva_overlays = None;
        }
        // Vision restrictions also apply to photos without the viewer UI.
        if wanted == Some(Capture::Scene) {
            let source = self.ui_blur.as_ref().map_or(surface_tex.texture(), |blur| &blur.source);
            capture = self.encode_capture(&mut encoder, source, false);
        } else if matches!(wanted, Some(Capture::Film(_, None, _))) && self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            // a live film's frame: the same view, read back without a wait
            let source = self.ui_blur.as_ref().map_or(surface_tex.texture(), |blur| &blur.source);
            let bgra = matches!(
                source.format(),
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
            );
            self.film_reads.encode(&self.device, &mut encoder, source, bgra, f.cutout);
        }
        // the Director's keyframe thumbnail: the same view, read back later
        if let Some(tag) = thumbnail
            && snapshot.is_none()
            && self.config.usage.contains(wgpu::TextureUsages::COPY_SRC)
        {
            let source = self.ui_blur.as_ref().map_or(surface_tex.texture(), |blur| &blur.source);
            let (width, height, format) = (self.config.width, self.config.height, source.format());
            self.thumbnails
                .encode(&self.device, &mut encoder, source, width, height, format, tag);
        }
        let draws_hud_selection = draw_huds && hud_select_faces_range.1 > 0 && self.hud_selection.is_some();
        let draws_hud_solid = draw_huds && (hud_outline_root.1 > 0 || hud_outline_child.1 > 0) && self.hud_prim_outlines.is_some();
        let draws_hud_transparent = draw_huds && !hud_outline_layers.is_empty() && self.hud_transparent_prim_outlines.is_some();
        let draws_hud_outlines = draws_hud_solid || draws_hud_transparent;
        // HUDs retain their original texture colors and never inherit world
        // depth, fog, shadows, exposure or post effects (render_hud_attachments).
        if draw_huds && let Some((_, _, depth)) = &self.hud_depth {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("HUD attachments"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: match (&self.timer, timer_slot) {
                    (Some(t), Some(_)) if !draws_hud_selection && !draws_hud_outlines => Some(wgpu::RenderPassTimestampWrites {
                        query_set: &t.query_set,
                        beginning_of_pass_write_index: None,
                        end_of_pass_write_index: Some(1),
                    }),
                    _ => None,
                },
                occlusion_query_set: None,
                multiview_mask: None,
            });
            bind_mesh(&mut pass, &self.groups.refl[5]);
            draw(&mut pass, &self.pipelines.hud_opaque, hud_opaque_range);
            draw(&mut pass, &self.pipelines.hud_blend, hud_blend_range);
            draw(&mut pass, &self.pipelines.hud_debug_red, hud_debug_red_range);
            draw(&mut pass, &self.pipelines.hud_debug_blue, hud_debug_blue_range);
            draw_selection_wire(
                &mut pass,
                &self.pipelines.hud_select_wire,
                hud_wire_child,
                hud_wire_root,
                [self.config.width, self.config.height],
            );
        }
        // the HUD faces' pattern, whatever "Show highlight" says (as the world's
        // in the scene pass); only when
        // the HUD pass ran, which clears the HUD depth. With the halo off this pass
        // carries no timestamp, so its time is not in the GPU total.
        if draw_huds
            && hud_select_pattern_range.1 > 0
            && let Some((_, _, depth)) = &self.hud_depth
        {
            let mut pass = crate::selection::begin_pattern(&mut encoder, &surface_view, depth);
            bind_mesh(&mut pass, &self.groups.refl[5]);
            draw(&mut pass, &self.pipelines.selection_pattern, hud_select_pattern_range);
            drop(pass);
            calls.set(calls.get() + 1);
        }
        if draws_hud_solid && let (Some(outlines), Some((_, _, depth))) = (&self.hud_prim_outlines, &self.hud_depth) {
            draw_prim_outlines(
                &mut encoder,
                outlines,
                depth,
                &surface_view,
                &self.groups.refl[5],
                hud_outline_root,
                hud_outline_child,
                !draws_hud_selection && !draws_hud_transparent,
            );
        }
        if draws_hud_transparent && let (Some(outlines), Some((_, _, depth))) = (&self.hud_transparent_prim_outlines, &self.hud_depth) {
            draw_transparent_outlines(
                &mut encoder,
                outlines,
                depth,
                &surface_view,
                &self.groups.refl[5],
                &hud_outline_layers,
                !draws_hud_selection,
            );
        }
        if draws_hud_selection && let (Some(selection), Some((_, _, depth))) = (&self.hud_selection, &self.hud_depth) {
            let mut pass = selection.begin_mask(&mut encoder, depth);
            bind_mesh(&mut pass, &self.groups.refl[5]);
            draw(&mut pass, &self.pipelines.selection_mask, hud_select_faces_range);
            drop(pass);
            let timestamps = match (&self.timer, timer_slot) {
                (Some(t), Some(_)) => Some(wgpu::RenderPassTimestampWrites {
                    query_set: &t.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
                _ => None,
            };
            selection.encode(&mut encoder, &surface_view, timestamps);
            calls.set(calls.get() + 2);
        }
        if let (Some(t), Some(slot)) = (&self.timer, timer_slot) {
            encoder.resolve_query_set(&t.query_set, 0..GPU_TIMESTAMPS, &t.resolve, 0);
            encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.readback[slot].0, 0, GPU_TIMESTAMPS as u64 * 8);
        }
        // ---- egui: the rest of the interface, over the HUD attachments
        if let Some(ui) = &mut ui {
            if window_glass && let Some(glass) = &self.ui_glass {
                let scene = self.ui_blur.as_ref().map_or(surface_tex.texture(), |blur| &blur.source);
                glass.encode(&mut encoder, scene);
            }
            if let (Some(boundary), Some(blur)) = (blur_boundary, &self.ui_blur) {
                draw_ui(&mut encoder, &surface_view, &ui.primitives[..boundary]);
                blur.encode(&mut encoder, &present_view);
                // egui starts its mesh-buffer iterators at zero on each render.
                // Empty clips advance them without drawing the lower layers a
                // second time. Buffers and texture uploads remain shared.
                for primitive in &mut ui.primitives[..boundary] {
                    primitive.clip_rect = egui::Rect::NOTHING;
                }
                draw_ui(&mut encoder, &present_view, &ui.primitives);
            } else {
                draw_ui(&mut encoder, &surface_view, &ui.primitives);
            }
        }

        prof.mark("egui");
        // after every pass that read this frame's matrices; without a
        // reader of the motion (GTAO off or from the depth, no TAA) no copy runs
        if self.motion_now {
            self.motion_history.encode(&self.device, &mut encoder, &scene);
        }
        if wanted == Some(Capture::Full) {
            capture = self.encode_capture(&mut encoder, surface_tex.texture(), false);
        } else if let (Some(step), Some(_)) = (self.cube_step, snapshot) {
            // a face of a 360° capture stays on the GPU: copied into its
            // layer of the cube, never read back
            let (size, format) = (self.config.width, surface_tex.texture().format());
            if self.cube.as_ref().is_none_or(|cube| !cube.fits(size, format)) {
                self.cube = crate::equirect::CubeTarget::new(&self.device, size, format);
            }
            if let Some(cube) = &mut self.cube {
                cube.add_face(&mut encoder, surface_tex.texture(), step);
            }
        } else if let (Some(_), Some(shutter)) = (snapshot, self.shutter_now) {
            // a sub-frame of an offline frame with a shutter: added to the
            // sum; the last writes the average and is read back as below
            let texture = surface_tex.texture();
            if shutter_target(
                &mut self.oom,
                &mut self.shutter,
                &self.device,
                (texture.width(), texture.height()),
                self.lost.get(),
            ) {
                let accum = self.shutter.as_mut().expect("made by shutter_target");
                accum.encode(&self.device, &self.queue, &mut encoder, texture, shutter);
            }
            if shutter.last() {
                let bgra = matches!(
                    texture.format(),
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                );
                self.film_reads.encode(&self.device, &mut encoder, texture, bgra, f.cutout);
            }
        } else if snapshot.is_some() && self.film_reads.carried() {
            // an offline render's frame, drawn at its size: read back
            // without a wait, answered by a later frame
            let texture = surface_tex.texture();
            let bgra = matches!(
                texture.format(),
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
            );
            self.film_reads.encode(&self.device, &mut encoder, texture, bgra, f.cutout);
        } else if snapshot.is_some() {
            capture = self.encode_capture(&mut encoder, surface_tex.texture(), true);
        }
        // finish() validates, tracks and encodes every command of its
        // encoder: the three run at once (wgpu-core only takes a shared
        // lock there), two on the helper threads and one here, then are
        // submitted in frame order. The scene's encoder, the longest, is
        // the one finished here: handed to a helper, the frame also waited
        // for that helper to wake up, for the few commands of the last
        // encoder (finish 0.56 -> 0.51 ms, 1.9 -> 1.6 ms in the longest
        // frame of a second)
        // ---- DLSS frame generation: the image as shown, then the frame
        // between the last and this one, last in the frame (its commands
        // follow the encoder's, which leaves its inputs in their layouts)
        let mut fg_cmds = Vec::new();
        let mut fg_generated = false;
        let mut fg_ran = false;
        // (its GPU time from here to its last command, after the frame's
        // last timestamp: `GpuTimer::fg_query`, with the marks)
        #[cfg(windows)]
        let fg_windows = !self.external && fg_on;
        #[cfg(not(windows))]
        let fg_windows = false;
        let fg_timed = fg_frame || fg_held.is_some() || fg_presented || fg_windows;
        let fg_timer_slot = match (&self.timer, timer_slot) {
            (Some(t), Some(slot)) => {
                let timed = t.marks && fg_timed;
                t.slot_fg[slot].set(timed);
                if timed {
                    encoder.write_timestamp(&t.fg_query, 0);
                }
                timed.then_some(slot)
            }
            _ => None,
        };
        if fg_frame
            && let Some(fg) = &mut self.fg
            && let Some((dlss, _)) = self.taa.as_mut().and_then(|t| t.dlss.as_mut())
        {
            fg.copy_back(&self.device, &mut encoder, &present_view);
            let reset = !fg.chained(index);
            match dlss.generate(&mut encoder, &fg.hudless, &fg.out, reset) {
                Ok((commands, generated)) => {
                    fg_ran = true;
                    fg.runs += 1;
                    fg.generated += u64::from(generated);
                    fg_generated = generated;
                    if fg.runs == 1 || fg.runs.is_multiple_of(600) {
                        log::info!(
                            "DLSS frame generation: {} runs, {} frames generated; presented {} generated, {} real; {} not taken by the presenter",
                            fg.runs,
                            fg.generated,
                            fg.presented_generated,
                            fg.presented_real,
                            fg.not_taken
                        );
                        // (sl-ngx's presenter's own numbers)
                        #[cfg(all(feature = "dlss", target_os = "linux"))]
                        if let Some(line) = self.fg_presenter.as_ref().and_then(|p| p.stats_line()) {
                            log::info!("DLSS frame generation: {line}");
                        }
                        // (and its pace before the input: dlss.rs `present_pace`)
                        #[cfg(all(feature = "dlss", target_os = "linux"))]
                        if let Some(st) = self.fg_presenter.as_ref().and_then(|p| p.pace_stats()) {
                            log::info!(
                                "DLSS frame generation: the presenter's pace {}, {} frames paced, {} timed out; frames queued \
                                 {:.2} ms, the presenter idle {:.2} ms, waiting on the GPU {:.2} ms",
                                if st.pacing != 0 { "on" } else { "off" },
                                st.paced_frames,
                                st.pace_timeouts,
                                st.queued_ms,
                                st.idle_ms,
                                st.ready_wait_ms
                            );
                        }
                    }
                    fg_cmds.push(commands);
                }
                Err(e) => {
                    fg.broken();
                    if fg.runs == 0 || fg.runs.is_multiple_of(600) {
                        log::error!("DLSS frame generation failed after {} runs: {e}", fg.runs);
                    }
                }
            }
            prof.mark("fg");
        }
        // the window image of the frame's start takes the generated frame,
        // under the real frame's interface, or the real one when none was made
        if let (Some(held), Some(fg)) = (&fg_held, &mut self.fg) {
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DLSS FG present"),
            });
            fg.present_into(&self.device, &mut encoder, &held.texture, fg_generated);
            fg_cmds.push(encoder.finish());
            if fg_ran {
                fg_cmds.extend(fg.encode_dump(&self.device));
            }
        }
        // with sl-ngx's presenter, the generated frame under the real
        // frame's interface into the slot's, then both left for it to read
        if fg_presented && let Some(fg) = &mut self.fg {
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DLSS FG for the presenter"),
            });
            if fg_generated && let Some(shown) = fg.shown() {
                fg.present_into(&self.device, &mut encoder, shown, true);
            }
            fg.for_presenter(&mut encoder, fg_generated);
            fg_cmds.push(encoder.finish());
            if fg_ran {
                fg_cmds.extend(fg.encode_dump(&self.device));
            }
        }
        // Windows' frame generation: the interface alone drawn from the
        // frame as shown, then it and the image before the interface
        // tagged and the present's options, after the frame's commands
        // (off without them; its memory kept while the setting is on)
        #[cfg(windows)]
        let fg_interface = match (&surface_tex, &self.fg_hudless) {
            (FrameTarget::Surface(t), Some(interface)) if fg_hudless => {
                interface.encode_ui(&mut encoder, &t.texture);
                Some(interface)
            }
            _ => None,
        };
        #[cfg(windows)]
        if !self.external
            && let Some((dlss, _)) = self.taa.as_mut().and_then(|t| t.dlss.as_mut())
            && let Some(commands) = dlss.fg_present(
                &mut encoder,
                fg_interface.map(|i| i.hudless()),
                fg_interface.and_then(|i| i.ui()),
                fg_on,
            )
        {
            fg_cmds.push(commands);
        }
        if let (Some(t), Some(slot)) = (&self.timer, fg_timer_slot) {
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DLSS FG timer"),
            });
            encoder.write_timestamp(&t.fg_query, 1);
            encoder.resolve_query_set(&t.fg_query, 0..2, &t.fg_resolve, 0);
            encoder.copy_buffer_to_buffer(&t.fg_resolve, 0, &t.readback[slot].0, GPU_TIMESTAMPS as u64 * 8, 16);
            fg_cmds.push(encoder.finish());
        }
        let (pre, post, scene) = self.finishers.pair(enc_pre, encoder, move || enc_scene.finish());
        match (pre, post) {
            (Some(pre), Some(post)) => {
                extra_cmds.extend([pre, scene]);
                if let Some((inputs, commands)) = dlss_cmds {
                    extra_cmds.extend([inputs.finish(), commands]);
                }
                if let Some((inputs, commands)) = metalfx_cmds {
                    extra_cmds.extend([inputs.finish(), commands]);
                }
                extra_cmds.push(post);
                extra_cmds.extend(fg_cmds);
            }
            _ => {
                log::error!("render: a command encoder thread panicked");
                let spent = Spent { writes, lists: draw_lists };
                return self.skip(index, stats, upload_cmds, frame_uploads, spent);
            }
        }
        prof.mark("finish");
        // External XR images must return in the attachment layout even when
        // a requested capture temporarily used COPY_SRC. Track this through wgpu.
        let output_transition = external_output.then(|| {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.transition_resources(
                std::iter::empty(),
                std::iter::once(wgpu::TextureTransition {
                    texture: surface_tex.texture(),
                    selector: None,
                    state: wgpu::TextureUses::COLOR_TARGET,
                }),
            );
            encoder.finish()
        });
        // (noted for the line of a device loss, device_lost.rs)
        let submission = crate::device_lost::submit_tracked(
            &self.lost,
            &self.queue,
            index,
            upload_cmds.into_iter().chain(extra_cmds).chain(output_transition),
        );
        self.gpu_frames.submitted(index, submission);
        #[cfg(windows)]
        if !self.external
            && let Some((dlss, _)) = self.taa.as_mut().and_then(|t| t.dlss.as_mut())
        {
            dlss.fg_submitted();
        }
        if self.gpu_frames.enabled {
            // the news as soon as a poll sees the frame done (the start of
            // the next frame's job): a GPU that is not the limit does not
            // hold the main thread until this thread is through a frame
            let frames = self.gpu_frames.clone();
            self.queue.on_submitted_work_done(move || frames.finished_through(index));
        }
        self.motion_cut = false;
        self.motion_kept = self.motion_now;
        // staging chunks whose copies are now submitted are mapped again
        frame_uploads.after_submit();
        if let Some(fg) = &mut self.fg {
            fg.write_dump(&self.device);
        }
        // (a face of a 360° capture is on the GPU, with nothing to read)
        let captured = capture.and_then(|capture| self.read_capture(capture, f.cutout));
        // a film frame's copy is submitted: its mapping can begin
        self.film_reads.map();

        if let (Some(t), Some(slot)) = (&mut self.timer, timer_slot) {
            let ready = t.readback[slot].1.clone();
            t.readback[slot].2 = true;
            t.readback[slot].0.map_async(wgpu::MapMode::Read, .., move |r| {
                if r.is_ok() {
                    ready.store(true, Ordering::Release);
                }
            });
        }
        if let Some(order) = &self.targets.blend_exact {
            order.after_submit();
        }
        self.occlusion.after_submit();
        self.cull.after_submit();
        self.depth_pick.after_submit();
        if let Some(st) = &self.st {
            st.after_submit();
        }
        self.exposure.after_submit();
        self.histogram.after_submit();
        self.thumbnails.after_submit();
        if let Some(surveyor) = &mut self.far_survey {
            surveyor.after_submit();
        }
        if let Some(fg) = &mut self.frame_gen {
            fg.after_submit();
        }
        self.drawn_pick.after_submit();
        self.part_pick.after_submit();
        prof.mark("submit");
        let encode_ms = t0.elapsed().as_secs_f32() * 1000.0;
        if fg_presented {
            // sl-ngx's presenter: both frames, half a frame apart
            #[cfg(all(feature = "dlss", target_os = "linux"))]
            {
                let real_before = self.fg.as_ref().map(|fg| fg.presented_real);
                stats.presented = self.fg_hand_over(fg_generated);
                // (Reflex alone, real frames only: the presenter's numbers
                // at the first frame and each 600th, as frame generation's,
                // once each: a frame not taken leaves the count where it was)
                if !fg_on
                    && let Some(fg) = &self.fg
                    && reflex_alone_logs(real_before, fg.presented_real)
                    && let Some(line) = self.fg_presenter.as_ref().and_then(|p| p.stats_line())
                {
                    log::info!(
                        "DLSS Reflex alone: {} frames handed over, {} not taken; {line}",
                        fg.presented_real,
                        fg.not_taken
                    );
                }
            }
            prof.mark("fg hand over");
            stats.input_ms = input_at.map(|at| at.elapsed().as_secs_f32() * 1000.0);
        } else if let Some(held) = fg_held {
            // DLSS frame generation: the generated frame, then the real one
            // in a second window image (under Fifo, a refresh later)
            self.queue.present(held);
            if fg_generated {
                prof.mark("fg present");
                let second = self.surface.get_current_texture();
                prof.mark("fg acquire");
                match second {
                    wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                        if let Some(fg) = &mut self.fg {
                            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("DLSS FG present real"),
                            });
                            fg.present_into(&self.device, &mut encoder, &t.texture, false);
                            crate::device_lost::submit_tracked(&self.lost, &self.queue, index, std::iter::once(encoder.finish()));
                            fg.presented_generated += 1;
                            fg.presented_real += 1;
                        }
                        self.queue.present(t);
                    }
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost if !self.external => {
                        self.configure_window();
                    }
                    _ => {}
                }
            } else if let Some(fg) = &mut self.fg {
                fg.presented_real += 1;
            }
            stats.presented = true;
            stats.input_ms = input_at.map(|at| at.elapsed().as_secs_f32() * 1000.0);
        } else if let FrameTarget::Surface(t) = surface_tex {
            // (Windows' frame generation: the present's markers around it,
            // Streamline's frames made in it)
            #[cfg(windows)]
            let mut fg_dlss = if self.external {
                None
            } else {
                self.taa.as_mut().and_then(|t| t.dlss.as_mut()).map(|(d, _)| d)
            };
            #[cfg(windows)]
            let fg_setup = fg_dlss.as_mut().and_then(|dlss| dlss.fg_presenting(true));
            self.queue.present(t);
            #[cfg(windows)]
            drop(fg_setup);
            #[cfg(windows)]
            if let Some(dlss) = fg_dlss {
                dlss.fg_end();
            }
            stats.presented = true;
            stats.input_ms = input_at.map(|at| at.elapsed().as_secs_f32() * 1000.0);
        } else if let Some(fg) = self
            .frame_gen
            .as_mut()
            .filter(|_| snapshot.is_none() && !external_output && !self.external)
        {
            fg.present(&self.device, &self.queue, index);
            stats.presented = true;
            // (the real image reaches the screen later: the pacing thread's
            // mean delay added)
            let added = fg.added_latency_ms();
            stats.input_ms = input_at.map(|at| at.elapsed().as_secs_f32() * 1000.0 + added);
        }
        if window_frame {
            self.publish_fg_status(if cfg!(windows) { fg_on } else { fg_linux });
            self.publish_reflex_alone();
        }
        self.lost.poll(&self.device);
        // a click answered by now goes back with this frame's result
        self.depth_pick.harvest_clicks();
        self.drawn_pick.harvest();
        self.part_pick.harvest();
        prof.mark("present");
        let phase = |step: &str| RENDER_PHASES.iter().position(|p| *p == step);
        stats.cpu_phases[0] = (t0 - t_acquire).as_secs_f32() * 1000.0;
        // the journal's replay is part of "resources"
        if let Some(i) = phase("resources") {
            stats.cpu_phases[i] = writes_ms;
        }
        for (step, ms, waited) in prof.steps() {
            if let Some(i) = phase(step) {
                stats.cpu_phases[i] += ms;
                stats.cpu_waits[i] += waited;
            }
        }
        stats.draw_calls = calls.get();
        let profile_frames = profile_frames();
        if profile_frames {
            let mut out = format!("acquire={:.2} writes={writes_ms:.2} ", stats.cpu_phases[0]);
            for (step, ms, _) in prof.steps() {
                out.push_str(&format!("{step}={ms:.2} "));
            }
            log::info!("render profile: {out}");
        }

        stats.gpu_ms = self.timer.as_ref().and_then(|t| t.last_ms);
        stats.gpu_pixels = self.timer.as_ref().map_or(0, |t| t.last_pixels);
        stats.gpu_photo_ms = self.timer.as_ref().and_then(|t| t.last_photo_ms);
        stats.target_bytes_per_pixel = self
            .target_bytes
            .filter(|&(bytes, pixels)| bytes > 0 && pixels > 0)
            .map(|(bytes, pixels)| (bytes + self.taa_bytes) as f32 / pixels as f32);
        stats.gpu_elements = self.timer.as_ref().and_then(|t| t.last_elements);
        stats.shadow.gpu_ms = self.timer.as_ref().and_then(|t| t.last_shadow_parts);
        stats.gpu_depth = self.timer.as_ref().and_then(|t| t.last_depth);
        stats.gpu_ssao = self.timer.as_ref().and_then(|t| t.last_ssao);
        stats.gpu_contact = self.timer.as_ref().and_then(|t| t.last_contact);
        stats.gpu_traced = self.timer.as_ref().and_then(|t| t.last_traced);
        stats.gpu_clouds = self.timer.as_ref().and_then(|t| t.last_clouds).filter(|_| self.clouds_now);
        stats.gpu_far = self.timer.as_ref().and_then(|t| t.last_far).filter(|_| self.far_terrain.is_some());
        stats.far_terrain = self.far_terrain.as_ref().map_or((0, 0, 0), |far| far.stats());
        stats.gpu_soft = self.timer.as_ref().and_then(|t| t.last_soft);
        stats.gpu_bloom = self.timer.as_ref().and_then(|t| t.last_bloom);
        stats.gpu_fg = self.timer.as_ref().and_then(|t| t.last_fg);
        stats.gpu_effects = self.timer.as_ref().and_then(|t| t.last_effects);
        stats.gpu_weather = self.timer.as_ref().and_then(|t| t.last_weather);
        if profile_frames && let Some(e) = stats.gpu_elements {
            let mut out = format!("gpu={:.3} ", stats.gpu_ms.unwrap_or(0.0));
            for (el, ms) in GpuElement::ALL.iter().zip(e) {
                out.push_str(&format!("{}={ms:.3} ", el.key()));
            }
            // the stochastic transparency's passes (oit_stochastic.rs)
            if let Some(st) = self.timer.as_ref().and_then(|t| t.last_st) {
                out.push_str(&format!(
                    "st={:.3} st_alpha={:.3} st_depth={:.3} st_accum={:.3} st_resolve={:.3}",
                    st.iter().sum::<f32>(),
                    st[0],
                    st[1],
                    st[2],
                    st[3]
                ));
            }
            log::info!("gpu profile: {out}");
        }
        stats.cpu_encode_ms = encode_ms;
        stats.water_reflection = do_water_refl;
        stats.mirror = mirror.is_some();
        // a frame that went through: a try made earlier in it is settled
        if self.oom.settle() {
            log::info!("render targets: made again, the world is back");
        }
        self.ui_targets_backoff.settle();
        let spent = Spent { writes, lists: draw_lists };
        self.result(index, stats, captured, spent)
    }

    /// The image of a capture encoded in a frame just submitted.
    fn read_capture(&self, (buf, w, h, row): (wgpu::Buffer, u32, u32, u32), cutout: bool) -> Option<(u32, u32, Vec<u8>)> {
        buf.map_async(wgpu::MapMode::Read, .., |_| {});
        // (a device lost before: no image, the photo fails)
        if !self.lost.wait(&self.device) {
            return None;
        }
        let view = buf.get_mapped_range(..).ok()?;
        let bgra = matches!(
            self.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        // (a cut-out photo keeps its coverage, cutout.rs)
        let opaque = if cutout { 0 } else { 255 };
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let r = &view[(y * row) as usize..(y * row + w * 4) as usize];
            for px in r.as_chunks::<4>().0 {
                let a = px[3] | opaque;
                if bgra {
                    out.extend_from_slice(&[px[2], px[1], px[0], a]);
                } else {
                    out.extend_from_slice(&[px[0], px[1], px[2], a]);
                }
            }
        }
        Some((w, h, out))
    }

    /// Copy the swapchain image to a readback buffer (frame captures).
    /// `offscreen`: a texture of the renderer's own (a photo), always
    /// copyable, unlike the swapchain.
    fn encode_capture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        offscreen: bool,
    ) -> Option<(wgpu::Buffer, u32, u32, u32)> {
        if !offscreen && !self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            return None;
        }
        let w = self.config.width;
        let h = self.config.height;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture"),
            size: crate::readback::readback_size((row * h) as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        Some((buf, w, h, row))
    }

    /// Frame pacing (pacing.rs), once frame `frame` is presented: wait, at
    /// most `timeout`, until the GPU has finished the frames before it, and
    /// tell the main thread, which then reads the input of the next frame.
    /// Done here, on the thread that submits and presents: the wait holds
    /// the device's locks.
    pub fn finish_frames_before(&self, frame: u64, timeout: Duration) {
        // (the wait runs the callbacks of `on_submitted_work_done` too).
        // Not while the GPU is not the limit (pacing.rs `Gate`): this
        // thread takes the next frame at once, as without the pacing
        if !self.gpu_frames.active() || self.lost.get() {
            return;
        }
        let Some(last) = frame.checked_sub(1) else {
            return;
        };
        if let Some(index) = self.gpu_frames.before(frame) {
            let wait = wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: Some(timeout),
            };
            match self.lost.poll_with(&self.device, wait) {
                Some(Ok(_)) => {}
                // a GPU that fell behind: no news, the main thread's own
                // bound lets it go on
                Some(Err(wgpu::PollError::Timeout)) => return,
                Some(Err(e)) => log::debug!("frame pacing: {e:?}"),
                // lost during the wait: nothing more is waited on
                None => return,
            }
        }
        self.gpu_frames.finished_through(last);
    }

    /// Run the callbacks of the GPU work already finished, without waiting:
    /// the frame pacing's news of the frames done (pacing.rs).
    pub fn poll_finished(&self) {
        if self.gpu_frames.enabled {
            self.lost.poll(&self.device);
        }
    }

    /// World position of the opaque surface under a pixel of the last frame
    /// drawn (depth prepass read-back; None for the sky). Blocks on the GPU
    /// for one tiny copy: clicks only.
    pub fn pick_world(&mut self, x: f32, y: f32) -> Option<Vec3> {
        let (w, h) = (self.config.width, self.config.height);
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
            return None;
        }
        let px = crate::pick::PickPixel {
            x: crate::rlva::resolution::pixel((x as u32, y as u32), (w, h), self.scene_size()).0,
            y: crate::rlva::resolution::pixel((x as u32, y as u32), (w, h), self.scene_size()).1,
            width: self.scene_size().0,
            height: self.scene_size().1,
            inv_view_proj: self.last_inv_vp,
            curvature: self.last_curvature,
        };
        self.depth_pick
            .blocking(&self.device, &self.queue, &self.lost, &self.targets.depth_ss, px)
    }
}

/// Linux, Reflex alone: the presenter's numbers go to the log at the
/// first real frame it took and each 600th, once each: only a frame that
/// moved the count (`before` is None without frame generation's state yet).
#[cfg(any(test, all(feature = "dlss", target_os = "linux")))]
fn reflex_alone_logs(before: Option<u64>, now: u64) -> bool {
    before != Some(now) && (now == 1 || (now > 0 && now.is_multiple_of(600)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// post.wgsl `post_noise`.
    fn post_noise(x: f32, y: f32) -> f32 {
        (52.982_918_f32 * (x * 0.067_110_56 + y * 0.005_837_15).fract()).fract()
    }

    /// post.wgsl `triangular`.
    fn triangular(u: f32) -> f32 {
        let r = 2.0 * u - 1.0;
        r.signum() * (1.0 - (1.0 - r.abs()).max(0.0).sqrt())
    }

    /// post.wgsl `dithered`'s noise for the pixel at (x, y), a channel each.
    fn dither_noise(x: f32, y: f32) -> [f32; 3] {
        [
            triangular(post_noise(x, y)),
            triangular(post_noise(y, x)),
            triangular(post_noise(x + y, x - y)),
        ]
    }

    /// post.wgsl `dithered`, one channel.
    fn dithered(c: f32, noise: f32, step: f32) -> f32 {
        let room = (c.min(1.0 - c) / step).clamp(0.0, 1.0);
        (c + noise * step * room).clamp(0.0, 1.0)
    }

    #[test]
    fn the_dither_keeps_a_level_between_two_steps_and_leaves_black_and_white_exact() {
        let step = dither_step(wgpu::TextureFormat::Bgra8Unorm);
        assert_eq!(step, 1.0 / 255.0);
        assert_eq!(dither_step(wgpu::TextureFormat::Rgb10a2Unorm), 1.0 / 1023.0);
        // a float target has no steps to hide
        assert_eq!(dither_step(wgpu::TextureFormat::Rgba16Float), 0.0);
        // what an 8-bit target keeps of a level over a patch of 256 x 256
        // pixels (pixel centres, as the shader's `clip.xy`), in a channel:
        // its mean, its least and most, and how far from the level (rms)
        let kept = |level: f32, channel: Option<usize>| -> (f32, f32, f32, f32) {
            let (mut sum, mut square, mut least, mut most) = (0.0f64, 0.0f64, f32::MAX, f32::MIN);
            for y in 0..256 {
                for x in 0..256 {
                    let noise = dither_noise(x as f32 + 0.5, y as f32 + 0.5);
                    let c = channel.map_or(level, |ch| dithered(level, noise[ch], step));
                    let q = (c * 255.0).round();
                    sum += f64::from(q);
                    square += f64::from(q - level * 255.0).powi(2);
                    least = least.min(q);
                    most = most.max(q);
                }
            }
            ((sum / 65536.0) as f32, least, most, (square / 65536.0).sqrt() as f32)
        };
        // levels between two steps (the shade's floor of the report: about
        // 46 of 255) come out as their own mean, where rounding alone gives
        // the nearest step: the bands
        for level in [46.0f32, 46.1, 46.25, 46.5, 46.75, 8.3, 200.6] {
            for channel in 0..3 {
                let (mean, least, most, rms) = kept(level / 255.0, Some(channel));
                assert!((mean - level).abs() < 0.03, "level {level}, channel {channel}: mean {mean}");
                // never further than the two steps around the noise's reach
                assert!(
                    least >= level.floor() - 1.0 && most <= level.ceil() + 1.0,
                    "level {level}, channel {channel}: {least} to {most}"
                );
                // the same grain on a level the target holds as between
                // two: half a step, a triangular noise's (an even one of
                // half a step each way leaves 0.12 at 46 and 0.5 at 46.5:
                // bands of grain along a gradient)
                assert!((rms - 0.5).abs() < 0.02, "level {level}, channel {channel}: rms {rms}");
            }
        }
        let (mean, ..) = kept(46.25 / 255.0, None);
        assert_eq!(mean, 46.0);
        // black and white stay exact, everywhere
        for channel in 0..3 {
            assert_eq!(kept(0.0, Some(channel)), (0.0, 0.0, 0.0, 0.0));
            assert_eq!(kept(1.0, Some(channel)), (255.0, 255.0, 255.0, 0.0));
        }
        // the three channels' noises owe each other nothing: over the
        // patch, no two go together (a pattern moved over itself, as the
        // channels' were, gave -0.47)
        const PAIRS: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];
        let mut products = [0.0f64; 3];
        let mut squares = [0.0f64; 3];
        for y in 0..256 {
            for x in 0..256 {
                let n = dither_noise(x as f32 + 0.5, y as f32 + 0.5).map(f64::from);
                for channel in 0..3 {
                    squares[channel] += n[channel] * n[channel];
                }
                for (pair, (a, b)) in PAIRS.into_iter().enumerate() {
                    products[pair] += n[a] * n[b];
                }
            }
        }
        for (pair, (a, b)) in PAIRS.into_iter().enumerate() {
            let together = products[pair] / (squares[a] * squares[b]).sqrt();
            assert!(together.abs() < 0.03, "channels {a} and {b}: {together}");
        }
        // and the shader's noise is this one
        let post = include_str!("shaders/post.wgsl");
        for line in [
            "triangular(post_noise(at)),",
            "triangular(post_noise(at.yx)),",
            "triangular(post_noise(vec2<f32>(at.x + at.y, at.x - at.y))),",
            "return sign(r) * (1.0 - sqrt(max(1.0 - abs(r), 0.0)));",
        ] {
            assert!(post.contains(line), "{line}");
        }
    }

    #[test]
    fn reflex_alone_logs_once_at_the_first_real_frame_and_each_600th() {
        // the first frame taken, and each 600th
        assert!(reflex_alone_logs(Some(0), 1));
        assert!(reflex_alone_logs(None, 1));
        assert!(reflex_alone_logs(Some(599), 600));
        assert!(reflex_alone_logs(Some(1199), 1200));
        // none before a frame was taken, nor again while the count stays
        assert!(!reflex_alone_logs(Some(0), 0));
        assert!(!reflex_alone_logs(None, 0));
        assert!(!reflex_alone_logs(Some(1), 1));
        assert!(!reflex_alone_logs(Some(600), 600));
        assert!(!reflex_alone_logs(Some(1), 2));
    }

    #[test]
    fn the_gbuffer_keeps_8_bits_or_16_on_every_device() {
        // Standard: the format of before, whatever the device has
        assert_eq!(gbuf_format(false, true), wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(gbuf_format(false, false), wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(gbuf_format(true, true), wgpu::TextureFormat::Rgba16Unorm);
        // without the normalized format, or at a sample count it lacks, the
        // HDR target's: every device draws into it and resolves it at each
        // sample count offered
        assert_eq!(gbuf_format(true, false), HDR_FORMAT);
    }

    #[test]
    fn the_scene_shader_without_an_optional_path_drops_it() {
        let with = common_shader_for(ShaderPaths::ALL);
        assert!(with.contains(SOFT_PATH_ON), "common.wgsl has its SOFT_PATH line");
        assert!(with.contains(TRACE_PATH_ON), "common.wgsl has its TRACE_PATH line");
        assert!(with.contains(SHADOW_PATH_ON), "common.wgsl has its SHADOW_PATH line");
        let unsoft = common_shader_for(ShaderPaths {
            soft: false,
            ..ShaderPaths::ALL
        });
        assert!(!unsoft.contains(SOFT_PATH_ON) && unsoft.contains("const SOFT_PATH: bool = false;"));
        assert!(unsoft.contains(TRACE_PATH_ON));
        assert_eq!(unsoft.len(), with.len() + 1);
        let untraced = common_shader_for(ShaderPaths {
            traced: false,
            ..ShaderPaths::ALL
        });
        assert!(!untraced.contains(TRACE_PATH_ON) && untraced.contains("const TRACE_PATH: bool = false;"));
        assert!(untraced.contains(SOFT_PATH_ON));
        let unshadowed = common_shader_for(ShaderPaths {
            shadows: false,
            ..ShaderPaths::ALL
        });
        assert!(!unshadowed.contains(SHADOW_PATH_ON) && unshadowed.contains("const SHADOW_PATH: bool = false;"));
        assert!(unshadowed.contains(SOFT_PATH_ON) && unshadowed.contains(TRACE_PATH_ON));
        let none = common_shader_for(ShaderPaths::NONE);
        assert!(none.contains("const SOFT_PATH: bool = false;") && none.contains("const TRACE_PATH: bool = false;"));
        assert!(none.contains("const SHADOW_PATH: bool = false;"));
        assert_eq!(none.len(), with.len() + 3);
    }

    /// The traced bits of the frame are read through the switch only: a
    /// test of `light_mode.w`'s traced bits or of LOCAL_TRACED left outside
    /// `traced_mode`, `local_traced` or a `TRACE_PATH &&` would keep the ray
    /// tracer's path in the shaders compiled without it.
    #[test]
    fn the_traced_bits_are_read_through_the_trace_path() {
        let sources = [
            ("common.wgsl", include_str!("shaders/common.wgsl")),
            ("object.wgsl", include_str!("shaders/object.wgsl")),
            ("env.wgsl", include_str!("shaders/env.wgsl")),
        ];
        for (name, source) in sources {
            for (n, line) in source.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                let raw_w = ["TRACED_SKY", "TRACED_INDIRECT", "TRACED_BLEND_DEPTH"]
                    .iter()
                    .any(|bit| code.contains("light_mode.w") && code.contains(bit) && !code.contains("traced_mode"));
                let raw_local = code.contains("& LOCAL_TRACED") && !code.contains("TRACE_PATH");
                let raw_sun = code.contains("frame.contact.z") && !code.contains("TRACE_PATH");
                assert!(
                    !(raw_w || raw_local || raw_sun),
                    "{name}:{}: a traced bit read outside TRACE_PATH: {line}",
                    n + 1
                );
            }
        }
    }

    #[test]
    fn deep_snow_base_map_is_drawn_only_as_far_as_deep_snow_reaches() {
        let centre = [130.0, 60.0];
        let corner = super::snow_base_corner(centre);
        // the corner on the map's own texels, the centre within 32 of its middle
        let texel = crate::water_effects::SNOW_BASE_TEXEL;
        assert!(
            corner
                .iter()
                .all(|c| (c / (texel * 32.0)).fract().abs() < 1e-3 || (c / (texel * 32.0)).fract().abs() > 0.999)
        );
        let [x, y, w, h] = super::snow_base_drawn_rect(centre, corner, 15.0);
        // 15 m and 2 m more each way, round the centre, about a fifth of the
        // map a side
        let want = ((15.0 * super::SNOW_MESH_EDGE_END + 2.0) / texel * 2.0) as u32;
        assert!(w.abs_diff(want) <= 2 && h.abs_diff(want) <= 2, "{w}x{h}, {want}");
        let mid = [(centre[0] - corner[0]) / texel, (centre[1] - corner[1]) / texel];
        assert!((x as f32 + w as f32 * 0.5 - mid[0]).abs() <= 1.0);
        assert!((y as f32 + h as f32 * 0.5 - mid[1]).abs() <= 1.0);
        // a reach past the map's edge is held to it
        let [x, y, w, h] = super::snow_base_drawn_rect(centre, corner, 60.0);
        let size = crate::water_effects::SNOW_BASE_SIZE;
        assert!(x + w <= size && y + h <= size);
    }

    /// The footprints' map is drawn again when what it is drawn from
    /// changes, not every frame; what changes slowly waits for the refresh.
    #[test]
    fn footprints_map_redraws_only_when_its_sources_change() {
        let mut trail = SnowTrail {
            uniform: [16.0, 32.0, 64.0, 0.0],
            ..Default::default()
        };
        assert!(trail.redraw(1, None), "first frame");
        assert!(!trail.redraw(1, None), "nothing changed");
        assert!(trail.redraw(2, None), "a print pressed");
        trail.uniform[0] = 20.0;
        assert!(trail.redraw(2, None), "the map moved on");
        let shelter = Some((Mat4::IDENTITY, Instant::now()));
        assert!(trail.redraw(2, shelter), "the shelter map drawn again");
        assert!(!trail.redraw(2, shelter));
        // the snow fallen fills the prints in over minutes: at the refresh
        trail.uniform[3] = 5.0;
        assert!(!trail.redraw(2, shelter));
        trail.drawn = trail
            .drawn
            .map(|(g, s, sh, at)| (g, s, sh, at.checked_sub(SNOW_TRAIL_REDRAW).expect("half a second ago")));
        assert!(trail.redraw(2, shelter), "the refresh");
        // footprints off: drawn again from scratch when they come back
        trail.advance(false, 0.0, Vec2::ZERO, 0.0, 64.0);
        assert!(trail.drawn.is_none());
    }

    #[test]
    fn deep_snow_has_enough_levels_for_its_reach() {
        // High at the default 15 m: three squares (the finest 7.68 m across,
        // 4 cm cells, the third 31 m)
        let high = DeepSnowMesh::new(2, 15.0);
        assert_eq!((high.cells, high.levels, high.reach), (192, 3, 15.0));
        assert_eq!(high.vertices(), 192 * 192 * 3 * 6);
        // 40 m: five (the fourth ends at 31 m)
        let far = DeepSnowMesh::new(2, 40.0);
        assert_eq!((far.cells, far.levels), (192, 5));
        // Low and Medium keep their share of the reach, coarser
        assert_eq!(DeepSnowMesh::new(0, 15.0).reach, 10.0);
        assert_eq!(DeepSnowMesh::new(1, 15.0).cells, 96);
        // the outermost square reaches where the snow still shows, whatever
        // its snap, and a morph ends before each square's edge (10 % of a
        // half side is at least two cells)
        for q in 0..3u32 {
            for reach in [10.0f32, 15.0, 25.0, 40.0] {
                let m = DeepSnowMesh::new(q, reach);
                let s = SNOW_MESH_FIRST / m.cells as f32 * (1u32 << (m.levels - 1)) as f32;
                let share = [10.0 / 15.0, 13.0 / 15.0, 1.0][q as usize];
                assert_eq!(m.reach, reach * share);
                assert!(m.cells as f32 * 0.5 * s - 2.0 * s >= m.reach * SNOW_MESH_EDGE_END, "{q} {reach}");
                assert!(0.1 * m.cells as f32 * 0.5 >= 2.0);
                // one fewer would not do: no square drawn for nothing
                let s = s * 0.5;
                assert!(
                    m.levels == 1 || m.cells as f32 * 0.5 * s - 2.0 * s < m.reach * SNOW_MESH_EDGE_END,
                    "{q} {reach}"
                );
            }
        }
    }

    #[test]
    fn the_shader_reads_deep_snows_grid_as_the_draw_has_it() {
        // env.wgsl `snow_mesh_grid`: cells = w / 16, levels = w % 16, reach z
        for q in 0..3u32 {
            for reach in [10.0f32, 15.0, 40.0] {
                let m = DeepSnowMesh::new(q, reach);
                let [z, w] = m.uniform();
                let packed = (w + 0.5) as u32;
                assert_eq!((packed / 16, packed % 16, z), (m.cells, m.levels, m.reach));
                assert!(m.levels < 16);
            }
        }
    }

    #[test]
    fn the_moon_is_traced_at_night() {
        // the sun up, then the moon at night: both traced
        assert!(traced_light_up(Vec3::new(0.3, 0.2, 0.68)));
        assert!(traced_light_up(Vec3::new(-0.1, 0.35, 0.93)));
        // neither up (straight down): nothing to trace
        assert!(!traced_light_up(Vec3::NEG_Z));
    }

    #[test]
    fn a_traced_projector_draws_no_shadow_map() {
        // nothing traced: every projector keeps its map
        assert!(projector_map_drawn(0, 0) && projector_map_drawn(5, 0));
        // the first 4 lights traced: theirs go, the ones past them stay
        assert!(!projector_map_drawn(0, 4) && !projector_map_drawn(3, 4));
        assert!(projector_map_drawn(4, 4) && projector_map_drawn(63, 4));
    }

    #[test]
    fn the_shelter_map_follows_the_camera_a_metre_at_a_time() {
        // walking 10 m in 1 cm steps: drawn again (with the shadows off)
        // about once a metre, as when it was snapped to whole metres; on
        // its texels it would have moved 32 times at 256 px, 128 at 1024 px
        let mut centre = None;
        let mut moves = 0;
        for step in 0..=1000 {
            let camera = Vec3::new(100.0 + step as f32 * 0.01, 60.0, 30.0);
            if let Some(c) = shelter_centre_after(centre, camera) {
                centre = Some(c);
                moves += 1;
            }
            let c = centre.expect("centred on the first frame");
            assert!((camera - c).abs().max_element() < SHELTER_FOLLOW);
        }
        // (the first frame centres it)
        assert!((10..=11).contains(&moves), "{moves}");
        // turning, or going up and down less than a metre, moves nothing
        let c = Vec3::new(10.0, 10.0, 22.0);
        assert_eq!(shelter_centre_after(Some(c), c + Vec3::new(0.4, -0.6, 0.9)), None);
        assert_eq!(
            shelter_centre_after(Some(c), c + Vec3::new(0.0, 0.0, 1.2)),
            Some(c + Vec3::new(0.0, 0.0, 1.2))
        );
    }

    #[test]
    fn the_shelter_map_keeps_its_texels_on_the_ground() {
        // a point on the ground keeps its place in its texel (the part of
        // a texel it is at) wherever the camera goes: the map's texels do
        // not crawl over the ground, nothing sampled from them pops
        for px in [256u32, 512, 1024] {
            let ground = Vec3::new(123.37, 77.91, 20.0);
            let within = |camera: Vec3| {
                let p = rain_shelter_matrix(camera, px).project_point3(ground);
                let u = (p.x * 0.5 + 0.5) * px as f32;
                let v = (0.5 - p.y * 0.5) * px as f32;
                (u.rem_euclid(1.0), v.rem_euclid(1.0))
            };
            let first = within(Vec3::new(100.0, 60.0, 30.0));
            for step in 1..60 {
                let camera = Vec3::new(100.0 + step as f32 * 0.37, 60.0 + step as f32 * 0.23, 30.0 + step as f32 * 0.11);
                let (u, v) = within(camera);
                assert!(
                    (u - first.0).abs() < 2e-3 && (v - first.1).abs() < 2e-3,
                    "{px} px, step {step}: {u},{v} vs {first:?}"
                );
            }
        }
    }

    #[test]
    fn the_weather_memory_covers_what_is_drawn() {
        // today's defaults (puddles 38 m, snow 60 m): the same 128 m as before
        assert_eq!(wet_extent_for(60.0), 128.0);
        assert_eq!(wet_extent_for(61.0), 256.0);
        assert_eq!(wet_extent_for(124.0), 256.0);
        assert_eq!(wet_extent_for(125.0), 512.0);
        assert_eq!(wet_extent_for(256.0), 512.0);
        // never more than 512 m (2048 texels)
        assert_eq!(wet_extent_for(1000.0), 512.0);
        assert_eq!((wet_extent_for(256.0) * RAIN_WET_TEXELS_PER_M) as u32, 2048);
        // the square reaches that far on every side, wherever the camera is
        // in its snap (with the corner floored, it fell 8 m short on the
        // east and north sides: 56 m for the default 60 m)
        for reach in [20.0f32, 38.0, 60.0, 61.0, 100.0, 124.0, 125.0, 200.0, 252.0] {
            let extent = wet_extent_for(reach);
            for i in 0..=160 {
                let at = Vec2::new(-40.0 + i as f32 * 0.1, 300.0 - i as f32 * 0.07);
                let o = rain_wet_origin(at, extent);
                let near = (at - o).min(o + Vec2::splat(extent) - at).min_element();
                assert!(near >= reach - 1e-3, "{reach} m at {at}: {near}");
            }
        }
    }

    #[test]
    fn the_weather_memory_is_small_while_empty() {
        // a far distance holds no video memory in clear weather (8 MB, not
        // 128): the memory grows when rain or snow comes, nothing in it lost
        assert_eq!(wet_extent_wanted(256.0, false), 128.0);
        assert_eq!(wet_extent_wanted(256.0, true), 512.0);
        assert_eq!(wet_extent_wanted(60.0, true), 128.0);
    }

    #[test]
    fn a_new_size_keeps_the_weather_so_far() {
        let mut wet = RainWet::default();
        for _ in 0..3 {
            wet.advance(1.0, 0.0, Vec2::new(10.0, 20.0), false, false, 128.0);
            std::thread::sleep(Duration::from_millis(5));
        }
        let (soak, level) = (wet.soak, wet.level);
        assert!(soak > 0.0 && level > 0.0);
        assert!(wet.step[2] >= 0.0);
        // the texels start again (every place new to it, `step.z` -1),
        // as wet as the open is: not dried, not drained
        wet.restart_texels();
        wet.advance(1.0, 0.0, Vec2::new(10.0, 20.0), false, false, 256.0);
        assert_eq!(wet.step[2], -1.0);
        assert!(wet.soak >= soak && wet.level >= level);
        assert_eq!(wet.step[3], wet.soak);
        assert_eq!(wet.uniform[2], 256.0);
    }

    /// The 3D drawing paused (`FrameParams::scene_paused`) does not step
    /// the memory: the first step after the pause, however long, is a
    /// second's at most, so the snow lying when it began is still there.
    #[test]
    fn a_long_pause_steps_the_weathers_memory_by_a_second_at_most() {
        let at = Vec2::new(10.0, 20.0);
        let mut wet = RainWet::default();
        wet.advance(0.0, 1.0, at, false, false, 128.0);
        wet.snow = 0.8;
        // ten minutes paused, clear weather since: what lay melts by one
        // second's worth (SNOW_MELT_SECS), not ten minutes' (about half)
        // (an uptime under ten minutes keeps the last step's time instead)
        wet.last = Instant::now().checked_sub(Duration::from_secs(600)).or(wet.last);
        wet.advance(0.0, 0.0, at, false, false, 128.0);
        assert!(wet.snow >= 0.8 * (-1.0 / SNOW_MELT_SECS).exp() - 1e-6, "{}", wet.snow);
        assert!(wet.step[2] <= 1.0, "the step's time: {}", wet.step[2]);
    }

    /// Footprints off (the setting, or no snow lying any more): the frame
    /// says there is no map, so no frozen trail is drawn (#4019); on again,
    /// the map is back in the frame.
    #[test]
    fn footprints_off_leave_no_trail_map_in_the_frame() {
        let mut trail = SnowTrail::default();
        trail.advance(true, 1.0, Vec2::new(100.0, 60.0), 5.0, 48.0);
        assert!(trail.active());
        assert_eq!(trail.uniform[2], 48.0);
        trail.advance(false, 1.0, Vec2::new(100.0, 60.0), 5.0, 48.0);
        assert!(!trail.active());
        assert_eq!(trail.uniform, [0.0; 4]);
        trail.advance(true, 1.0, Vec2::new(100.0, 60.0), 5.0, 48.0);
        assert!(trail.active());
        assert_eq!(trail.uniform[2], 48.0);
    }

    #[test]
    fn a_border_crossing_moves_the_weathers_memories() {
        // a crossing to the east neighbour: every position 256 m less in x;
        // the memories move with them, so the next frame reads the same
        // ground (not fresh, the old corner where the new one is)
        let at = Vec2::new(250.0, 40.0);
        let mut wet = RainWet::default();
        wet.advance(1.0, 0.0, at, false, false, 128.0);
        let mut trail = SnowTrail::default();
        trail.advance(true, 1.0, at, 0.0, 32.0);
        let by = Vec2::new(-256.0, 0.0);
        wet.shift(by);
        trail.shift(by);
        std::thread::sleep(Duration::from_millis(2));
        wet.advance(1.0, 0.0, at + by, false, false, 128.0);
        trail.advance(true, 1.0, at + by, 0.0, 32.0);
        assert!(wet.step[2] >= 0.0);
        assert_eq!([wet.step[0], wet.step[1]], [wet.uniform[0], wet.uniform[1]]);
        assert!(trail.step[2] >= 0.0);
        assert_eq!([trail.step[0], trail.step[1]], [trail.uniform[0], trail.uniform[1]]);
    }

    /// The TAA static path (`fs_taa`, its arithmetic redone here on the CPU)
    /// with `taa_uniform` and `camera_reproj`: a world point drawn at a
    /// jittered pixel is found in the history where the camera alone moved
    /// it, within 0.02 px, over 16 jitter phases, for a still camera (its own
    /// pixel), a camera moving near a surface, one pulling back over water at a
    /// grazing angle, and one far from the region's origin. The old pairing,
    /// the pixel's centre through the jittered inverse, misses a still pixel by
    /// a tenth of a pixel or more (#3649), and identity matrices or the jitter's
    /// sign flipped miss the moving camera. Only the moving cameras depend on
    /// the jitter: on the still one the reprojection is the identity. It pins
    /// the helpers and the arithmetic, through a copy of the shader's lines and
    /// of the render loop's jitter: which matrices the render loop passes, and a
    /// change to `taa.wgsl` or to the sign of `taa_jitter` alone, are not
    /// covered here.
    #[test]
    fn taa_static_reprojection_follows_the_camera_from_the_jittered_sample() {
        use glam::{DMat4, DVec3, DVec4, Vec2};
        let size = (1920u32, 1080u32);
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.1);
        let view = |eye: DVec3, at: DVec3| glam::camera::rh::view::look_at_mat4(eye.as_vec3(), at.as_vec3(), Vec3::Z);
        let dview = |eye: DVec3, at: DVec3| glam::dcamera::rh::view::look_at_mat4(eye, at, DVec3::Z);
        // uv (y down) and depth of a world point, in f64
        let project = |vp: DMat4, p: DVec3| {
            let c = vp * DVec4::new(p.x, p.y, p.z, 1.0);
            let n = c.truncate() / c.w;
            (glam::DVec2::new(n.x * 0.5 + 0.5, 0.5 - n.y * 0.5), n.z)
        };
        // fs_taa's static path, in f32 as on the GPU
        let shader = |u: &TaaU, uv: Vec2, depth: f32, flip: f32| {
            let cur = uv - flip * Vec2::new(u.motion[1], u.motion[2]);
            let pp = Mat4::from_cols_array_2d(&u.reproj) * glam::Vec4::new(cur.x * 2.0 - 1.0, 1.0 - cur.y * 2.0, depth.max(1e-7), 1.0);
            let pn = Vec2::new(pp.x, pp.y) / pp.w;
            uv + Vec2::new(pn.x * 0.5 + 0.5, 0.5 - pn.y * 0.5) - cur
        };
        let px = |d: Vec2| (d * Vec2::new(size.0 as f32, size.1 as f32)).length();
        let d = DVec3::new;
        // (name, previous eye and target, this frame's eye and target, world points)
        let cases = [
            (
                "still",
                (d(10.0, 0.0, 2.0), d(11.0, 0.0, 2.0)),
                (d(10.0, 0.0, 2.0), d(11.0, 0.0, 2.0)),
                vec![d(12.0, 0.3, 1.8), d(40.0, -5.0, 6.0)],
            ),
            (
                "moving",
                (d(9.6, 0.1, 2.0), d(10.6, 0.15, 1.98)),
                (d(10.0, 0.0, 2.0), d(11.0, 0.0, 2.0)),
                vec![d(11.0, 0.3, 1.9), d(11.5, -0.4, 2.3)],
            ),
            (
                "water",
                (d(10.0, 0.0, 1.2), d(11.0, 0.0, 1.15)),
                (d(9.5, 0.0, 1.25), d(10.5, 0.0, 1.2)),
                vec![d(20.0, 1.0, 0.0), d(60.0, -3.0, 0.0)],
            ),
            (
                "far",
                (d(249.8, 250.0, 4000.0), d(250.8, 250.0, 4000.0)),
                (d(250.0, 250.0, 4000.0), d(251.0, 250.0, 4000.0)),
                vec![d(250.9, 250.1, 3999.9), d(250.7, 249.8, 4000.1)],
            ),
        ];
        for (name, (pe, pa), (ce, ca), points) in cases {
            let (prev_vp, vp) = (proj * view(pe, pa), proj * view(ce, ca));
            let (dprev, dcur) = (proj.as_dmat4() * dview(pe, pa), proj.as_dmat4() * dview(ce, ca));
            let reproj = camera_reproj(prev_vp, vp);
            let still = name == "still";
            for i in 1..=16u64 {
                // the frame's jitter, as the renderer sets `taa_jitter` and moves `proj`
                let jitter = Vec2::new(halton(i, 2), -halton(i, 3));
                let shift = Vec3::new(halton(i, 2) * 2.0 / size.0 as f32, halton(i, 3) * 2.0 / size.1 as f32, 0.0);
                let djittered = DMat4::from_translation(shift.as_dvec3()) * dcur;
                let u = taa_uniform(reproj, false, size, false, jitter);
                for &p in &points {
                    let (uv, depth) = project(djittered, p);
                    let (uv, depth) = (uv.as_vec2(), depth as f32);
                    // the point moved by the camera alone, from where it was drawn
                    let want = uv + (project(dprev, p).0 - project(dcur, p).0).as_vec2();
                    let miss = px(shader(&u, uv, depth, 1.0) - want);
                    assert!(miss < 0.02, "{name}, frame {i}: {miss} px");
                    if still {
                        assert!(px(want - uv) < 1e-3);
                        // the old pairing: the pixel's centre through the jittered inverse
                        let jittered = Mat4::from_translation(shift) * vp;
                        let n = Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
                        let wp = jittered.inverse() * glam::Vec4::new(n.x, n.y, depth, 1.0);
                        let pp = prev_vp * (wp / wp.w);
                        let old = Vec2::new(pp.x / pp.w * 0.5 + 0.5, 0.5 - pp.y / pp.w * 0.5);
                        assert!(px(old - want) > 0.1, "{name}, frame {i}: the jittered inverse");
                    }
                }
            }
            if !still {
                let (uv, depth) = project(dcur, points[0]);
                let (uv, depth) = (uv.as_vec2(), depth as f32);
                let want = uv + (project(dprev, points[0]).0 - project(dcur, points[0]).0).as_vec2();
                let id = taa_uniform(Mat4::IDENTITY, false, size, false, Vec2::ZERO);
                assert!(px(shader(&id, uv, depth, 1.0) - want) > 1.0, "{name}: identity");
            }
        }
        // the jitter's sign matters where the camera moves near a surface
        let (prev_vp, vp) = (
            proj * view(d(9.6, 0.1, 2.0), d(10.6, 0.15, 1.98)),
            proj * view(d(10.0, 0.0, 2.0), d(11.0, 0.0, 2.0)),
        );
        let dprev = proj.as_dmat4() * dview(d(9.6, 0.1, 2.0), d(10.6, 0.15, 1.98));
        let dcur = proj.as_dmat4() * dview(d(10.0, 0.0, 2.0), d(11.0, 0.0, 2.0));
        let u = |i: u64| {
            taa_uniform(
                camera_reproj(prev_vp, vp),
                false,
                size,
                false,
                Vec2::new(halton(i, 2), -halton(i, 3)),
            )
        };
        let p = d(11.0, 0.3, 1.9);
        let flipped = (1..=16u64)
            .map(|i| {
                let shift = glam::DVec3::new(f64::from(halton(i, 2)) * 2.0 / w, f64::from(halton(i, 3)) * 2.0 / h, 0.0);
                let (uv, depth) = project(DMat4::from_translation(shift) * dcur, p);
                let (uv, depth) = (uv.as_vec2(), depth as f32);
                let want = uv + (project(dprev, p).0 - project(dcur, p).0).as_vec2();
                px(shader(&u(i), uv, depth, -1.0) - want)
            })
            .fold(0.0f32, f32::max);
        assert!(flipped > 0.1, "the jitter's sign flipped: {flipped} px");
        // a reset frame shows the current frame alone
        assert_eq!(taa_uniform(Mat4::IDENTITY, true, size, false, Vec2::ZERO).params[0], 1.0);
        // otherwise it blends with the history, and the motion flag goes through
        let moving = taa_uniform(Mat4::IDENTITY, false, size, true, Vec2::ZERO);
        assert_eq!([moving.params[0], moving.motion[0]], [0.0, 1.0]);
        assert_eq!(taa_uniform(Mat4::IDENTITY, false, size, false, Vec2::ZERO).motion[0], 0.0);
    }

    /// The mirror's blended faces: those it does not see left out, the rigged
    /// first in their own order, then the others back to front from the
    /// mirror's camera (#3479).
    #[test]
    fn mirror_blend_order_culls_and_sorts_from_the_mirror_camera() {
        let eye = Vec3::new(10.0, 0.0, 2.0);
        let view = glam::camera::rh::view::look_at_mat4(eye, eye + Vec3::X, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
        let cmd = |record: u32, x: f32| {
            DrawCmd {
                index_count: 3,
                first_index: 0,
                base_vertex: 0,
                record,
                bounds: [0.0; 4],
            }
            .with_bounds(Vec3::new(10.0 + x, 0.0, 2.0), 0.5)
        };
        // rigged: a far one before a near one (their attachment order), one
        // behind the camera; then the others, one behind the camera
        let list = [
            cmd(1, 6.0),
            cmd(2, 2.0),
            cmd(3, -4.0),
            cmd(4, 2.0),
            cmd(5, 8.0),
            cmd(6, -3.0),
            cmd(7, 4.0),
        ];
        let [rigged, rest] = mirror_blend_order(proj * view, eye, &list, 3);
        let records = |l: &[DrawCmd]| l.iter().map(|c| c.record).collect::<Vec<_>>();
        assert_eq!(records(&rigged), [1, 2]);
        assert_eq!(records(&rest), [5, 7, 4]);
        // more rigged than entries: all of them rigged, nothing left over
        let [rigged, rest] = mirror_blend_order(proj * view, eye, &list[..2], 9);
        assert_eq!((records(&rigged), rest.len()), (vec![1, 2], 0));
    }

    /// The frame's timestamps in the order the GPU writes them (every mark
    /// is written each frame, empty spans included), with the stochastic
    /// transparency off; on, its marks come between `MARK_GLOW_END` and
    /// `MARK_BLEND_END`, inside the same element.
    const MARK_ORDER: [u32; GPU_TIMESTAMPS as usize] = [
        0,
        MARK_SHADOW_BEGIN,
        MARK_SHADOW_C0_END,
        MARK_SHADOW_C1_END,
        MARK_SHELTER_BEGIN,
        MARK_SHELTER_END,
        MARK_SHADOWS_END,
        MARK_DEPTH_END,
        MARK_SSAO_END,
        MARK_TRACE_BEGIN,
        MARK_CONTACT_END,
        MARK_SOFT_END,
        MARK_WATER_AIR_BEGIN,
        MARK_WATER_AIR_END,
        MARK_REFL_END,
        MARK_SCENE_BEGIN,
        MARK_WATER_INTERFACE_END,
        MARK_DEPTH_MSAA_END,
        MARK_AURORA_END,
        MARK_CLOUDS_END,
        MARK_DEBRIS_BEGIN,
        MARK_FOG_BEGIN,
        MARK_FOG_END,
        MARK_SKY_END,
        MARK_TERRAIN_END,
        MARK_OBJECTS_END,
        MARK_FAR_BEGIN,
        MARK_SCENE_A_END,
        MARK_WEATHER_MEMORY_BEGIN,
        MARK_WEATHER_MEMORY_END,
        MARK_COPY_END,
        MARK_WET_BEGIN,
        MARK_SSR_END,
        MARK_WATER_END,
        MARK_GLOW_END,
        MARK_BLEND_END,
        MARK_RAIN_BEGIN,
        MARK_RAIN_END,
        MARK_ST_BEGIN,
        MARK_ST_ALPHA_END,
        MARK_ST_DEPTH_END,
        MARK_ST_ACCUM_END,
        MARK_ST_COMPOSITE_END,
        MARK_SCENE_END,
        MARK_BLOOM_BEGIN,
        MARK_BLOOM_END,
        1,
    ];

    /// The steps of `MARK_ORDER` a range covers.
    fn steps(range: (u32, u32)) -> std::ops::Range<usize> {
        let at = |m: u32| MARK_ORDER.iter().position(|&x| x == m).expect("a mark in MARK_ORDER");
        let (a, b) = (at(range.0), at(range.1));
        assert!(a < b, "range {range:?} runs backwards");
        a..b
    }

    #[test]
    fn gpu_elements_cover_the_frame_once_and_their_parts_stay_inside() {
        let mut marks = MARK_ORDER.to_vec();
        marks.sort();
        marks.dedup();
        assert_eq!(marks.len(), GPU_TIMESTAMPS as usize, "every timestamp once");
        let mut covered = vec![0u32; MARK_ORDER.len() - 1];
        let mut owner = vec![usize::MAX; MARK_ORDER.len() - 1];
        for (e, ranges) in GPU_ELEMENTS.iter().enumerate() {
            for &r in ranges.iter() {
                for s in steps(r) {
                    covered[s] += 1;
                    owner[s] = e;
                }
            }
        }
        for (s, n) in covered.iter().enumerate() {
            assert_eq!(*n, 1, "step {s} ({} to {}) counted {n} times", MARK_ORDER[s], MARK_ORDER[s + 1]);
        }
        let inside = |ranges: &[(u32, u32)], element: GpuElement| {
            let e = GpuElement::ALL.iter().position(|&x| x == element).expect("an element");
            for &r in ranges {
                assert!(steps(r).all(|s| owner[s] == e), "{r:?} outside {element:?}");
            }
        };
        for part in GPU_SHADOW_PARTS {
            inside(part, GpuElement::ShadowsDepth);
        }
        inside(&GPU_DEPTH, GpuElement::ShadowsDepth);
        inside(&GPU_WEATHER_PARTS, GpuElement::Weather);
        for part in GPU_EFFECT_PARTS {
            inside(part, GpuElement::Effects);
        }
        inside(&[(MARK_BLOOM_BEGIN, MARK_BLOOM_END)], GpuElement::Post);
    }

    #[test]
    fn the_clouds_are_asked_for_only_over_a_drawn_sky() {
        assert!(clouds_wanted(false, false, 30.0, Some(20.0)));
        assert!(clouds_wanted(false, false, 20.0, Some(20.0)));
        assert!(!clouds_wanted(true, false, 30.0, Some(20.0)), "cut-out photo");
        assert!(!clouds_wanted(false, true, 30.0, Some(20.0)), "sky hidden: no trace for nothing");
        assert!(!clouds_wanted(false, false, 19.0, Some(20.0)), "under the water");
        assert!(
            clouds_wanted(false, false, 19.0, None),
            "hidden water leaves the sky visible below sea level"
        );
    }

    /// The occlusion's table is read by index against the main view's
    /// arguments: a cut-out photo leaves the ground and the water out of both,
    /// and every other list keeps its place and its kind. Otherwise the table
    /// is longer and shifted: draws tested with the bounds of others, a black
    /// ground around the isolated avatar, and a panic where assertions are on.
    #[test]
    fn a_cut_out_leaves_the_ground_and_the_water_out_of_the_main_lists() {
        use crate::occlusion::{KIND_NONE, KIND_PREPASS, KIND_TESTED};
        let draws = |n| {
            vec![
                DrawCmd {
                    index_count: 3,
                    first_index: 0,
                    base_vertex: 0,
                    record: 0,
                    bounds: [0.0; 4],
                };
                n
            ]
        };
        let lists = DrawLists {
            terrain: draws(1),
            terrain_pbr: draws(2),
            terrain_mask: draws(3),
            opaque: draws(4),
            water: draws(5),
            water_exclusion: draws(6),
            blend: draws(7),
            ..Default::default()
        };
        let sizes = |cutout| main_view_lists(&lists, cutout).map(|(list, kind)| (list.len(), kind));
        let (whole, cut) = (sizes(false), sizes(true));
        assert_eq!(whole.iter().map(|(n, _)| n).sum::<usize>(), 28);
        assert_eq!(cut.iter().map(|(n, _)| n).sum::<usize>(), 17);
        for (i, (kept, left)) in whole.iter().zip(&cut).enumerate() {
            let background = matches!(i, 0 | 1 | 2 | 7);
            assert_eq!(left.0, if background { 0 } else { kept.0 }, "list {i}");
            assert_eq!(left.1, kept.1, "list {i}");
        }
        assert_eq!(cut[3], (4, KIND_PREPASS));
        assert_eq!(cut[8], (6, KIND_NONE));
        assert_eq!(cut[9], (7, KIND_TESTED));
    }

    #[test]
    fn taa_follows_the_motion_unless_switched_off_or_alternating() {
        assert!(taa_motion_applied(None, 0));
        assert!(taa_motion_applied(Some("1"), 3));
        assert!(!taa_motion_applied(Some("0"), 0));
        assert!(!taa_motion_applied(Some(" off "), 5));
        assert!(taa_motion_applied(Some("alt"), 4));
        assert!(!taa_motion_applied(Some("alt"), 5));
    }

    #[test]
    fn the_irradiance_pass_has_no_ambient_and_scales_the_local_lights() {
        let mut u: Box<FrameU> = bytemuck::zeroed_box();
        u.sky_ambient = [0.5, 0.5, 0.5, 0.7];
        u.sky_zenith = [0.4, 0.4, 0.4, 1.0];
        u.sky_horizon = [0.3, 0.3, 0.3, 1.0];
        u.ground_color = [0.2, 0.2, 0.2, 1.0];
        u.sky_blue_horizon = [0.2, 0.4, 0.8, 0.9];
        u.sky_cloud_color = [1.0, 1.0, 1.0, 0.5];
        u.sun_color = [3.0, 3.0, 3.0, 1.0];
        u.lights[0].color_falloff = [1.0, 0.5, 0.25, 0.75];
        u.lights[1].color_falloff = [1.0, 1.0, 1.0, 0.5];
        irradiance_pass_uniforms(&mut u, 0.1, 1);
        // no ambient, whichever way the shaders read it (w is not a light)
        assert_eq!(u.sky_ambient, [0.0, 0.0, 0.0, 0.7]);
        assert_eq!(u.sky_zenith, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(u.sky_horizon, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(u.ground_color, [0.0, 0.0, 0.0, 1.0]);
        // desaturated sky, no clouds, the sun untouched
        assert_eq!(u.sky_blue_horizon, [0.5, 0.5, 0.5, 0.9]);
        assert_eq!(u.sky_cloud_color[3], 0.0);
        assert_eq!(u.sun_color, [3.0, 3.0, 3.0, 1.0]);
        // the lights of the frame's list, their falloff kept
        assert_eq!(u.lights[0].color_falloff, [0.1, 0.05, 0.025, 0.75]);
        assert_eq!(u.lights[1].color_falloff, [1.0, 1.0, 1.0, 0.5]);
    }

    #[test]
    fn blend_runs_preserve_order_and_subranges_and_keep_single_sided_faces_culled() {
        assert_eq!(blend_cull(false), Some(wgpu::Face::Back));
        assert_eq!(blend_cull(true), None);
        let sides = [false, false, true, true, false, true];
        assert_eq!(
            blend_runs(&sides, 0..6).collect::<Vec<_>>(),
            [(0..2, false), (2..4, true), (4..5, false), (5..6, true)]
        );
        // A rigged object or glowing face can split a run at either end.
        assert_eq!(blend_runs(&sides, 1..3).collect::<Vec<_>>(), [(1..2, false), (2..3, true)]);
        assert_eq!(blend_runs(&sides, 3..5).collect::<Vec<_>>(), [(3..4, true), (4..5, false)]);
        assert_eq!(blend_runs(&[false; 5], 1..5).collect::<Vec<_>>(), [(1..5, false)]);
        assert_eq!(blend_runs(&[true; 5], 0..5).collect::<Vec<_>>(), [(0..5, true)]);
        assert_eq!(blend_runs(&[], 0..2).collect::<Vec<_>>(), [(0..2, false)]);
        assert_eq!(blend_runs(&sides, 2..2).count(), 0);
    }

    /// The impostors' module on a device without the early depth test, as
    /// on Metal: naga refused all of it there, at every start (#3751).
    #[test]
    fn impostor_shader_is_valid_without_the_early_depth_test() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let valid = |src: &str| {
            let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all() - Capabilities::EARLY_DEPTH_TEST)
                .validate(&module)
                .map_err(|e| e.emit_to_string(src))
        };
        if let Err(e) = valid(&Impostors::shader_source(wgpu::Features::empty(), ShaderPaths::ALL)) {
            panic!("{e}");
        }
        // the source a device with the test takes is refused there
        assert!(valid(&Impostors::shader_source(crate::blend_exact::EARLY_TEST, ShaderPaths::ALL)).is_err());
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn gpu_impostor_atlas_growth_preserves_pictures_and_separates_pages() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let before = Impostors::make_atlas(&device, 1);
        let after = Impostors::make_atlas(&device, 2);
        let extent = wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        };
        let pixel = [0u8, 60, 0, 56, 0, 52, 0, 60];
        queue.write_texture(before.as_image_copy(), &pixel, wgpu::TexelCopyBufferLayout::default(), extent);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(before.as_image_copy(), after.as_image_copy(), before.size());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("impostor atlas test"),
            size: crate::readback::readback_size(512),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        for page in 0..2 {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d { x: 0, y: 0, z: page },
                    ..after.as_image_copy()
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: page as u64 * 256,
                        bytes_per_row: Some(256),
                        rows_per_image: None,
                    },
                },
                extent,
            );
        }
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU readback");
        let data = readback.get_mapped_range(..).expect("mapped");
        assert_eq!(&data[..8], &pixel, "the existing picture survives atlas growth");
        assert_eq!(&data[256..264], &[0; 8], "a new page cannot alias the old one");
    }

    #[test]
    fn specular_aa_follows_the_setting_unless_forced_and_alternates_each_second() {
        assert_eq!(SpecularAa::parse(None), SpecularAa::Setting);
        assert_eq!(SpecularAa::parse(Some(" 0 ")), SpecularAa::Off);
        assert_eq!(SpecularAa::parse(Some("1")), SpecularAa::On);
        assert_eq!(SpecularAa::parse(Some("alt")), SpecularAa::Alternate);
        assert!((0..4).all(|s| SpecularAa::Setting.applied(true, s)));
        assert!((0..4).all(|s| !SpecularAa::Setting.applied(false, s)));
        assert!((0..4).all(|s| SpecularAa::On.applied(false, s)));
        assert!((0..4).all(|s| !SpecularAa::Off.applied(true, s)));
        let alt: Vec<bool> = (0..4).map(|s| SpecularAa::Alternate.applied(false, s)).collect();
        assert_eq!(alt, [true, false, true, false]);
    }

    #[test]
    fn pbr_occlusion_is_on_unless_turned_off_and_alternates_one_second_in_three() {
        assert_eq!(PbrOcclusion::parse(None), PbrOcclusion::On);
        assert_eq!(PbrOcclusion::parse(Some(" 0 ")), PbrOcclusion::Off);
        assert_eq!(PbrOcclusion::parse(Some("alt")), PbrOcclusion::Alternate);
        assert_eq!(PbrOcclusion::parse(Some("1")), PbrOcclusion::On);
        assert!((0..6).all(|s| PbrOcclusion::On.applied(s)));
        assert!((0..6).all(|s| !PbrOcclusion::Off.applied(s)));
        let alt: Vec<bool> = (0..6).map(|s| PbrOcclusion::Alternate.applied(s)).collect();
        assert_eq!(alt, [false, true, true, false, true, true]);
    }

    /// The object vertex shader's arithmetic, in single precision like the
    /// GPU, against the exact position: a 20 cm object 40 cm in front of a
    /// camera turning slowly around it, 2 106 m above the ground, in a
    /// 1359-pixel-high window (the report). Largest error in pixels, in
    /// region coordinates (before) and relative to the eye.
    fn vertex_errors(exact_eye: bool) -> (f64, f64) {
        use glam::{DMat4, DVec3, DVec4};
        // (look_at_mat4, in double precision)
        let exact_view = |eye: DVec3, center: DVec3| {
            let f = (center - eye).normalize();
            let s = f.cross(DVec3::Z).normalize();
            let u = s.cross(f);
            DMat4::from_cols(
                DVec4::new(s.x, u.x, -f.x, 0.0),
                DVec4::new(s.y, u.y, -f.y, 0.0),
                DVec4::new(s.z, u.z, -f.z, 0.0),
                DVec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
            )
        };
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(60f32.to_radians(), 1278.0 / 1359.0, 0.1);
        let half = glam::DVec2::new(1278.0, 1359.0) * 0.5;
        let target = Vec3::new(120.3, 186.9, 2106.25);
        let translation = target + Vec3::new(0.03, 0.02, -0.01);
        let (mut world, mut eye_relative) = (0f64, 0f64);
        for step in 0..400 {
            let a = step as f32 * 1e-4;
            let eye = target + Vec3::new(-0.4 * a.cos(), -0.4 * a.sin(), 0.07);
            let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Z);
            let exact_vp = proj.as_dmat4() * exact_view(eye.as_dvec3(), target.as_dvec3());
            let relative_vp = eye_view_proj(proj, view, eye, exact_eye);
            let world_vp = proj * view;
            for corner in 0..8 {
                let local = Vec3::new(
                    if corner & 1 == 0 { -0.1 } else { 0.1 },
                    if corner & 2 == 0 { -0.1 } else { 0.1 },
                    if corner & 4 == 0 { -0.1 } else { 0.1 },
                );
                let pixels = |clip: glam::DVec4| glam::DVec2::new(clip.x, clip.y) / clip.w * half;
                let exact = pixels(exact_vp * (translation.as_dvec3() + local.as_dvec3()).extend(1.0));
                let wp = Mat4::from_translation(translation) * local.extend(1.0);
                world = world.max((pixels((world_vp * wp).as_dvec4()) - exact).abs().max_element());
                let ep = Mat4::from_translation(translation - eye) * local.extend(1.0);
                eye_relative = eye_relative.max((pixels((relative_vp * ep).as_dvec4()) - exact).abs().max_element());
            }
        }
        (world, eye_relative)
    }

    #[test]
    fn eye_relative_vertices_land_on_their_pixel_high_above_the_ground() {
        let (world, eye_relative) = vertex_errors(true);
        // in region coordinates the vertices are off by a good part of a pixel
        assert!(world > 0.2, "{world}");
        assert!(eye_relative < 0.01, "{eye_relative}");
    }

    #[test]
    fn eye_relative_view_of_an_approximate_eye_keeps_the_view_it_was_given() {
        // (reflections, probes: the eye is derived from the view, whose
        // translation carries the rounding of its construction, 0.7 pixel in
        // the case above; the vertices themselves add nothing to it)
        let (_, eye_relative) = vertex_errors(false);
        assert!(eye_relative < 1.0, "{eye_relative}");
        let proj = Mat4::IDENTITY;
        let view = glam::camera::rh::view::look_at_mat4(Vec3::new(5.0, 6.0, 7.0), Vec3::ZERO, Vec3::Z);
        let eye = Vec3::new(5.0, 6.0, 7.0);
        let p = Vec3::new(1.0, -2.0, 3.0);
        let relative = eye_view_proj(proj, view, eye, false) * (p - eye).extend(1.0);
        assert!(relative.abs_diff_eq(view * p.extend(1.0), 1e-5));
    }

    #[test]
    fn sky_directions_hold_still_high_above_the_ground() {
        // A camera walking on a skybox 2 447 m up (the report), in a 720-pixel
        // high window. The sky shader's arithmetic in single precision against
        // the exact direction of the same view: largest error in pixels.
        let fov = 60f32.to_radians();
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 16.0 / 9.0, 0.1);
        let pixel = f64::from(fov) / 720.0;
        let (mut world, mut rotation) = (0f64, 0f64);
        for step in 0..200 {
            let s = step as f32;
            let eye = Vec3::new(206.0 + s * 0.031, 189.0 - s * 0.017, 2448.7);
            let target = eye + Vec3::new((s * 0.05).cos() * 3.0, (s * 0.05).sin() * 3.0, -0.5);
            let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Z);
            let exact_inv = (proj.as_dmat4() * view.as_dmat4()).inverse();
            let exact_eye = view.as_dmat4().inverse().w_axis.truncate();
            let inv_world = (proj * view).inverse();
            let camera = view.inverse().transform_point3(Vec3::ZERO);
            let inv_rot = inv_view_proj_rot(proj, view);
            for corner in 0..9 {
                let ndc = glam::Vec2::new((corner % 3) as f32 - 1.0, (corner / 3) as f32 - 1.0) * 0.9;
                let p = ndc.extend(0.5).extend(1.0);
                let e = exact_inv * p.as_dvec4();
                let exact = (e.truncate() / e.w - exact_eye).normalize();
                let angle = |d: Vec3| d.as_dvec3().normalize().dot(exact).clamp(-1.0, 1.0).acos() / pixel;
                let w = inv_world * p;
                world = world.max(angle(w.truncate() / w.w - camera));
                let r = inv_rot * p;
                rotation = rotation.max(angle(r.truncate() / r.w));
            }
        }
        // from region positions the sky shook by about a pixel (#1059)
        assert!(world > 0.3, "{world}");
        assert!(rotation < 0.02, "{rotation}");
    }

    #[test]
    fn shadow_anchor_stays_near_and_still() {
        let c = Vec3::new(149.3, 123.8, 23.5);
        let a = shadow_anchor(c, 6.0);
        assert!(a.distance(c) <= 6.0 * 3f32.sqrt());
        // small camera moves inside the cell keep the same anchor
        assert_eq!(shadow_anchor(c + Vec3::new(0.5, -0.4, 0.2), 6.0), a);
        assert_eq!(shadow_anchor(Vec3::new(-0.1, 0.0, 0.0), 6.0), Vec3::new(-6.0, 0.0, 0.0));
    }

    #[test]
    fn shadow_receiver_bias_is_two_texels_along_the_light() {
        // a cascade as cascade_matrices builds it: a 6 m square, the depth
        // padded by CASCADE_DEPTH_PAD on each side
        let radius = 6.0f32;
        let light = Vec3::new(0.3, -0.2, -0.93).normalize();
        let center = Vec3::new(128.0, 128.0, 25.0);
        let eye = center - light * (radius + crate::shadow_cull::CASCADE_DEPTH_PAD);
        let view = glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Z);
        let depth = radius * 2.0 + 2.0 * crate::shadow_cull::CASCADE_DEPTH_PAD;
        let m = glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.1, depth) * view;
        let texel = 1.0 / 2048.0;
        let bias = shadow_receiver_bias(m, texel, radius);
        // the same bias in metres: two texels of 2 x 6 m / 2048
        let metres = |b: f32| {
            let a = m.project_point3(center);
            let p = m.project_point3(center - light * 1.0);
            b / (a.z - p.z).abs()
        };
        assert!((metres(bias) - 2.0 * 2.0 * radius / 2048.0).abs() < 1e-4, "{}", metres(bias));
        // the bias of before was about 0.4 m in the finest cascade
        assert!((metres(0.0005) - 0.406).abs() < 0.01, "{}", metres(0.0005));
    }

    /// A tile of a photo gets back the projection of the whole photo, the
    /// one its sun shadows are fitted to; a frame in one pass keeps its own.
    #[test]
    fn a_tile_shadows_the_whole_photo() {
        let photo = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.1);
        assert_eq!(whole_proj(photo, Mat4::IDENTITY), photo);
        // the right-hand tile of the middle row of a 3 x 3 grid (snapshot::tile_matrix)
        let tile = Mat4::from_cols(Vec4::X * 3.0, Vec4::Y * 3.0, Vec4::Z, Vec4::new(-2.0, 0.0, 0.0, 1.0));
        assert!(whole_proj(tile * photo, tile).abs_diff_eq(photo, 1e-5));
        // the photo's centre, around which the cascades are laid, is
        // outside the tile
        assert!((tile * photo).project_point3(Vec3::new(0.0, 0.0, -10.0)).x < -1.0);
    }

    /// The glow of a tile reads the whole photo's texels: the tile knows
    /// where it lies in the photo, from the top left.
    #[test]
    fn a_tile_knows_its_part_of_the_photo() {
        assert_eq!(photo_part(Mat4::IDENTITY), [0.0, 0.0, 1.0, 1.0]);
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        // the right-hand tile of the middle row of a 3 x 3 grid
        let tile = Mat4::from_cols(Vec4::X * 3.0, Vec4::Y * 3.0, Vec4::Z, Vec4::new(-2.0, 0.0, 0.0, 1.0));
        assert!(
            near(photo_part(tile), [2.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]),
            "{:?}",
            photo_part(tile)
        );
        // the top left quarter (its centre at -0.5, 0.5)
        let tile = Mat4::from_cols(Vec4::X * 2.0, Vec4::Y * 2.0, Vec4::Z, Vec4::new(1.0, -1.0, 0.0, 1.0));
        assert!(near(photo_part(tile), [0.0, 0.0, 0.5, 0.5]), "{:?}", photo_part(tile));
    }

    #[test]
    fn light_skip_switch_alternates_every_five_seconds() {
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert!(!light_skip_off_now(0, at(10)));
        assert!(light_skip_off_now(1, at(15)));
        assert!((10..15).all(|s| light_skip_off_now(2, at(s))));
        assert!((15..20).all(|s| !light_skip_off_now(2, at(s))));
        assert!(light_skip_off_now(2, at(20)));
    }

    #[test]
    fn shadow_bias_switch_alternates_by_the_second() {
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert!(!shadow_bias_legacy_now(0, at(10)));
        assert!(shadow_bias_legacy_now(1, at(11)));
        assert!(shadow_bias_legacy_now(2, at(10)));
        assert!(!shadow_bias_legacy_now(2, at(11)));
    }

    #[test]
    fn blend_ao_switch_reads_its_modes() {
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert_eq!(BlendAo::from_env(None), BlendAo::New);
        assert_eq!(BlendAo::from_env(Some("new")), BlendAo::New);
        assert_eq!(BlendAo::from_env(Some(" none ")), BlendAo::None);
        assert_eq!(BlendAo::from_env(Some("old")), BlendAo::Old);
        assert_eq!(BlendAo::from_env(Some("alt")).now(at(10)), BlendAo::None);
        assert_eq!(BlendAo::from_env(Some("alt")).now(at(11)), BlendAo::New);
        assert_eq!(BlendAo::Old.now(at(10)), BlendAo::Old);
    }

    #[test]
    fn reflection_matrix_mirrors_about_plane() {
        // water at z = 20
        let m = reflection_matrix(Vec3::Z, -20.0);
        let p = m.transform_point3(Vec3::new(3.0, 4.0, 25.0));
        assert!((p - Vec3::new(3.0, 4.0, 15.0)).length() < 1e-5);
        // tilted plane through (1, 0, 0) with normal +X
        let m = reflection_matrix(Vec3::X, -1.0);
        let p = m.transform_point3(Vec3::new(3.0, 2.0, 1.0));
        assert!((p - Vec3::new(-1.0, 2.0, 1.0)).length() < 1e-5);
    }

    #[test]
    fn frame_uniform_layout_is_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<FrameU>() % 16, 0);
    }

    /// The scene pass tests its vertices against the depth the prepasses
    /// wrote (`GreaterEqual`): a fragment whose depth is one step under
    /// the prepass's is rejected and shows what is behind (the sky seen
    /// through the ground). Draws a plain face, a rigged one placed by its
    /// record, a rigged one placed by its skeleton's anchor, a worn prim
    /// placed by its attachment point's anchor and a terrain patch, 3 000 m
    /// up, through the prepass's vertex shader and through the scene
    /// pass's (`vs_main`, `vs_terrain`) with 4 samples, and compares the
    /// two depths sample for sample. Needs a GPU:
    /// `cargo test -p aurora-render prepass_depth -- --ignored`.
    #[test]
    #[ignore]
    fn gpu_prepass_depth_is_the_scene_depth() {
        use glam::Quat;
        use wgpu::util::DeviceExt;
        const SIZE: u32 = 256;
        const SAMPLES: u32 = 4;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        // (the scene shader declares the texture pages as a binding array)
        let bindless =
            wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;
        if !adapter.features().contains(bindless) {
            eprintln!("no texture binding arrays: skipped");
            return;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: bindless,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene"),
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "{}\n{}\n{}",
                    crate::common_shader_source(),
                    crate::object_shader_source(device.features()),
                    crate::env_shader_source(device.features())
                )
                .into(),
            ),
        });
        // depth only, like the prepass of the multisampled depth
        let pipeline = |vs: &str| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(vertex_layout()), Some(skin_layout())],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: wgpu::StencilState::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
        };

        // a bumpy grid, every vertex weighted on four joints
        const N: u32 = 24;
        let mut vertices = Vec::new();
        let mut skin = Vec::new();
        for j in 0..=N {
            for i in 0..=N {
                let (u, v) = (i as f32 / N as f32, j as f32 / N as f32);
                let bump = 0.07 * ((u * 9.0).sin() + (v * 7.0).cos());
                vertices.push(Vertex::new([u - 0.5, v - 0.5, bump], [0.0, 0.0, 1.0], [u, v]));
                let a = (u * 65535.0) as u16;
                let b = ((1.0 - u) * v * 65535.0) as u16;
                let rest = u16::MAX - a - b;
                skin.push(SkinVertex {
                    joints: [0, 1, 2, 3],
                    weights: [a, b, rest / 2, rest - rest / 2],
                });
            }
        }
        let mut indices: Vec<u16> = Vec::new();
        for j in 0..N {
            for i in 0..N {
                let k = (j * (N + 1) + i) as u16;
                let below = k + N as u16 + 1;
                indices.extend([k, k + 1, below, k + 1, below + 1, below]);
            }
        }
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let vertex_buf = buffer("vertices", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX);
        let skin_buf = buffer("skin", bytemuck::cast_slice(&skin), wgpu::BufferUsages::VERTEX);
        let index_buf = buffer("indices", bytemuck::cast_slice(&indices), wgpu::BufferUsages::INDEX);

        // high above the ground, where region coordinates only hold 0.24 mm
        let center = Vec3::new(131.37, 97.81, 3000.43);
        let eye = center + Vec3::new(-2.3, -3.1, 1.2);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(60f32.to_radians(), 1.0, 0.1);
        let view = glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Z);
        let mut frame = FrameU::zeroed();
        frame.view_proj = (proj * view).to_cols_array_2d();
        frame.eye_view_proj = eye_view_proj(proj, view, eye, true).to_cols_array_2d();
        frame.eye = eye.extend(0.0).to_array();
        frame.camera_pos = eye.extend(0.0).to_array();
        let frame_buf = buffer("frame", bytemuck::bytes_of(&frame), wgpu::BufferUsages::UNIFORM);

        // one skeleton at palette 208: four posed joints, its anchor, and
        // the anchor of an attachment point after it
        const SKELETON: u32 = 208;
        let place = |offset: Vec3, turn: f32| {
            Mat4::from_scale_rotation_translation(
                Vec3::new(1.9, 2.3, 1.4),
                Quat::from_euler(glam::EulerRot::ZXY, turn, 0.4 * turn, -0.7),
                center + offset,
            )
        };
        const LIP_BANK: u32 = SKELETON + 212;
        // the sparse live morph bank: per vertex (first entry, count), then
        // two entries per vertex, weighed by columns 4 and 5; column 15 says
        // the part moves
        let mut bank: Vec<[f32; 4]> = Vec::new();
        let entries = 4 * LIP_BANK as usize + vertices.len();
        for i in 0..vertices.len() {
            bank.push([(entries + 4 * i) as f32, 2.0, 0.0, 0.0]);
        }
        for vertex in &vertices {
            bank.extend([[0.02, 0.0, vertex.pos[0] * 0.09, 4.0], [0.0, 0.01, 0.0, 0.0]]);
            bank.extend([[0.0, -0.03, 0.02, 5.0], [0.0; 4]]);
        }
        let mut palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); LIP_BANK as usize + bank.len().div_ceil(4)];
        palettes[(SKELETON + LIVE_MORPH_WEIGHTS) as usize] = [[0.0; 4], [0.7, 0.3, 0.0, 0.0], [0.0; 4], [0.0, 0.0, 0.0, 1.0]];
        for (i, v) in bank.iter().enumerate() {
            palettes[LIP_BANK as usize + i / 4][i % 4] = *v;
        }
        for j in 0..4 {
            let m = Mat4::from_rotation_translation(
                Quat::from_rotation_x(0.21 * j as f32 - 0.3),
                Vec3::new(0.013 * j as f32, -0.02, 0.031 * j as f32),
            );
            palettes[(SKELETON + j) as usize] = m.to_cols_array_2d();
        }
        let rigid = |offset: Vec3, turn: f32| Mat4::from_rotation_translation(Quat::from_rotation_z(turn), center + offset);
        palettes[(SKELETON + SKELETON_ANCHOR) as usize] = rigid(Vec3::new(0.9, 0.3, -0.2), 0.8).to_cols_array_2d();
        palettes[(SKELETON + SKELETON_ANCHOR + 1) as usize] = rigid(Vec3::new(-0.8, 0.7, 0.4), -1.1).to_cols_array_2d();
        let binds: Vec<SkinBind> = (0..4)
            .map(|j| SkinBind {
                inverse_bind: Mat4::from_translation(Vec3::new(0.004 * j as f32, 0.0, -0.002)).to_cols_array_2d(),
                joint: [j, 0, 0, 0],
            })
            .collect();
        let record = |model: Mat4, flags: [u32; 4]| DrawRecord {
            model: model.to_cols_array_2d(),
            flags,
            ..Default::default()
        };
        let local = Mat4::from_scale_rotation_translation(Vec3::splat(1.6), Quat::from_rotation_y(0.5), Vec3::new(0.1, 0.2, 0.05));
        let records = [
            // plain face
            record(place(Vec3::new(-0.6, -0.5, 0.0), 0.3), [0; 4]),
            // rigged mesh placed by its record
            record(place(Vec3::new(0.7, -0.6, 0.3), -0.9), [flags::SKINNED, SKELETON, 0, 0]),
            // rigged mesh placed by its skeleton's anchor
            record(Mat4::IDENTITY, [flags::SKINNED | flags::ANCHORED, SKELETON, 0, 0]),
            // worn prim placed by its attachment point's anchor
            record(local, [flags::ANCHORED, SKELETON + SKELETON_ANCHOR + 1, 0, 0]),
            // terrain patch (drawn with vs_terrain by the scene pass)
            record(place(Vec3::new(0.1, 0.4, -0.9), 0.1) * Mat4::from_scale(Vec3::splat(3.0)), [0; 4]),
            // Lip morphs must have exactly the same depth in both vertex passes.
            DrawRecord {
                anim: [0, 4 * LIP_BANK, vertices.len() as u32, 15],
                ..record(
                    place(Vec3::new(0.0, 0.2, 0.8), 0.4),
                    [flags::SKINNED | flags::LIP_SYNC, SKELETON, 0, 0],
                )
            },
        ];
        const TERRAIN: u32 = 4;
        let storage = wgpu::BufferUsages::STORAGE;
        let records_buf = buffer("records", bytemuck::cast_slice(&records), storage);
        let palettes_buf = buffer("palettes", bytemuck::cast_slice(&palettes), storage);
        let binds_buf = buffer("skin binds", bytemuck::cast_slice(&binds), storage);

        let depth = |label: &str| {
            make_view(
                &device,
                label,
                SIZE,
                SIZE,
                DEPTH_FORMAT,
                SAMPLES,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            )
            .1
        };
        let (prepass_depth, scene_depth) = (depth("prepass"), depth("scene"));
        let (pre, main, terrain) = (pipeline("vs_depth"), pipeline("vs_main"), pipeline("vs_terrain"));
        let groups = |p: &wgpu::RenderPipeline| {
            fn entry(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
                wgpu::BindGroupEntry {
                    binding,
                    resource: b.as_entire_binding(),
                }
            }
            [
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &p.get_bind_group_layout(0),
                    entries: &[entry(0, &frame_buf)],
                }),
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &p.get_bind_group_layout(1),
                    entries: &[entry(0, &records_buf), entry(1, &palettes_buf), entry(2, &binds_buf)],
                }),
            ]
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let draws: [(&wgpu::TextureView, [&wgpu::RenderPipeline; 2]); 2] =
            [(&prepass_depth, [&pre, &pre]), (&scene_depth, [&main, &terrain])];
        for (target, [objects, ground]) in draws {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target,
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
            pass.set_vertex_buffer(0, vertex_buf.slice(..));
            pass.set_vertex_buffer(1, skin_buf.slice(..));
            pass.set_index_buffer(index_buf.slice(..), wgpu::IndexFormat::Uint16);
            for r in 0..records.len() as u32 {
                let p = if r == TERRAIN { ground } else { objects };
                let [g0, g1] = groups(p);
                pass.set_pipeline(p);
                pass.set_bind_group(0, &g0, &[]);
                pass.set_bind_group(1, &g1, &[]);
                pass.draw_indexed(0..indices.len() as u32, 0, r..r + 1);
            }
        }

        // per pixel: samples whose two depths differ, samples drawn
        let compare = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compare"),
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var a: texture_depth_multisampled_2d;
                 @group(0) @binding(1) var b: texture_depth_multisampled_2d;
                 @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                     return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
                 }
                 @fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
                     let c = vec2<i32>(p.xy);
                     var differ = 0.0;
                     var drawn = 0.0;
                     for (var s = 0; s < 4; s++) {
                         let da = textureLoad(a, c, s);
                         let db = textureLoad(b, c, s);
                         if (da != db) { differ += 1.0; }
                         if (da > 0.0) { drawn += 1.0; }
                     }
                     return vec4<f32>(differ / 255.0, drawn / 255.0, 0.0, 1.0);
                 }"
                .into(),
            ),
        });
        let compare_pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("compare"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &compare,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &compare,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let result = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("result"),
            size: wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let compare_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &compare_pipeline.get_bind_group_layout(0),
            entries: &[tex(0, &prepass_depth), tex(1, &scene_depth)],
        });
        {
            let view = result.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            pass.set_pipeline(&compare_pipeline);
            pass.set_bind_group(0, &compare_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: crate::readback::readback_size((SIZE * SIZE * 4) as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            result.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIZE * 4),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let view = readback.get_mapped_range(..).expect("mapped");
        let (mut differ, mut drawn) = (0u32, 0u32);
        for px in view.as_chunks::<4>().0 {
            differ += px[0] as u32;
            drawn += px[1] as u32;
        }
        // (every kind of face is on screen: well over a tenth of the samples)
        assert!(drawn > SIZE * SIZE * SAMPLES / 10, "{drawn} samples drawn");
        assert_eq!(differ, 0, "samples whose scene depth is not the prepass depth, of {drawn} drawn");
    }

    /// The traced reflections take the shading's reflection out of the lit
    /// colour by the G-buffer's roughness (ssr.wgsl `fs_ssr_rt`): while
    /// they are on, the shading takes that roughness for it, not the one
    /// the specular anti-aliasing widened.
    #[test]
    fn the_shading_reflects_with_the_roughness_the_traced_reflections_read() {
        let object = include_str!("shaders/object.wgsl");
        let common = include_str!("shaders/common.wgsl");
        assert!(common.contains("const TRACED_REFLECTIONS: u32 = 0x4000u;"));
        for line in [
            "s.roughness = m.own_roughness;",
            "return select(m.roughness, m.own_roughness, traced_mode(TRACED_REFLECTIONS));",
            "col = ll_classic_pbr(m.color.rgb, m.metallic, m.roughness, env_roughness(m), m.ao,",
            "col = shade_pbr(m.color.rgb, m.metallic, m.roughness, env_roughness(m), m.ao,",
        ] {
            assert!(object.contains(line), "object.wgsl lacks `{line}`");
        }
        // (and each reads the environment through it alone)
        for line in [
            "ProbeLookup(r, env_rough * probe_max_lod(), false)",
            "col += env * env_brdf(f0, env_rough, nv) * occl * mat_ao;",
            "var env = probe_radiance(probe_point(world_pos, n), frag, r, env_rough, sky_env);",
            "col += env * env_brdf(f0, env_rough, nv) * mat_ao * specular_occlusion(frag, r, env_rough, 1.0);",
        ] {
            assert!(common.contains(line), "common.wgsl lacks `{line}`");
        }
    }

    /// The temporal anti-aliasing's resolve on a still view, a dark half
    /// beside a bright one, read at the dark pixel that borders the edge
    /// (taa.wgsl `STILL_SIGMA`, `AREA_CHANGE`). A history brighter than the
    /// pixels around at that pixel alone, a line thinner than a pixel that
    /// this frame's samples missed, is kept past their range; a history
    /// brighter everywhere, the image changed, is brought into it; and a
    /// pixel without a history shows the frame's weighed colour, not its
    /// own sample alone. Needs a GPU:
    /// `cargo test --workspace taa_resolve -- --ignored`.
    #[test]
    #[ignore]
    fn gpu_taa_resolve_keeps_a_thin_line_and_lets_a_changed_image_go() {
        use wgpu::util::DeviceExt;
        const SIZE: u32 = 16;
        const EDGE: u32 = 8;
        const DARK: f32 = 0.1;
        const BRIGHT: f32 = 0.5;
        const LINE: f32 = 1.5;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("taa"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/taa.wgsl").into()),
        });
        const OUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("taa"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_taa"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_taa"),
                compilation_options: Default::default(),
                targets: &[Some(OUT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        // (the values of the test are positive and normal: the sign, the
        // exponent and the mantissa's first ten bits)
        let half = |v: f32| {
            let bits = v.to_bits();
            ((((bits >> 23) & 0xff) - 112) << 10 | (bits >> 13) & 0x3ff) as u16
        };
        let sampled = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let image = |label: &str, at: &dyn Fn(u32, u32) -> f32| {
            let (texture, view) = make_view(&device, label, SIZE, SIZE, HDR_FORMAT, 1, sampled);
            let mut texels = Vec::new();
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let v = half(at(x, y));
                    texels.extend([v, v, v, half(1.0)]);
                }
            }
            queue.write_texture(
                texture.as_image_copy(),
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIZE * 8),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: SIZE,
                    height: SIZE,
                    depth_or_array_layers: 1,
                },
            );
            view
        };
        let frame = |x: u32, _: u32| if x < EDGE { DARK } else { BRIGHT };
        let (at_x, at_y) = (EDGE - 1, SIZE / 2);
        let current = image("current", &frame);
        // (all zeros: nothing moved, and the camera's path reads no depth
        // through an identity)
        let depth = make_view(
            &device,
            "depth",
            SIZE,
            SIZE,
            wgpu::TextureFormat::Depth32Float,
            1,
            wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .1;
        let motion = make_view(&device, "motion", SIZE, SIZE, HDR_FORMAT, 1, wgpu::TextureUsages::TEXTURE_BINDING).1;
        let lin = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let resolve = |history: &wgpu::TextureView, reset: bool| {
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("taa params"),
                contents: bytemuck::bytes_of(&taa_uniform(Mat4::IDENTITY, reset, (SIZE, SIZE), false, glam::Vec2::ZERO)),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let texture = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("taa"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    texture(0, &current),
                    texture(1, &depth),
                    texture(2, history),
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&lin),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: uniform.as_entire_binding(),
                    },
                    texture(5, &motion),
                ],
            });
            let (result, target) = make_view(
                &device,
                "resolved",
                SIZE,
                SIZE,
                OUT,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            );
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: crate::readback::readback_size((SIZE * SIZE * 16) as u64),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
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
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            encoder.copy_texture_to_buffer(
                result.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(SIZE * 16),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: SIZE,
                    height: SIZE,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([encoder.finish()]);
            readback.map_async(wgpu::MapMode::Read, .., |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let view = readback.get_mapped_range(..).expect("mapped");
            let texels: &[[f32; 4]] = bytemuck::cast_slice(&view);
            texels[(at_y * SIZE + at_x) as usize][0]
        };
        // what the 3x3 pixels' range alone leaves of a brighter history: it
        // is brought to the bright half's level, then mixed with the frame
        let brought_in = 0.452;
        let line = resolve(
            &image("a line", &|x, y| if (x, y) == (at_x, at_y) { LINE } else { frame(x, y) }),
            false,
        );
        assert!(line > 0.85, "a thin line's history was not kept past the pixels' range: {line}");
        let changed = resolve(&image("another image", &|x, y| frame(x, y) * 8.0), false);
        assert!(
            (changed - brought_in).abs() < 0.01,
            "a changed image's history was kept past the pixels' range: {changed}"
        );
        // (the centre's sample and a tenth of each of the four beside it,
        // one of them the bright half's)
        let fresh = resolve(&current, true);
        assert!((fresh - 0.125).abs() < 0.003, "a pixel without a history shows {fresh}");
    }
}
