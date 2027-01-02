// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lldrawpoolwaterexclusion.cpp, newview/lldrawpoolwaterexclusion.h
//     Copyright (C) 2013, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora Viewer renderer: wgpu on Vulkan (Metal on macOS), bindless textures,
//! sub-allocated geometry and multi-draw-indirect submission.
//!
//! Two halves: `main_thread` (the `Renderer` the scene uses: its stores,
//! the frame packet) and `renderer` (the passes, run by the render thread
//! of `render_thread`); see main_thread.rs for who owns what.

/// `env.wgsl` (the sky and scene shader), included once here. Read it
/// through [`env_wgsl`]: including it at every user, or reading one
/// shared static from every module, emits it in every codegen unit that
/// touches it (it was in the binary twice), so only the accessor below
/// touches this copy.
static ENV_WGSL: &str = include_str!("shaders/env.wgsl");

/// The baked `env.wgsl`, from its one copy above.
#[inline(never)]
pub(crate) fn env_wgsl() -> &'static str {
    ENV_WGSL
}

pub mod adapter_choice;
#[cfg(test)]
mod alpha_mask_tests;
pub mod arena;
mod aurora_map;
/// How dark it is for what the sky shows at night only (the northern
/// lights, the light pillars).
pub use aurora_map::night;
pub mod bc7;
mod blend_exact;
#[cfg(test)]
mod blend_exact_tests;
#[cfg(test)]
mod blend_tests;
mod bloom;
mod chunk_pool;
mod clouds;
pub mod clouds_noise;
mod compute_modules;
mod contact_shadows;
pub mod curvature;
mod cutout;
#[cfg(test)]
mod shade_light_tests;
#[cfg(test)]
mod shadow_plane_tests;
#[cfg(test)]
mod softbox_shadow_tests;
#[cfg(test)]
mod softbox_share_tests;
// (Vulkan only: Metal textures stay with wgpu's allocator)
mod debris;
#[cfg_attr(target_os = "macos", path = "dedicated_none.rs")]
mod dedicated;
mod device_lost;
mod dlss;
mod dlss_fg;
mod fg_count;
/// What the user runs to install NVIDIA's DLSS files (docs/DLSS.md).
pub const DLSS_SETUP: &str = if cfg!(windows) { "dlss-setup.ps1" } else { "dlss-setup.sh" };
/// Whether DLSS draws now: Preferences reads it each frame, since Streamline can
/// refuse after the device opened for it (`DlssSupport::Failed`). Cheap
/// once the device is open.
pub fn dlss_support() -> DlssSupport {
    dlss::support()
}
/// Tries DLSS again after Streamline refused it (Preferences' button,
/// `DlssSupport::Failed`, or under Ray Reconstruction once refused):
/// Streamline's start is asked again, Ray Reconstruction too, and each
/// renderer makes its DLSS anew at its next frame. Preferences shows Ready again
/// only once a feature is made.
pub fn dlss_retry() {
    dlss::retry();
}
/// DLSS draws in FSR's place: the setting (`RenderSettings::dlss`), unless
/// `AURORA_DLSS` overrides it for this launch (dlss.rs). Preferences asks
/// it too, so that its page names what draws.
pub fn dlss_wanted(setting: bool) -> bool {
    dlss::wanted(setting)
}
/// The folder DLSS takes the user's files from, which Preferences' install
/// writes: `AURORA_DLSS_DIR`, else [`dlss_default_folder`]. None in a build
/// without DLSS.
pub fn dlss_folder() -> Option<std::path::PathBuf> {
    dlss::folder_named().map(std::path::PathBuf::from)
}
/// The folder the viewer creates for the DLSS files when `AURORA_DLSS_DIR`
/// names none: `aurora-dlss` in the user's local data folder. None in a
/// build without DLSS, which never creates it.
pub fn dlss_default_folder() -> Option<std::path::PathBuf> {
    dlss::default_folder().map(std::path::PathBuf::from)
}
/// Whether MetalFX draws now: Preferences reads it each frame, since MetalFX
/// can refuse a scaler after the device opened (`MetalFxSupport::Failed`).
pub fn metalfx_support() -> MetalFxSupport {
    metalfx::support()
}
/// MetalFX draws in FSR's place: the setting (`RenderSettings::metalfx`),
/// unless `AURORA_METALFX` overrides it for this launch (metalfx.rs), and
/// only on macOS. Preferences asks it too, so that its page names what draws.
pub fn metalfx_wanted(setting: bool) -> bool {
    metalfx::wanted(setting)
}
/// MetalFX can read FSR's reactive mask on this Mac (macOS 14.4 and
/// later): Preferences greys its experimental switch otherwise.
pub fn metalfx_reactive_supported() -> bool {
    metalfx::reactive_supported()
}
/// MetalFX reads FSR's reactive mask: the setting
/// (`RenderSettings::metalfx_reactive`), unless `AURORA_METALFX_REACTIVE`
/// overrides it for this launch, where the system has it (metalfx.rs).
pub fn metalfx_reactive_wanted(setting: bool) -> bool {
    metalfx::reactive_wanted(setting)
}
/// Whether MetalFX interpolates frames now: Preferences reads it each
/// frame, since MetalFX can refuse an interpolator after the device opened
/// (`MetalFxSupport::Failed`).
pub fn metalfx_fg_support() -> MetalFxSupport {
    metalfx_fg::support()
}
/// MetalFX generates frames: the setting (`RenderSettings::metalfx_fg`),
/// unless `AURORA_METALFX_FG` overrides it for this launch (metalfx_fg.rs),
/// and only on macOS.
pub fn metalfx_fg_wanted(setting: bool) -> bool {
    metalfx_fg::wanted(setting)
}
/// DLSS frame generation is wanted, for the setting given:
/// `AURORA_DLSS_FG` wins over it (what `RenderSettings::frame_generation`
/// asks), so that Preferences shows its status when the variable turns it on.
pub fn dlss_fg_wanted(setting: bool) -> bool {
    dlss::fg_wanted(setting)
}
pub use device_lost::{
    GPU_WORK_NONE, GPU_WORK_VERDICTS, ever_lost, in_guarded_drop, in_guarded_poll, in_guarded_start, in_guarded_ui_upload,
    is_drop_loss_panic, is_loss_panic, is_poll_loss_panic, is_start_loss_panic, loss_details, start_guarded,
};
mod bokeh;
mod dof;
mod drawn_pick;
mod equirect;
mod exposure;
pub mod far_objects;
pub mod far_survey;
pub mod far_terrain;
pub mod fg_interface;
mod fg_labels;
mod film_readback;
mod fit_clip;
mod local_exposure;
pub use fit_clip::FitClipParams;
pub use lens_points::{Opening, joined_by, lens_point, own_blur};
pub use true_lens::lens_bytes;
mod fog;
mod frame_gen;
mod frame_gen_present;
pub mod frame_priority;
mod fsr;
#[cfg_attr(target_os = "macos", path = "geometry_memory_none.rs")]
mod geometry_memory;
pub mod gi;
pub mod gift_light;
pub mod gpu_alloc;
pub mod gpu_cull;
pub mod gpu_diagnostics;
pub mod gpu_outside;
pub mod gpu_times;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod gpu_validation;
mod gtao;
mod helpers;
mod histogram;
mod host_memory;
mod host_pool;
pub mod hud;
mod hud_layer;
mod label_depth;
mod lamp_casters;
mod lens_points;
pub mod light_list;
#[cfg(test)]
mod light_skip_tests;
pub mod light_tiles;
mod light_trail;
pub mod look_thumbs;
pub mod looks;
pub mod main_thread;
#[cfg(test)]
mod metal_shader_tests;
mod metalfx;
mod metalfx_fg;
mod motion_blur;
mod motion_debug;
mod motion_history;
mod occlusion;
pub mod oit_stochastic;
mod outside;
pub mod pacing;
mod packet;
pub mod panorama;
mod part_pick;
mod pick;
mod picture_sum;
pub mod pipeline_cache;
#[cfg(test)]
mod portal_tests;
pub mod present;
mod present_apart;
pub mod present_gate;
pub mod preview;
mod preview_blend;
mod preview_mesh;
mod preview_mips;
mod preview_veil;
pub mod probes;
pub mod projector_shadows;
#[cfg(test)]
mod puddle_tests;
mod readback;
mod render_thread;
pub use render_thread::{ON_HANDED, ON_PRESENTED};
mod renderer;
mod rlva;
mod rt_aside;
#[cfg(test)]
mod rt_flags_tests;
mod rt_gi_counts;
mod rt_gi_probes;
mod rt_hit_light;
mod rt_levels;
mod rt_light_changes;
mod rt_lights_debug;
mod rt_noise;
mod rt_retirement;
mod rt_shadows;
pub mod second_view;
mod selection;
mod setup_work;
mod shade_once;
mod shader_paths;
pub mod shader_prune;
pub mod shader_reload;
pub mod shadow_cull;
mod shadow_merge;
mod shadow_occlusion;
mod shutter;
mod skin_products;
pub(crate) mod skin_slots;
mod soft_shadows;
#[cfg(test)]
mod specular_aa;
pub mod spirv_fix;
#[cfg(test)]
mod staging_bench;
pub mod stars;
pub mod start_progress;
pub mod stereo_view;
mod strobe;
mod sun_shafts;
#[cfg(test)]
mod terrain_tests;
#[cfg(test)]
mod test_gpu;
pub mod tex_anim;
pub mod texture_costs;
pub mod textures;
pub mod thread_cpu;
pub mod thumbnail;
mod true_lens;
pub mod types;
mod ui_blur;
mod ui_frame;
mod ui_glass;
pub mod ui_kept;
pub mod ui_moment;
pub mod ui_pulse;
mod ui_soft;
mod ui_textures;
mod ui_world;
pub mod upload;
mod vr_control;
pub mod vram;
pub mod vulkan_drivers;
pub mod vulkan_layers;
pub mod water_effects;
pub mod water_fft;
pub mod water_gate;
#[cfg(test)]
mod water_mirror_tests;
mod water_ocean_gpu;
mod water_optics;
pub mod water_sea;
pub mod water_shore;
mod water_wake;
pub use rt_shadows::LampQuality;
pub use rt_shadows::ab_records_off;
pub use thumbnail::{THUMBNAIL_MAX, Thumbnail};
pub use vr_control::{HeadPose, VrState};
/// Whether a VR headset is ready now (`xr_device::headset_ready`), for the
/// restart that brings VR when the headset came after startup; not probed
/// on macOS yet (its Metal path is unvalidated).
pub fn vr_headset_ready() -> bool {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    return xr_device::headset_ready();
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    false
}
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
mod vr_mirror;
pub mod write_staging;
pub mod writes;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod xr_device;
#[cfg(target_os = "macos")]
#[path = "xr_metal.rs"]
mod xr_device;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
mod xr_frame;
pub use water_effects::{RAIN_GROUND_SIZE, RainGround, WaterEffects, WaterEvent, WaterGround};

pub use arena::MeshAlloc;
pub use skin_slots::{SkinSlotCounts, SkinSlotSample, SkinSlotWeights};
// What a tile of a photo draws around what it keeps, for the bloom, the
// depth of field and the contact shadows (snapshot tiles in the viewer).
pub use bloom::tile_reach as bloom_tile_reach;
pub use clouds::type_of_shadow as clouds_type_of_shadow;
pub use contact_shadows::tile_reach as contact_tile_reach;
pub use dof::tile_reach as dof_tile_reach;
pub use drawn_pick::{Drawn, DrawnFace, DrawnMode};
pub use equirect::{Answer as EquirectAnswer, CAPTURE_CAMERAS, CaptureCamera, EquirectJob, pixel_direction};
pub use film_readback::{FilmFrame, FilmRequest, LIVE_FILM_FRAMES, Shutter, overlay_rect};
pub use gpu_cull::set_whole_chunk_uploads;
pub use histogram::HISTOGRAM_BINS;
pub use hud::HudView;
pub use label_depth::{WORLD_OVERLAY_NEAR_W, clip_world_line, world_label_at, world_label_of, world_line_at};
pub use main_thread::{GpuInfo, Renderer, VulkanLimits};
pub use outside::{OutsideEvent, OutsideFrame, same_picture};
/// The window's settings trace nothing for DLSS Ray Reconstruction
/// (`RenderSettings::dlss_rr`) to clean up: Preferences says so when it is
/// chosen and ready.
pub use renderer::rr_untraced as dlss_rr_untraced;
pub use renderer::{CASCADES, RenderError, eye_view_proj};

/// DLSS frame generation can be chosen: Streamline, started on the
/// device, supports it (Linux's sl-ngx with frame generation, Windows'
/// Streamline with it loaded; dlss.rs).
pub fn dlss_fg_ready() -> bool {
    dlss::fg_ready()
}
/// Why DLSS frame generation cannot be chosen, when Streamline said why
/// (dlss.rs): what Preferences says under it. None while it can, and in a
/// build or start where Streamline was not asked.
pub fn dlss_fg_unavailable() -> Option<DlssFgUnavailable> {
    dlss::fg_unavailable()
}
/// The DLSS frame generation setting as the renderer is about to be made
/// (before `Renderer::new`): on Windows, Streamline loads frame generation
/// at its start only when it is wanted then.
pub fn dlss_fg_at_start(setting: bool) {
    dlss::set_fg_at_start(setting);
}
/// The DLSS frame generation setting `setting` takes effect only after a
/// restart: on Windows, Streamline loaded frame generation, or not, at its
/// start.
pub fn dlss_fg_restart(setting: bool) -> bool {
    dlss::fg_restart(setting)
}
/// NVIDIA Reflex as it is asked for, for the setting given
/// (`RenderSettings::dlss_reflex`): `AURORA_DLSS_REFLEX` wins over it, so
/// that Preferences shows what runs. Frame generation raises it to On
/// ([`DlssReflex::with_fg`]).
pub fn dlss_reflex_wanted(setting: DlssReflex) -> DlssReflex {
    dlss::reflex_wanted(setting)
}
/// Reflex can run, and its setting take effect, in this start: Windows'
/// Streamline with Reflex loaded and supported; on Linux, a device whose
/// sl-ngx presenter has `VK_NV_low_latency2` (whether the presenter runs
/// now is `dlss_fg_status` and `dlss_reflex_alone`) (dlss.rs).
pub fn dlss_reflex_ready() -> bool {
    dlss::reflex_ready()
}
/// The Reflex setting as the renderer is about to be made (before
/// `Renderer::new`): on Windows, Streamline loads Reflex at its start only
/// when it, or frame generation, is wanted then.
pub fn dlss_reflex_at_start(setting: DlssReflex) {
    dlss::set_reflex_at_start(setting);
}
/// The Reflex setting `setting` takes effect only after a restart: on
/// Windows, Streamline started without Reflex loaded.
pub fn dlss_reflex_restart(setting: DlssReflex) -> bool {
    dlss::reflex_restart(setting)
}
/// DLSS frame generation runs in the window, under Fifo: the frame cap
/// stands aside (dlss_fg.rs; Linux only, Windows' Streamline paces its
/// own presents).
pub use dlss_fg::running as dlss_fg_running;
/// DLSS frame generation as it runs in the window, over the last second:
/// what shows its frames, Reflex, frames shown per frame drawn and both
/// rates (dlss_fg.rs), for Preferences.
pub use dlss_fg::{
    FgHeld as DlssFgHeld, FgRefusal as DlssFgRefusal, FgShown as DlssFgShown, FgStatus as DlssFgStatus, ReflexAlone as DlssReflexAlone,
    reflex_alone as dlss_reflex_alone, status as dlss_fg_status,
};

/// How many frames DLSS frame generation makes for each one drawn, and why
/// fewer than chosen (fg_count.rs).
pub use fg_count::{
    FG_FRAMES_MOST as DLSS_FG_FRAMES_MOST, FgCount as DlssFgCount, FgFewer as DlssFgFewer, FgLimit as DlssFgLimit, dlss_fg_count,
    dlss_fg_frames_blocked, dlss_fg_frames_wanted, dlss_fg_limit_offered,
};

/// The DLSS folder's sl-ngx against this viewer's (Linux; dlss.rs): one
/// built for another viewer version is updated in the background at the
/// start, and used from the next.
#[derive(Clone, Debug, PartialEq)]
pub enum DlssUpdate {
    /// nothing to say: the folder has this viewer's sl-ngx, or no DLSS
    None,
    /// being built now
    Running,
    /// built: used from the next start
    Done,
    /// NVIDIA's licence changed since the install: the setup script, run
    /// by hand, shows it
    Licence,
    /// not updated, with the script's last line or why it did not run
    Failed(String),
}

/// sl-ngx's update for this viewer, for Preferences.
pub fn dlss_update() -> DlssUpdate {
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    {
        use dlss::update::State;
        match dlss::update::state() {
            State::Unknown | State::Current => DlssUpdate::None,
            State::Running => DlssUpdate::Running,
            State::Done(_) => DlssUpdate::Done,
            State::Licence => DlssUpdate::Licence,
            State::Failed(why) => DlssUpdate::Failed(why),
        }
    }
    #[cfg(not(all(feature = "dlss", target_os = "linux")))]
    DlssUpdate::None
}
/// DLSS Ray Reconstruction can be chosen: the device was opened with its
/// extensions and Streamline did not refuse it (dlss.rs).
pub fn dlss_rr_ready() -> bool {
    dlss::rr_ready()
}
/// The device was opened with DLSS Ray Reconstruction's extensions
/// (dlss.rs).
pub fn dlss_rr_device() -> bool {
    dlss::rr_device()
}
/// Streamline offered DLSS Ray Reconstruction on this device, then refused it (its
/// feature, or the video memory): [`dlss_retry`] asks again. Unlike Streamline
/// saying it is not available there, which no retry changes (dlss.rs).
pub fn dlss_rr_refused() -> bool {
    dlss::rr_refused_here()
}
/// DLSS Ray Reconstruction refused for a photo or film frame on this device:
/// the captures as large draw super resolution, the window keeps it, until
/// one draws with it again ([`dlss_rr_snapshot_waits`]), [`dlss_retry`],
/// another model or the next device (dlss.rs).
pub fn dlss_rr_snapshot_refused() -> bool {
    dlss::snapshot_rr_refused_here()
}
/// That refusal is tried again by itself, at a photo or film that begins
/// with enough more video memory free; if not, only [`dlss_retry`] or
/// another model does.
pub fn dlss_rr_snapshot_waits() -> bool {
    dlss::snapshot_rr_waits()
}
// What a tile of a photo draws around what it keeps for the soft shadows.
pub use render_thread::on_render_thread;
pub use soft_shadows::tile_reach as soft_shadow_tile_reach;
pub use textures::{MASK_CUTOFF, MipLevel, alpha_coverage, build_mips, build_mips_alpha_weighted, preserve_alpha_coverage};
pub use types::*;
pub use ui_blur::{blurred_backdrop, set_ui_blur};
pub use ui_frame::{EguiFrame, EguiHandOver, vr_hint_marker};
pub use ui_glass::{glass_diamond, glass_panel, glass_panel_faded, glass_panel_over, glass_region, scale_glass_radius};
pub use ui_soft::soften;
pub use ui_world::end_world_labels;
pub use upload::{StagedMesh, StagedTexture, StagingPool, TexelFormat};

pub use egui;
pub use egui_wgpu;
pub use wgpu;

/// Native graphics API for this platform.
pub const BACKENDS: wgpu::Backends = if cfg!(target_os = "macos") {
    wgpu::Backends::METAL
} else {
    wgpu::Backends::VULKAN
};

/// common.wgsl, shadow_plane.wgsl, softbox_shadow.wgsl and
/// water_spectrum.wgsl, included once each here and read through their
/// accessors (never inlined): a const or a static read from many modules is
/// emitted in every codegen unit that touches it, and the files were in the
/// binary two and three times.
static COMMON_WGSL: &str = include_str!("shaders/common.wgsl");
static SHADOW_PLANE_WGSL: &str = include_str!("shaders/shadow_plane.wgsl");
static WATER_SPECTRUM_WGSL: &str = include_str!("shaders/water_spectrum.wgsl");
/// The softbox's shadow filter, a file of its own: the frames without a light
/// with a size leave it out (`ShaderPaths::SOFTBOX`).
static SOFTBOX_SHADOW_WGSL: &str = include_str!("shaders/softbox_shadow.wgsl");

/// common.wgsl alone, from its one copy above.
#[inline(never)]
pub(crate) fn common_wgsl() -> &'static str {
    COMMON_WGSL
}

/// shadow_plane.wgsl alone, from its one copy above.
#[inline(never)]
pub(crate) fn shadow_plane_wgsl() -> &'static str {
    SHADOW_PLANE_WGSL
}

/// softbox_shadow.wgsl alone, from its one copy above.
#[inline(never)]
pub(crate) fn softbox_shadow_wgsl() -> &'static str {
    SOFTBOX_SHADOW_WGSL
}

/// water_spectrum.wgsl alone, from its one copy above.
#[inline(never)]
pub(crate) fn water_spectrum_wgsl() -> &'static str {
    WATER_SPECTRUM_WGSL
}

/// common.wgsl + shadow_plane.wgsl + softbox_shadow.wgsl +
/// water_spectrum.wgsl together, as the scene module takes them: built once
/// from the copies above, so the binary holds each file once and only this
/// text (280 KB) exists twice, in memory.
static COMMON_SHADER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    [
        crate::common_wgsl(),
        crate::shadow_plane_wgsl(),
        crate::softbox_shadow_wgsl(),
        crate::water_spectrum_wgsl(),
    ]
    .join("\n")
});

/// The combined common shader, built once (see [`COMMON_SHADER`]).
#[inline(never)]
pub(crate) fn common_shader() -> &'static str {
    &COMMON_SHADER
}

/// object.wgsl, included once here; read it through [`object_wgsl`].
static OBJECT_WGSL: &str = include_str!("shaders/object.wgsl");

/// The baked object.wgsl, from its one copy above.
#[inline(never)]
pub(crate) fn object_wgsl() -> &'static str {
    OBJECT_WGSL
}

/// The baked shader, or its files read from the source checkout: in the
/// offline demo with `AURORA_DEMO_WATER_SHADERS=1` (material iteration),
/// and in a development build that reloads its shaders (shader_reload.rs).
/// Normal viewers always use their baked shaders.
pub(crate) fn water_shader_source(files: &[&str], baked: &'static str) -> std::borrow::Cow<'static, str> {
    let demo = std::env::var_os("AURORA_DEMO").is_some() && std::env::var("AURORA_DEMO_WATER_SHADERS").as_deref() == Ok("1");
    let reload = files.iter().all(|f| shader_reload::reloadable(f)) && shader_reload::active();
    if !demo && !reload {
        return baked.into();
    }
    // the demo alone reads its build's own checkout, or keeps the baked shader
    let demo_folder = match (demo && !reload).then(shader_reload::demo_folder) {
        Some(None) => return baked.into(),
        found => found.flatten(),
    };
    let mut source = String::new();
    for file in files {
        let text = match demo_folder {
            Some(dir) => std::fs::read_to_string(dir.join(file)).map(std::sync::Arc::<str>::from),
            None => shader_reload::read(file),
        };
        match text {
            Ok(text) => {
                source.push_str(&text);
                source.push('\n');
            }
            Err(error) => {
                log::warn!("shader from the checkout {file}: {error}; using baked source");
                return baked.into();
            }
        }
    }
    crate::compute_modules::from_the_checkout();
    source.into()
}

/// common.wgsl, shadow_plane.wgsl, softbox_shadow.wgsl and water_spectrum.wgsl
/// as they are, the tests of the optional shader paths in (shader_paths.rs):
/// the scene's pipelines take it through `ShaderPaths::apply` (`renderer::common_shader_for`).
pub(crate) fn common_shader_text() -> std::borrow::Cow<'static, str> {
    water_shader_source(
        &["common.wgsl", "shadow_plane.wgsl", "softbox_shadow.wgsl", "water_spectrum.wgsl"],
        crate::common_shader(),
    )
}

/// The common shader of the modules that compile every optional path (fog,
/// the debris): without their tests, as before the paths
/// (`ShaderPaths::apply`). The long light list alone is left out: they take
/// the lights of the frame uniform.
pub(crate) fn common_shader_source() -> std::borrow::Cow<'static, str> {
    use shader_paths::ShaderPaths;
    ShaderPaths::ALL.without(ShaderPaths::LIGHTS).apply(&common_shader_text()).into()
}

/// The line of object.wgsl that lights a legacy face with the local lights
/// under a classic sky: its colour and its highlights in one walk.
const ONE_LAMP_WALK: &str = "local = legacy_local(m.color.rgb, m.legacy_spec, m.legacy_env, m.n, v, in.world_pos, in.clip.xy);";
/// The same light from a walk for each ([`two_lamp_walks`]).
const TWO_LAMP_WALKS: &str = "local = ll_local_diffuse(m.color.rgb, m.n, in.world_pos, in.clip.xy)
                + legacy_local_spec(m.legacy_spec, m.legacy_env, m.n, v, in.world_pos, in.clip.xy) * ll_local_scale();";

/// Whether a legacy face takes its colour and its highlights from one walk
/// of the lamps, `asked` being AURORA_LAMP_WALKS. Not on a Mac: Apple's
/// compiler for the M3 to the M5 refused pipelines written that way (#4687),
/// and no such Mac has tried this one yet.
fn one_lamp_walk(asked: Option<&str>, mac: bool) -> bool {
    match asked.map(str::trim) {
        Some("1") => true,
        Some("2") => false,
        _ => !mac,
    }
}

/// `source` (object.wgsl, or a module made of it) with the two walks of the
/// lamps `legacy_local` replaces: the same light, worked out twice
/// (light_skip_tests.rs compares them).
fn two_lamp_walks(source: &str) -> String {
    source.replace(ONE_LAMP_WALK, TWO_LAMP_WALKS)
}

/// Both paths skip the blend for a rigid vertex. Metal keeps the original
/// arithmetic for mixed weights: the sparse path differed for (0, 14, 0,
/// 65521) / 65535. Select both poses together, including on shader reload.
fn object_joint_products(source: std::borrow::Cow<'_, str>) -> std::borrow::Cow<'_, str> {
    if BACKENDS == wgpu::Backends::VULKAN {
        source
            .replace("return weighted_products(", "return weighted_products_sparse(")
            .into()
    } else {
        source
    }
}

/// object.wgsl as the device takes it: without the attributes of the early
/// depth test (`fs_blend_once`; `fs_depth_occlusion`, which then runs for
/// the texels the depth would have ruled out, and writes the same) where
/// the device does not know them, as on Metal. naga refuses a whole module
/// for one entry point it cannot read, so every module made from
/// object.wgsl (the scene, the stochastic transparency, the impostors)
/// takes it from here (#3751). With two walks of the lamps on a Mac
/// ([`one_lamp_walk`]).
pub(crate) fn object_shader_source(features: wgpu::Features) -> String {
    let mut source = object_joint_products(water_shader_source(&["object.wgsl"], crate::object_wgsl()));
    if !one_lamp_walk(std::env::var("AURORA_LAMP_WALKS").ok().as_deref(), cfg!(target_os = "macos")) {
        source = two_lamp_walks(&source).into();
    }
    if features.contains(blend_exact::EARLY_TEST) {
        source.into_owned()
    } else {
        source
            .replace("@early_depth_test(force)", "")
            .replace("@early_depth_test(less_equal)", "")
    }
}

/// env.wgsl as the device takes it: without the early depth tests of deep
/// snow's surface (`fs_snow_mesh`, which then runs for the pixels the depth
/// would have ruled out, and writes the same) and of the water reflection's
/// gate (`fs_water_seen`, whose pipeline such a device does not make:
/// water_gate.rs) where the device does not know them, as
/// `object_shader_source` does for object.wgsl. Every module made from
/// env.wgsl takes it from here.
pub(crate) fn env_shader_source(features: wgpu::Features) -> String {
    let source = water_shader_source(&["env.wgsl"], crate::env_wgsl());
    if features.contains(blend_exact::EARLY_TEST) {
        source.into_owned()
    } else {
        source
            .replace("@early_depth_test(force)", "")
            .replace("@early_depth_test(less_equal)", "")
    }
}

const SSAO_SHADER: &str = concat!(include_str!("shaders/ssao_kernel.wgsl"), include_str!("shaders/ssao.wgsl"));

/// Whether FSR frame generation is on at the renderer's start
/// (`RenderSettings::fsr_fg`): the Vulkan device then takes a second queue
/// for its presents (frame_gen_present.rs). Set before `Renderer::new`.
pub fn set_fsr_fg_wanted(on: bool) {
    frame_gen_present::set_wanted(on);
}

/// FSR frame generation's frames shown and drawn a second, over the last
/// second, while it shows frames (frame_gen_present.rs); the counters of
/// the interface read it as DLSS frame generation's (`dlss_fg_status`).
pub fn fsr_fg_rates() -> Option<(f32, f32)> {
    frame_gen_present::rates()
}

#[cfg(test)]
mod shader_tests {
    use crate::pipeline_cache::CachedPipelines;

    #[test]
    fn rlva_sphere_shader_is_valid() {
        validate(include_str!("shaders/rlva.wgsl"));
        validate(include_str!("shaders/rlva_overlay.wgsl"));
        validate(include_str!("shaders/rlva_resolution.wgsl"));
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    #[test]
    fn headset_grade_shader_is_valid() {
        validate(crate::vr_mirror::HEADSET_GRADE_SHADER);
    }

    fn validate(src: &str) {
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("{}", e.emit_to_string(src));
        }
    }

    #[test]
    fn dlss_fg_mix_shader_is_valid() {
        validate(include_str!("shaders/dlss_fg_mix.wgsl"));
    }

    #[test]
    fn dlss_fg_ui_shader_is_valid() {
        validate(include_str!("shaders/dlss_fg_ui.wgsl"));
    }

    #[test]
    fn motion_history_shader_is_valid() {
        validate(include_str!("shaders/motion_history.wgsl"));
    }

    #[test]
    fn skin_products_shader_is_valid() {
        validate(include_str!("shaders/skin_products.wgsl"));
    }

    #[test]
    fn water_compute_shader_is_valid() {
        validate(include_str!("shaders/water_sim.wgsl"));
        validate(include_str!("shaders/water_wake.wgsl"));
    }

    #[test]
    fn refracted_water_caustics_shader_is_valid() {
        validate(&format!(
            "{}\n{}",
            crate::water_spectrum_wgsl(),
            include_str!("shaders/water_caustics.wgsl")
        ));
    }

    #[test]
    fn water_receivers_specialize_for_mask_and_blend_pipelines() {
        let source = format!("{}\n{}\n{}", crate::common_shader(), crate::object_wgsl(), crate::env_wgsl());
        let module = naga::front::wgsl::parse_str(&source).expect("scene shader parses");
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("scene shader validates");
        for entry in ["fs_mask", "fs_mask_g", "fs_blend"] {
            for coverage in [0.0, 1.0] {
                for early_discard in [0.0, 1.0] {
                    let mut constants = naga::back::PipelineConstants::default();
                    constants.insert("ALPHA_TO_COVERAGE".into(), coverage);
                    constants.insert("BLEND_EARLY_DISCARD".into(), early_discard);
                    let result = naga::back::pipeline_constants::process_overrides(
                        &module,
                        &info,
                        Some((naga::ShaderStage::Fragment, entry)),
                        &constants,
                    );
                    if let Err(error) = result {
                        panic!("{entry}, coverage {coverage}, early discard {early_discard}: {error:#?}");
                    }
                }
            }
        }
    }

    #[test]
    fn asset_preview_shader_is_valid() {
        validate(include_str!("shaders/preview.wgsl"));
        validate(include_str!("shaders/preview_outline.wgsl"));
        validate(include_str!("shaders/preview_mips.wgsl"));
    }

    #[test]
    fn scene_shader_is_valid() {
        let src = format!("{}\n{}\n{}", crate::common_shader(), crate::object_wgsl(), crate::env_wgsl());
        validate(&src);
        // and with the debris drawn as the scene module has them
        validate(&format!("{src}\n{}", include_str!("shaders/debris.wgsl")));
    }

    /// Mirrors `rain_veiled`'s water-side early exit (env.wgsl): when the
    /// camera is above water, ordinary blended faces behind the drawn
    /// surface (`over == 1`), or under the clip height when the surface is
    /// unknown (`over < 0`), keep their colour so the fullscreen rain pass
    /// alone hazes up to the water (`water_drawn_distance`). Portals never
    /// take that skip: they draw after `fs_rain_far` without water clipping.
    fn rain_veiled_skips_underwater_face(water_drawn_over: i32, world_z: f32, water_clip_z: f32, portal: bool) -> bool {
        !portal && (water_drawn_over == 1 || (water_drawn_over < 0 && world_z < water_clip_z))
    }

    #[test]
    fn rain_veiled_skips_underwater_faces_when_the_camera_is_above_water() {
        let clip = 20.0;
        // Behind the drawn water surface: no per-face haze on ordinary faces.
        assert!(rain_veiled_skips_underwater_face(1, 10.0, clip, false));
        assert!(rain_veiled_skips_underwater_face(1, 30.0, clip, false));
        // In front of the surface: haze may apply (faces above water).
        assert!(!rain_veiled_skips_underwater_face(0, 10.0, clip, false));
        assert!(!rain_veiled_skips_underwater_face(0, 30.0, clip, false));
        // Unknown surface: the clip height decides, as `water_clip_above`.
        assert!(rain_veiled_skips_underwater_face(-1, 19.0, clip, false));
        assert!(!rain_veiled_skips_underwater_face(-1, 20.0, clip, false));
        assert!(!rain_veiled_skips_underwater_face(-1, 21.0, clip, false));
        // Portals behind water still take the per-face veil: they bypass
        // water clipping and draw after fs_rain_far.
        assert!(!rain_veiled_skips_underwater_face(1, 10.0, clip, true));
        assert!(!rain_veiled_skips_underwater_face(1, 30.0, clip, true));
        assert!(!rain_veiled_skips_underwater_face(-1, 19.0, clip, true));

        // The shader keeps the same test after the camera-underwater exit,
        // gated so portals do not take it.
        let env = crate::env_wgsl().replace("\r\n", "\n");
        let body = &env[env.find("fn rain_veiled(").expect("rain_veiled")..env.find("fn snow_mesh_grid(").expect("after rain_veiled")];
        assert!(
            body.contains("fn rain_veiled(col: vec3<f32>, world: vec3<f32>, portal: bool)")
                && body.contains("if (!portal && !(WATER_CLIP == 1u && !water_clip_camera_under())) {")
                && body.contains("let over = water_drawn_over(world);")
                && body.contains("if (over == 1 || (over < 0 && world.z < water_clip_level(world))) { return col; }"),
            "rain_veiled must skip underwater faces with the water split's test, except portals"
        );
        assert!(
            body.find("camera_underwater()").expect("camera check") < body.find("water_drawn_over(world)").expect("water-side check"),
            "water-side skip follows the camera-underwater exit"
        );

        assert!(body.contains("if (dist < 12.0 || camera_underwater()) { return col; }"));

        // Ordinary faces reach the veil only after the water split.
        // Portals bypass it in both blend modes.
        let object = crate::object_wgsl();
        for entry in ["fs_blend", "fs_blend_once"] {
            let blend = fn_lines(object, entry).join("\n");
            let clip = if entry == "fs_blend" {
                "shows = (WATER_CLIP == 1u) == water_clip_above(in.world_pos);"
            } else {
                "if ((WATER_CLIP == 1u) != water_clip_above(in.world_pos)) {"
            };
            assert_eq!(blend.matches(clip).count(), 1, "{entry}");
            let (before, after) = blend.split_once(clip).unwrap();
            assert!(before.contains("m.color.a < rec.params.w"), "{entry}");
            assert!(after.contains("rain_veiled(c.rgb, in.world_pos, false)"), "{entry}");
            let portal = "rain_veiled(apply_fog(surface.color * frame.sky_cloud_pd2.w, in.world_pos), in.world_pos, true)";
            if entry == "fs_blend" {
                assert!(before.contains(portal) && after.contains("shade_material(in, m)"));
            } else {
                assert!(before.contains("if (glow8 == 0u)"));
                assert!(
                    before
                        .trim_end()
                        .ends_with("if (!portal && WATER_CLIP != 0u && !water_clip_camera_under()) {")
                );
                let (water, _) = after.split_once("if (contact_only)").expect("water before contact");
                assert!(water.contains("return BlendOnce();"), "water must also hide contact depth");
                assert!(after.contains("let pixel = blend_pixel(in.clip);") && after.contains(portal));
            }
        }
        let reflected = fn_lines(object, "fs_reflect_blend");
        assert!(reflected.iter().any(|line| line.contains("reflection_clip(in.world_pos)")));
        assert!(!reflected.iter().any(|line| line.contains("water_clip(")));
    }

    #[test]
    fn water_split_prefers_drawn_depth_and_skips_empty_texels() {
        let object = crate::object_wgsl();
        let above = fn_lines(object, "water_clip_above").join("\n");
        let (drawn, fallback) = above.split_once("return drawn == 0;").unwrap();
        assert!(drawn.contains("let drawn = water_drawn_over(world_pos);") && drawn.contains("if (drawn >= 0)"));
        assert!(!drawn.contains("water_clip_level("));
        assert!(fallback.contains("return world_pos.z >= water_clip_level(world_pos);"));
        for (entry, reject) in [
            ("depth_contact", "alpha < DEPTH_CONTACT_ALPHA"),
            ("fs_depth_opaque", "rec.base_color.a < 0.95"),
        ] {
            let depth = fn_lines(object, entry).join("\n");
            let (before, _) = depth.split_once("water_clip(").unwrap();
            assert!(before.contains(reject), "{entry}");
        }
    }

    /// Use the actual water projection/depth entry points with a constant
    /// material. Real triangles must survive the near plane from both sides,
    /// preserve rolled coverage and still fail the test behind opaque depth.
    #[test]
    fn water_mesh_depth_clamp_preserves_coverage_and_occlusion_on_gpu() {
        // The Windows checkout can use CRLF. Check entry extraction even
        // without an adapter, and keep its source independent of line endings.
        let env = crate::env_wgsl().replace("\r\n", "\n");
        let vertex =
            &env[env.find("@vertex\nfn vs_water(").expect("water vertex")..env.find("fn analytic_wave(").expect("end of water vertices")];
        let fragment = &env
            [env.find("@fragment\nfn fs_water(").expect("water fragment")..env.find("// Event history").expect("end of water fragments")];
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let fragment = crate::test_gpu::fragment_inv_w(fragment, &adapter);
        let features = adapter.features() & wgpu::Features::DEPTH_CLIP_CONTROL;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        }))
        .expect("GPU device");
        let source = format!(
            r#"
struct ProbeFrame {{view_proj:mat4x4<f32>}};
@group(0) @binding(0) var<uniform> frame:ProbeFrame;
fn world_clip(p:vec3<f32>)->vec4<f32> {{return frame.view_proj*vec4<f32>(p,1.0);}}
struct VsIn {{@builtin(vertex_index) vertex:u32,@builtin(instance_index) layer:u32}};
struct WaterOut {{@builtin(position) clip:vec4<f32>,@location(0) world_pos:vec3<f32>,@location(1) level:f32}};
struct VsOut {{@builtin(position) clip:vec4<f32>,@location(0) world_pos:vec3<f32>}};
fn water_vertex(input:VsIn)->WaterOut {{
    let corners=array<vec2<f32>,6>(vec2<f32>(-100.0,-100.0),vec2<f32>(100.0,-100.0),vec2<f32>(100.0,100.0),
        vec2<f32>(-100.0,-100.0),vec2<f32>(100.0,100.0),vec2<f32>(-100.0,100.0));
    let world=vec3<f32>(corners[input.vertex],20.0-f32(input.layer)*0.01);
    return WaterOut(frame.view_proj*vec4<f32>(world,1.0),world,20.0);
}}
fn water_pixel(surface:WaterOut)->vec4<f32> {{return vec4<f32>(0.0,0.0,1.0,1.0);}}
@vertex fn vs_exclusion(input:VsIn)->VsOut {{let water=water_vertex(input);return VsOut(water.clip,water.world_pos);}}
{vertex}
{fragment}
"#
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water mesh clamp"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(8 * 256),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (texture, view) = crate::renderer::make_view(
            &device,
            "mesh coverage",
            8,
            8,
            wgpu::TextureFormat::Rgba8Unorm,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        for samples in [1, 4] {
            let msaa = (samples > 1).then(|| {
                crate::renderer::make_view(
                    &device,
                    "mesh MSAA",
                    8,
                    8,
                    wgpu::TextureFormat::Rgba8Unorm,
                    samples,
                    wgpu::TextureUsages::RENDER_ATTACHMENT,
                )
            });
            let (_, depth) = crate::renderer::make_view(
                &device,
                "opaque depth",
                8,
                8,
                wgpu::TextureFormat::Depth32Float,
                samples,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            );
            for hardware in [false, true] {
                if hardware && features.is_empty() {
                    continue;
                }
                let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                    label: Some("water mesh depth"),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(if hardware { "vs_water" } else { "vs_water_unclipped" }),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: None,
                        unclipped_depth: hardware,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::Greater),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: samples,
                        ..Default::default()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(if hardware { "fs_water" } else { "fs_water_unclipped" }),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                    }),
                    multiview_mask: None,
                    cache: None,
                });
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    }],
                });
                for delta in [0.01f32, -0.01, 0.3, -0.3] {
                    for roll in [0.0, 0.35] {
                        let eye = glam::Vec3::new(0.0, 0.0, 20.0 + delta);
                        let up = glam::Quat::from_axis_angle(glam::Vec3::Y, roll) * glam::Vec3::Z;
                        let camera = glam::camera::rh::view::look_at_mat4(eye, eye + glam::Vec3::Y, up);
                        let projection =
                            glam::camera::rh::proj::directx::perspective_infinite_reverse(std::f32::consts::FRAC_PI_3, 1.5, 0.1);
                        queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&(projection * camera).to_cols_array()));
                        for occluder in [0.0, 0.75] {
                            let mut encoder = device.create_command_encoder(&Default::default());
                            {
                                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                        view: msaa.as_ref().map_or(&view, |(_, v)| v),
                                        depth_slice: None,
                                        resolve_target: msaa.as_ref().map(|_| &view),
                                        ops: wgpu::Operations {
                                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                                r: 1.0,
                                                g: 0.0,
                                                b: 0.0,
                                                a: 1.0,
                                            }),
                                            store: wgpu::StoreOp::Store,
                                        },
                                    })],
                                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                                        view: &depth,
                                        depth_ops: Some(wgpu::Operations {
                                            load: wgpu::LoadOp::Clear(occluder),
                                            store: wgpu::StoreOp::Store,
                                        }),
                                        stencil_ops: None,
                                    }),
                                    ..Default::default()
                                });
                                pass.set_pipeline(&pipeline);
                                pass.set_bind_group(0, &group, &[]);
                                pass.draw(0..6, 0..1);
                            }
                            encoder.copy_texture_to_buffer(
                                wgpu::TexelCopyTextureInfo {
                                    texture: &texture,
                                    mip_level: 0,
                                    origin: Default::default(),
                                    aspect: wgpu::TextureAspect::All,
                                },
                                wgpu::TexelCopyBufferInfo {
                                    buffer: &readback,
                                    layout: wgpu::TexelCopyBufferLayout {
                                        offset: 0,
                                        bytes_per_row: Some(256),
                                        rows_per_image: Some(8),
                                    },
                                },
                                wgpu::Extent3d {
                                    width: 8,
                                    height: 8,
                                    depth_or_array_layers: 1,
                                },
                            );
                            queue.submit([encoder.finish()]);
                            readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("water mesh readback"));
                            device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
                            let pixels = readback.get_mapped_range(..).expect("water mesh pixels");
                            for y in [0usize, 7] {
                                let covered =
                                    ((delta > 0.0 && y == 7) || (delta < 0.0 && y == 0)) && (occluder == 0.0 || delta.abs() < 0.1);
                                for x in 0..8 {
                                    assert_eq!(
                                        &pixels[y * 256 + x * 4..y * 256 + x * 4 + 4],
                                        if covered { &[0, 0, 255, 255] } else { &[255, 0, 0, 255] },
                                        "eye {delta}, roll {roll}, hardware {hardware}, samples {samples}, occluder {occluder}, pixel {x},{y}"
                                    );
                                }
                            }
                            drop(pixels);
                            readback.unmap();
                        }
                    }
                }
            }
        }
        // Two real water sheets project to the same pixels. A near-clamped
        // depth would merge them before near and make the last draw win.
        let (interface_tex, interface) = crate::renderer::make_view(
            &device,
            "water interface ordering",
            8,
            8,
            wgpu::TextureFormat::Depth32Float,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let interface_pipe = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("production water interface ordering"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_water_unclipped"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_water_interface"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &interface_pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        for delta in [0.01f32, 0.3] {
            let eye = glam::Vec3::new(0.0, 0.0, 20.0 + delta);
            let view = glam::camera::rh::view::look_at_mat4(eye, eye + glam::Vec3::Y, glam::Vec3::Z);
            let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(std::f32::consts::FRAC_PI_3, 1.5, 0.1);
            queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&(projection * view).to_cols_array()));
            let mut reference = None;
            for order in [[0u32, 1], [1, 0]] {
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("overlapping wave sheets"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &interface,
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
                    pass.set_pipeline(&interface_pipe);
                    pass.set_bind_group(0, &group, &[]);
                    for layer in order {
                        pass.draw(0..6, layer..layer + 1);
                    }
                }
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &interface_tex,
                        mip_level: 0,
                        origin: Default::default(),
                        aspect: wgpu::TextureAspect::DepthOnly,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &readback,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(256),
                            rows_per_image: Some(8),
                        },
                    },
                    wgpu::Extent3d {
                        width: 8,
                        height: 8,
                        depth_or_array_layers: 1,
                    },
                );
                queue.submit([encoder.finish()]);
                readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("interface order readback"));
                device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
                let pixels = readback.get_mapped_range(..).expect("interface order samples");
                let data = crate::readback::f32s(&pixels);
                let expected = 1.0 / (1.0 + (eye.z - 20.0) / (0.875 * (std::f32::consts::FRAC_PI_3 * 0.5).tan()));
                let row = data[7 * 64..7 * 64 + 8].to_vec();
                if let Some(previous) = &reference {
                    assert_eq!(&row, previous, "interface selection must be independent of draw order");
                }
                reference = Some(row);
                for x in 0..8 {
                    assert_eq!(data[x], 0.0, "air must not write an interface");
                    // Clipping a 200 m triangle to this tiny target leaves an
                    // interpolation error of about 1 mm (0.00035 at 0.3 m on an
                    // AMD Vulkan driver), well below the 1 cm sheet spacing
                    // (0.0078 between the two sheets at 0.3 m).
                    assert!(
                        (data[7 * 64 + x] - expected).abs() < 0.001,
                        "the nearest interface must win in either order, including before near: delta {delta}, order {order:?}, got {} expected {expected}",
                        data[7 * 64 + x]
                    );
                }
                drop(pixels);
                readback.unmap();
            }
        }
    }

    #[test]
    fn water_exclusion_mask_orders_real_surfaces_on_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let env = crate::env_wgsl();
        let depth = &env[env.find("fn water_interface_depth(").expect("depth")..env.find("// Event history").expect("end")];
        let depth = crate::test_gpu::fragment_inv_w(depth, &adapter);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water exclusion regression"),
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    r#"
struct Frame {{view_proj:mat4x4<f32>}};
@group(0) @binding(0) var<uniform> frame:Frame;
fn world_clip(p:vec3<f32>)->vec4<f32> {{return frame.view_proj*vec4<f32>(p,1.0);}}
struct WaterOut {{@builtin(position) clip:vec4<f32>,@location(0) world_pos:vec3<f32>}};
struct VsOut {{@builtin(position) clip:vec4<f32>,@location(0) world_pos:vec3<f32>}};
@vertex fn vertex(@builtin(vertex_index) v:u32,@builtin(instance_index) layer:u32)->WaterOut {{
    let corners=array<vec2<f32>,3>(vec2<f32>(-1.0,-1.0),vec2<f32>(3.0,-1.0),vec2<f32>(-1.0,3.0));
    let w=1.0+f32(layer);
    let world=vec3<f32>(corners[v]*w,w);
    // The clip position the frame's matrix gives this point: the depth
    // reads the fragment's 1/w, like the viewer's water.
    return WaterOut(vec4<f32>(corners[v]*w,0.5*w,w),world);
}}
{depth}
"#
                )
                .into(),
            ),
        });
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water mask test"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&group_layout)],
            immediate_size: 0,
        });
        let make_pipe = |entry: &str| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::R8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let water = make_pipe("fs_water_mask");
        let exclusion = make_pipe("fs_water_exclusion");
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut projection = glam::Mat4::IDENTITY;
        projection.z_axis.w = 1.0;
        projection.w_axis.w = 0.0;
        queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&projection.to_cols_array()));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let (mask_texture, mask) = crate::renderer::make_view(
            &device,
            "exclusion mask",
            8,
            8,
            wgpu::TextureFormat::R8Unorm,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let (_, depth_view) = crate::renderer::make_view(
            &device,
            "exclusion depth",
            8,
            8,
            wgpu::TextureFormat::Depth32Float,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(8 * 256),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for exclusion_layer in [0, 2] {
            for reverse in [false, true] {
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: None,
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &mask,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &depth_view,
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
                    pass.set_bind_group(0, &group, &[]);
                    let draws = [(&water, 1), (&exclusion, exclusion_layer)];
                    for i in if reverse { [1, 0] } else { [0, 1] } {
                        let (pipe, layer) = draws[i];
                        pass.set_pipeline(pipe);
                        pass.draw(0..3, layer..layer + 1);
                    }
                }
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &mask_texture,
                        mip_level: 0,
                        origin: Default::default(),
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &readback,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(256),
                            rows_per_image: Some(8),
                        },
                    },
                    wgpu::Extent3d {
                        width: 8,
                        height: 8,
                        depth_or_array_layers: 1,
                    },
                );
                queue.submit([encoder.finish()]);
                readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("mask readback"));
                device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
                let pixels = readback.get_mapped_range(..).expect("mask pixels");
                for y in 0..8 {
                    assert!(
                        pixels[y * 256..y * 256 + 8]
                            .iter()
                            .all(|p| *p == if exclusion_layer == 0 { 0 } else { 255 }),
                        "only an exclusion in front of water wins, in either draw order"
                    );
                }
                drop(pixels);
                readback.unmap();
            }
        }
    }

    /// Execute the production fog function, not a Rust mirror: distant targets
    /// beyond the same water exit must have identical attenuation/scattering.
    #[test]
    fn underwater_fog_stops_at_the_air_boundary_on_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter; water fog regression skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let common = crate::common_wgsl();
        let start = common.find("fn camera_water_level(").expect("production waterline function");
        let function = &common[start..];
        let end = function.find("\n// LLDrawPoolWaterExclusion").expect("end of camera/fog functions");
        let optics = crate::env_wgsl();
        let dielectric = &optics[optics.find("fn water_dielectric(").expect("dielectric helper")
            ..optics.find("fn water_underside(").expect("end of dielectric")];
        let source = format!(
            r#"
struct FogFrame {{camera_pos:vec4<f32>,params:vec4<f32>,water_params:vec4<f32>,water_fog:vec4<f32>,
    sun_color:vec4<f32>,sun_dir:vec4<f32>,sky_zenith:vec4<f32>,cam_up:vec4<f32>,water_air:vec4<f32>,
    water_void:vec4<f32>}};
var<private> enhanced:bool;
var<private> fine_wake:f32;
var<private> reflection:bool;
const FOLD_WATER_ABOVE: bool = false;
fn water_fx_on(bit:u32)->bool {{return (enhanced && bit==256u) || (fine_wake!=0.0 && bit==16u);}}
fn in_reflection_pass()->bool {{return reflection;}}
fn water_fx_bed(p:vec2<f32>)->vec2<f32> {{return vec2<f32>(0.0);}}
fn water_wake_sample(p:vec2<f32>,level:f32)->vec4<f32> {{return vec4<f32>(0.0,0.0,fine_wake,0.0);}}
fn water_fx_under_waves_noinline(p:vec3<f32>)->bool {{return false;}}
fn water_drawn_over(p:vec3<f32>)->i32 {{return -1;}}
var<private> frame:FogFrame;
@group(0) @binding(0) var<storage,read_write> result:array<vec4<f32>>;
{}
{}
{}
{}
@compute @workgroup_size(1)
fn probe(@builtin(global_invocation_id) id:vec3<u32>) {{
    frame.camera_pos=vec4<f32>(0.0,0.0,-2.0,0.0);
    frame.params=vec4<f32>(0.0);
    frame.cam_up=vec4<f32>(0.0);
    // (no void water of its own: the agent region's everywhere)
    frame.water_void=vec4<f32>(-1e30,-1e30,1e30,1e30);
    fine_wake=select(0.0,0.3,id.x==15u);
    reflection=id.x==14u;
    frame.water_params=vec4<f32>(1.0);
    frame.water_fog=vec4<f32>(0.05,0.12,0.18,1.0);
    frame.sun_color=vec4<f32>(select(1.0,0.0,id.x==9u));
    frame.sun_dir=vec4<f32>(0.0,0.0,1.0,0.0);
    frame.sky_zenith=vec4<f32>(select(0.3,0.0,id.x==9u));
    enhanced=id.x!=8u;
    if(id.x==10u) {{frame.camera_pos.z=-0.001;}}
    if(id.x==11u) {{frame.camera_pos.z=2.0;}}
    if(id.x==12u || id.x==14u) {{frame.camera_pos.z=0.1;frame.cam_up.w=0.35;}}
    if(id.x==13u) {{frame.camera_pos.z=-0.1;frame.cam_up.w=-0.35;}}
    if(id.x==15u) {{frame.camera_pos.z=0.1;}}
    if(id.x==18u) {{frame.camera_pos.z=0.001;}}
    if(id.x==19u) {{frame.camera_pos.z=2.0;}}
    if(id.x >= 20u) {{
        // Check both sides of the surface, with and without enhanced water.
        enhanced = (id.x & 1u) == 0u;
        frame.camera_pos.z = select(-2.0, 2.0, id.x >= 22u);
        let bed = vec3<f32>(0.0, 0.0, -4.0);
        frame.water_air.y = 0.0;
        let visible = water_fogs_source(bed);
        frame.water_air.y = 1.0;
        result[id.x * 2u] = vec4<f32>(select(0.0, 1.0, visible),
            select(0.0, 1.0, water_fogs_source(bed)), select(0.0, 1.0, camera_underwater()), 0.0);
        return;
    }}
    let targets=array<vec3<f32>,20>(vec3<f32>(0.0,0.0,2.0),vec3<f32>(0.0,0.0,200.0),
        vec3<f32>(2.0,0.0,2.0),vec3<f32>(200.0,0.0,200.0),
        vec3<f32>(0.0,0.0,-2.0),vec3<f32>(0.0,0.0,-20.0),vec3<f32>(0.0),vec3<f32>(0.0,0.0,-2.0),
        vec3<f32>(0.0,0.0,-20.0),vec3<f32>(0.0,0.0,-2.0),vec3<f32>(0.0,0.0,-2.0),vec3<f32>(0.0,0.0,-4.0),
        vec3<f32>(0.0,0.0,-20.0),vec3<f32>(0.0,0.0,-20.0),vec3<f32>(0.0,0.0,-20.0),vec3<f32>(0.0,0.0,-20.0),
        vec3<f32>(0.0,0.0,2.0),vec3<f32>(0.0,0.0,-2.0),vec3<f32>(0.0,0.0,-2.0),vec3<f32>(0.0,0.0,2.0));
    var fog=water_fog_view(targets[id.x],select(2.0,0.0,id.x==7u));
    // A real wave-interface hit is authoritative even when a local flat
    // boundary would incorrectly shorten that optical segment.
    if(id.x==16u || id.x==17u) {{fog=water_fog_segment(targets[id.x],2.0,0.001,0.0);}}
    result[id.x*2u]=vec4<f32>(fog.transmission,select(0.0,1.0,camera_underwater()));
    let angles=array<f32,7>(0.0,20.0,41.0,42.0,45.0,60.0,90.0);
    result[id.x*2u+1u]=vec4<f32>(fog.color,water_dielectric(sin(angles[min(id.x,6u)]*0.01745329252)));
}}
"#,
            crate::blend_tests::frame_accessors(common, &["frame_water_air"]),
            &function[..end],
            &common[common.find("fn water_fogs_source(").unwrap()..common.find("// Density of that fog").unwrap()],
            dielectric
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water fog boundary regression"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("water fog boundary regression"),
            layout: None,
            module: &shader,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fog samples"),
            size: 768,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fog sample readback"),
            size: crate::readback::readback_size(768),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: output.as_entire_binding(),
            }],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(24, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, 768);
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("fog sample readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
        let mapped = readback.get_mapped_range(..).expect("mapped fog samples");
        let samples = crate::readback::f32x4s(&mapped);
        for index in 20..24 {
            assert_eq!(samples[index * 2], [1.0, 0.0, 0.0, 0.0], "water visibility case {index}");
        }
        for (a, b) in [(0, 1), (2, 3)] {
            for component in 0..2 {
                for c in 0..3 {
                    assert!(
                        (samples[a * 2 + component][c] - samples[b * 2 + component][c]).abs() < 1e-5,
                        "air distance must not add water fog: {samples:?}"
                    );
                }
            }
        }
        for (c, _) in samples[8][..3].iter().enumerate() {
            assert!(samples[10][c] < samples[8][c], "longer submerged paths attenuate each wavelength");
            assert!(samples[19][c] < samples[9][c], "night scattering must not glow like daylight");
            assert_eq!(samples[12][c], 1.0, "zero path is clear");
            assert_eq!(samples[13][c], 0.0);
            assert_eq!(samples[14][c], 1.0, "zero density is clear");
            assert_eq!(samples[15][c], 0.0);
            assert!(
                (samples[20][c] - samples[8][c]).abs() < 1e-5,
                "water path attenuation must not fade with eye depth"
            );
            for index in [22, 32, 34] {
                assert!(
                    (samples[index][c] - samples[8][c]).abs() < 1e-5,
                    "real interface segments must not be shortened by a local air plane"
                );
            }
            assert!(
                (samples[36][c] - samples[20][c]).abs() < 5e-4,
                "submerged endpoints retain attenuation continuously across the waterline"
            );
            assert_eq!(samples[38][c], 1.0, "an all-air ray remains clear");
            assert_eq!(samples[39][c], 0.0);
        }
        assert!(
            samples[8][0] < samples[8][1] && samples[8][1] < samples[8][2],
            "warm wavelengths must disappear first"
        );
        assert_eq!(
            samples[16][0], samples[16][1],
            "disabled absorption uses Legacy scalar transmission"
        );
        assert_eq!(samples[16][1], samples[16][2]);
        assert_eq!(samples[24][3], 1.0, "a crest submerges a camera above the native plane");
        assert!(
            samples[24][0] < samples[24][1] && samples[24][1] < samples[24][2],
            "crest fog uses coloured extinction"
        );
        assert_eq!(samples[26][3], 0.0, "a trough exposes a camera below the native plane");
        assert_eq!(samples[28][3], 0.0, "reflections never enter the underwater path");
        assert_eq!(samples[30][3], 1.0, "GPU-only interaction displacement also submerges the camera");
        assert_eq!(samples[1][3], 1.0, "a horizontal underwater ray has total internal reflection");
        assert_eq!(samples[3][3], 1.0, "grazing underwater rays retain physical total reflection");
        assert!(samples[9][3] < 0.15, "a 45-degree upward ray must mostly transmit the exterior");
        assert!(samples[11][3] < 0.03, "a 60-degree upward ray must not become a bottom mirror");
        assert!(
            (samples[13][3] - 0.02037).abs() < 0.0001,
            "normal-incidence water reflection is about two percent"
        );
        assert!(samples.iter().flatten().all(|v| v.is_finite() && *v >= 0.0));
    }

    /// The statements of vertex entry point `entry` that lead to its
    /// position: model matrix, morph, rest, placed vertex and clip position.
    fn position_steps<'a>(src: &'a str, entry: &str) -> Vec<&'a str> {
        let start = src.find(&format!("fn {entry}(")).unwrap_or_else(|| panic!("{entry} not found"));
        let body = &src[start..];
        let end = body.find("\n}").unwrap_or(body.len());
        body[..end]
            .lines()
            .map(str::trim)
            .filter(|l| {
                ["let model =", "let morph =", "let rest =", "let ep =", "out.clip ="]
                    .iter()
                    .any(|prefix| l.starts_with(prefix))
            })
            .collect()
    }

    /// The depth prepass draws the terrain with `vs_depth`, and without
    /// multisampling the scene pass tests `vs_terrain` against that depth
    /// (`GreaterEqual`): both must reach the position by the same
    /// operations. When only the prepass placed its vertices relative to
    /// the eye, patches of terrain failed the test and showed the sky.
    #[test]
    fn terrain_position_is_the_depth_prepass_position() {
        let prepass = position_steps(crate::object_wgsl(), "vs_depth");
        let scene = position_steps(crate::env_wgsl(), "vs_terrain");
        assert_eq!(prepass.len(), 5, "{prepass:?}");
        assert_eq!(prepass, scene);
        // the opaque PBR terrain shares that prepass
        assert_eq!(position_steps(crate::env_wgsl(), "vs_terrain_pbr"), scene);
    }

    /// The same for the objects: the depth prepasses draw the opaque faces
    /// with `vs_depth` (the single-sample one, and with MSAA the one of
    /// the scene pass's own depth) and the scene pass tests `vs_main`
    /// against that depth. Plain, worn, rigged and anchored faces all go
    /// through `eye_model` in both.
    #[test]
    fn object_position_is_the_depth_prepass_position() {
        let src = crate::object_wgsl();
        let prepass = position_steps(src, "vs_depth");
        let scene = position_steps(src, "vs_main");
        assert_eq!(prepass.len(), 5, "{prepass:?}");
        assert_eq!(prepass, scene);
        // the prepass that draws GTAO's mesh normals as well (#993)
        assert_eq!(position_steps(src, "vs_depth_normal"), scene);
        // and its masked, portal-clipped and contact faces
        assert_eq!(position_steps(src, "vs_depth_mask_normal"), scene);
        assert_eq!(position_steps(src, "vs_coverage"), scene);
        assert_eq!(position_steps(src, "vs_fiber_depth"), scene);
        assert_eq!(position_steps(src, "vs_fiber_depth_normal"), scene);
    }

    /// Exercise the Vulkan writer even on CI machines without a GPU.
    /// The ordinary scene test uses the default overrides (no depth cull).
    #[test]
    fn material_passes_translate_to_spirv_with_depth_culling_and_dry_avatars() {
        use naga::ShaderStage::{Compute, Fragment, Vertex};
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let features = crate::blend_exact::EARLY_TEST | crate::blend_exact::TWO_SOURCES;
        let src = crate::renderer::scene_shader_source(features, crate::shader_paths::ShaderPaths::ALL);
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        for (stage, entry) in [
            (Compute, "cs_depth_commands"),
            (Vertex, "vs_coverage"),
            (Vertex, "vs_fiber_depth"),
            (Vertex, "vs_fiber_depth_normal"),
            (Fragment, "fs_opaque"),
            (Fragment, "fs_blend_once"),
            (Fragment, "fs_blend_over"),
            (Fragment, "fs_blend_glow"),
            (Fragment, "fs_blend_both"),
        ] {
            let constants = [
                ("DEPTH_FACE_CULL", 1.0),
                ("FOLD_AVATAR_NO_WATER", 1.0),
                ("FOLD_AVATAR_NO_SNOW", 1.0),
            ];
            crate::shader_prune::staged(&module, &info, stage, entry, &constants);
        }
    }

    #[test]
    fn fiber_depth_needs_both_entries_and_a_vertex_location_table() {
        let src = crate::object_wgsl();
        let fallback = ("vs_main", "vs_depth_mask_normal");
        let mut limits = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 7,
            ..Default::default()
        };
        assert_eq!(crate::renderer::fiber_depth_vertices(&limits, src), fallback);
        limits.max_storage_buffers_per_shader_stage = 8;
        assert_eq!(
            crate::renderer::fiber_depth_vertices(&limits, src),
            ("vs_fiber_depth", "vs_fiber_depth_normal")
        );
        for older in ["", "fn vs_fiber_depth(", "fn vs_fiber_depth_normal("] {
            assert_eq!(crate::renderer::fiber_depth_vertices(&limits, older), fallback);
        }
    }

    /// Equal operations give equal depths only if the compiler may not
    /// rearrange them differently in each shader: the three positions are
    /// declared invariant.
    #[test]
    fn prepass_and_scene_positions_are_invariant() {
        let object = crate::object_wgsl();
        let env = crate::env_wgsl();
        for (src, name) in [
            (object, "DepthOut"),
            (object, "DepthNormalOut"),
            (object, "DepthMaskOut"),
            (object, "VsOut"),
            (env, "TerrainOut"),
            (env, "TerrainPbrOut"),
        ] {
            let start = src.find(&format!("struct {name} {{")).unwrap_or_else(|| panic!("{name} not found"));
            let body = &src[start..];
            let body = &body[..body.find('}').unwrap_or(body.len())];
            assert!(body.contains("@invariant @builtin(position) clip: vec4<f32>"), "{name}: {body}");
        }
    }

    /// The trimmed lines of WGSL function `name` in `src`.
    fn fn_lines<'a>(src: &'a str, name: &str) -> Vec<&'a str> {
        let start = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("fn {name} not found"));
        let body = &src[start..];
        let end = body.find("\n}").unwrap_or(body.len());
        body[..end].lines().map(str::trim).collect()
    }

    fn has_line(lines: &[&str], line: &str, what: &str) {
        assert!(lines.contains(&line), "{what}: `{line}` not found in\n{}", lines.join("\n"));
    }

    /// The four number tables of the Avatar Studio's sky stay vectors: as
    /// arrays read by the loop's index they made AMD's Windows driver reset
    /// the card once splashes were drawn, whose shader holds that sky too
    /// (#6763).
    #[test]
    fn the_studio_sky_reads_its_numbers_from_vectors() {
        let sky = fn_lines(crate::common_wgsl(), "studio_sky_color");
        for table in ["bases", "heights", "speeds", "phases"] {
            let vector = format!("let {table} = vec4<f32>(");
            assert!(sky.iter().any(|line| line.starts_with(&vector)), "{table} is not a vec4<f32>");
        }
        let array = sky.iter().find(|line| !line.starts_with("//") && line.contains("array<f32"));
        assert_eq!(array, None, "an array of numbers in the studio's sky");
    }

    /// Without MSAA the masked faces of scene pass A pass only the surface
    /// the depth prepass kept (`Equal`, renderer.rs `MaskDepth`): a texel
    /// the prepass drops is not drawn at all. So the prepass must keep
    /// exactly the texels `fs_mask` keeps: the same alpha (texture alpha
    /// times face alpha, the face alpha alone for an emissive mask), the
    /// same test against the cutoff, the same texture coordinates. If this
    /// fails, a change reached one side only: change `prepass_mask_alpha`
    /// with `eval_material` (or `mask_color`), then update this test.
    #[test]
    fn prepass_keeps_the_masked_texels_the_scene_pass_draws() {
        let src = crate::object_wgsl();
        // the scene pass: alpha of the material, tested against the cutoff
        let material = fn_lines(src, "eval_material_base");
        has_line(&material, "var base_s = vec4<f32>(1.0);", "reserved white base texel");
        has_line(&material, "if (kind == 0u || rec.tex.x != 0u) {", "always sample the generic path");
        has_line(&material, "base_s = sample_tex(rec.tex.x, in.uv);", "eval_material base texel");
        has_line(
            &material,
            "m.color = vec4<f32>(base_s.rgb, base_s.a * rec.base_color.a);",
            "specialized blends keep the same alpha",
        );
        has_line(
            &material,
            "m.color = vec4<f32>(srgb_to_linear(base_s.rgb), base_s.a) * rec.base_color;",
            "eval_material PBR alpha",
        );
        has_line(
            &material,
            "m.color = vec4<f32>(srgb_to_linear(base_s.rgb * rec.base_color.rgb), base_s.a * rec.base_color.a);",
            "eval_material legacy alpha",
        );
        has_line(
            &material,
            "if (kind == 0u && (rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) {",
            "eval_material emissive mask",
        );
        has_line(&material, "m.color.a = rec.base_color.a;", "eval_material emissive mask alpha");
        // (blended faces alone thin out at the draw distance)
        has_line(&material, "m.color.a *= edge_alpha(in.record);", "eval_material draw-distance fade");
        let color_assignments: Vec<_> = material.iter().filter(|l| l.starts_with("m.color")).collect();
        assert_eq!(
            color_assignments.len(),
            5,
            "eval_material sets the colour elsewhere: {color_assignments:?}"
        );
        let snow = fn_lines(src, "avatar_snow_on");
        assert!(
            snow.iter().filter(|l| l.starts_with("m.color")).all(|l| l.ends_with("m.color.a);")),
            "the snow must keep the material's alpha: {snow:?}"
        );
        // (fs_mask_g is the scene pass's shader when the G-buffer is drawn)
        for entry in ["fs_mask", "fs_mask_g"] {
            let lines = fn_lines(src, entry);
            has_line(&lines, "let m = eval_material(in, front);", entry);
            has_line(&lines, "var alpha = mask_color(rec, m.color).a;", entry);
        }
        let mask = fn_lines(src, "mask_color");
        has_line(&mask, "let cutoff = mask_cutoff(rec);", "mask_color cutoff");
        has_line(
            &fn_lines(src, "mask_cutoff"),
            "return select(0.0, rec.params.w, (rec.flags.x & FLAG_ALPHA_MASK) != 0u);",
            "mask_cutoff",
        );
        // (an opaque face drawn masked while its level of detail fades
        // keeps its texels on both sides: only the fade's dither cuts it)
        has_line(
            &mask,
            "if (cutoff <= 0.0 || lod_fade_opaque(rec)) {",
            "mask_color cutoff 0 keeps the face",
        );
        has_line(&mask, "if (c.a < cutoff) {", "mask_color test");
        // the prepass: the same alpha, the same test
        let alpha = fn_lines(src, "prepass_mask_alpha");
        has_line(
            &alpha,
            "if (lod_fade_opaque(rec)) { return 1.0; }",
            "prepass_mask_alpha fading opaque face",
        );
        has_line(&alpha, "let t = sample_tex(rec.tex.x, uv).a;", "prepass_mask_alpha texel");
        has_line(
            &alpha,
            "return select(t, 1.0, (rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) * rec.base_color.a;",
            "prepass_mask_alpha rule",
        );
        for entry in ["fs_depth_mask", "fs_depth_mask_normal"] {
            let lines = fn_lines(src, entry);
            has_line(&lines, "let a = prepass_mask_alpha(rec, in.uv);", entry);
            has_line(&lines, "if (a < mask_cutoff(rec) || edge_out(in.record, in.clip.xy)) {", entry);
        }
        // with MSAA: the scene pass's alpha to coverage and the MSAA
        // prepass's samples come from the same cover of the same alpha
        has_line(&mask, "return vec4<f32>(c.rgb, mask_cover(cutoff, c.a));", "mask_color cover");
        // and the scene pass that meets those samples writes the very value
        // the prepass wrote, after the same two fades
        let coverage = fn_lines(src, "mask_coverage");
        has_line(
            &coverage,
            "let cover = mask_cover(cutoff, prepass_mask_alpha(rec, uv));",
            "mask_coverage cover",
        );
        has_line(
            &coverage,
            "return select(cover, 1.0, cutoff <= 0.0 || lod_fade_opaque(rec));",
            "mask_coverage faces drawn whole",
        );
        for entry in ["fs_mask", "fs_mask_g"] {
            has_line(
                &fn_lines(src, entry),
                "if (MASK_EQUAL) { alpha = mask_coverage(rec, in.uv); }",
                entry,
            );
        }
        let msaa = fn_lines(src, "fs_depth_mask_a2c");
        has_line(&msaa, "portal_clip(rec, in.world_pos);", "fs_depth_mask_a2c portal");
        has_line(&msaa, "lod_fade_clip(rec, in.clip.xy);", "fs_depth_mask_a2c level fade");
        has_line(&msaa, "let cover = mask_coverage(rec, in.uv);", "fs_depth_mask_a2c cover");
        has_line(
            &msaa,
            "if (cover <= 0.0 || edge_out(in.record, in.clip.xy)) {",
            "fs_depth_mask_a2c edge fade",
        );
        // the same texture coordinates: vs_main (the plain mask prepass and
        // the scene pass) and diffuse_uv (vs_depth_mask_normal) agree on a
        // PBR face, animated or not, through te_uv / pbr_uv
        for name in ["vs_depth_mask_normal", "vs_fiber_depth", "vs_fiber_depth_normal"] {
            has_line(
                &fn_lines(src, name),
                "out.uv = diffuse_uv(face_st(in, rec), rec, frame.anim_clock.zw);",
                name,
            );
        }
        let vs_main = fn_lines(src, "vs_main");
        has_line(&vs_main, "st = tex_anim_st(st, rec, frame.anim_clock.zw);", "vs_main animation");
        has_line(&vs_main, "out.uv = vec2<f32>(st.x, 1.0 - st.y);", "vs_main animated legacy uv");
        has_line(&vs_main, "out.uv = te_uv(st, rec);", "vs_main uv");
        let diffuse = fn_lines(src, "diffuse_uv");
        has_line(&diffuse, "let a = tex_anim_st(st, rec, clock);", "diffuse_uv animation");
        has_line(&diffuse, "return vec2<f32>(a.x, 1.0 - a.y);", "diffuse_uv animated legacy uv");
        has_line(&diffuse, "return pbr_uv(a, rec.uv_st, rec.params.x);", "diffuse_uv animated PBR uv");
        has_line(&diffuse, "return te_uv(st, rec);", "diffuse_uv still uv");
        has_line(&fn_lines(src, "te_uv"), "return pbr_uv(uv, rec.uv_st, rec.params.x);", "te_uv PBR");
    }

    #[test]
    fn ssao_shader_is_valid() {
        validate(crate::SSAO_SHADER);
    }

    #[test]
    fn contact_shadows_shader_is_valid() {
        validate(include_str!("shaders/contact_shadows.wgsl"));
        validate(include_str!("shaders/contact_shadows_filter.wgsl"));
        // a photo's, up to the most samples
        validate(&crate::contact_shadows::shader_source(192, 13));
        let (count, hard) = crate::contact_shadows::samples(100.0);
        validate(&crate::contact_shadows::shader_source(count, hard));
        // the diagnostic variants (AURORA_CONTACT_VARIANT)
        use crate::contact_shadows::{Variant, photo_source, variant_source};
        for v in [Variant::NoEarlyOut, Variant::NoShared, Variant::Short] {
            validate(&variant_source(v));
        }
        // a photo's on the RX 9000 cards, up to the most samples
        validate(&photo_source(Variant::NoShared, 192, 13));
        validate(&photo_source(Variant::NoShared, count, hard));
    }

    #[test]
    fn gtao_shader_is_valid() {
        validate(include_str!("shaders/gtao.wgsl"));
    }

    #[test]
    fn ssr_shader_is_valid() {
        validate(&format!("{}\n{}", crate::common_shader(), include_str!("shaders/ssr.wgsl")));
    }

    /// The variants compiled without an optional path (shader_paths.rs:
    /// `SOFT_PATH`, `TRACE_PATH`, `SHADOW_PATH`… false in common.wgsl, the
    /// tests of those that are on taken out) are valid too: with every path,
    /// without each one alone, and without any, as a frame that uses none of
    /// them draws.
    #[test]
    fn scene_and_ssr_shaders_without_the_optional_paths_are_valid() {
        use crate::shader_paths::ShaderPaths;
        let sets = [ShaderPaths::ALL, ShaderPaths::NONE]
            .into_iter()
            .chain(ShaderPaths::each().map(|path| ShaderPaths::ALL.without(path)));
        for paths in sets {
            let common = crate::renderer::common_shader_for(paths);
            validate(&format!("{}\n{}\n{}", common, paths.apply(crate::object_wgsl()), crate::env_wgsl()));
            validate(&format!("{}\n{}", common, include_str!("shaders/ssr.wgsl")));
        }
    }

    #[test]
    fn post_shader_is_valid() {
        validate(include_str!("shaders/post.wgsl"));
    }

    #[test]
    fn cutout_shader_is_valid() {
        validate(include_str!("shaders/cutout.wgsl"));
        validate(include_str!("shaders/hud_layer.wgsl"));
    }

    #[test]
    fn exposure_shader_is_valid() {
        validate(include_str!("shaders/exposure.wgsl"));
    }

    #[test]
    fn local_exposure_shader_is_valid() {
        validate(include_str!("shaders/local_exposure.wgsl"));
    }

    #[test]
    fn fit_clip_shader_is_valid() {
        validate(include_str!("shaders/fit_clip.wgsl"));
    }

    #[test]
    fn selection_overlay_shader_is_valid() {
        validate(include_str!("shaders/selection.wgsl"));
    }

    #[test]
    fn probe_filter_shader_is_valid() {
        validate(include_str!("shaders/probe_filter.wgsl"));
    }

    #[test]
    fn smaa_shader_is_valid() {
        validate(include_str!("shaders/smaa.wgsl"));
    }

    #[test]
    fn occlusion_shader_is_valid() {
        validate(&format!(
            "{}
{}",
            include_str!("shaders/hiz_test.wgsl"),
            include_str!("shaders/occlusion.wgsl")
        ));
    }

    #[test]
    fn cull_shader_is_valid() {
        validate(&format!(
            "{}
{}",
            include_str!("shaders/hiz_test.wgsl"),
            include_str!("shaders/cull.wgsl")
        ));
    }

    #[test]
    fn glow_shader_is_valid() {
        validate(include_str!("shaders/glow.wgsl"));
    }

    #[test]
    fn bloom_shader_is_valid() {
        validate(include_str!("shaders/bloom.wgsl"));
    }

    #[test]
    fn ui_blur_shader_is_valid() {
        validate(include_str!("shaders/ui_blur.wgsl"));
    }

    #[test]
    fn taa_shader_is_valid() {
        validate(include_str!("shaders/taa.wgsl"));
    }
}
