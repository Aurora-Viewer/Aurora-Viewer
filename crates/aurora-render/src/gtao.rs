// Constants and settings of Intel's XeGTAO, ported here.
// Copyright (C) 2016-2021, Intel Corporation. MIT License: its text is at the
// top of shaders/gtao.wgsl.

//! Ground-truth ambient occlusion (GTAO), the option beside the Legacy
//! Viewer's screen-space occlusion (shaders/ssao.wgsl): Intel's XeGTAO
//! (MIT licence, see NOTICE.md) in compute steps from the depth prepass —
//! depth levels, the occlusion with the depth edges, its accumulation over
//! the frames, then XeGTAO's edge-aware blur (shaders/gtao.wgsl). Its result goes where the
//! Legacy occlusion goes (`screen_ao` in common.wgsl), so the method only
//! changes the occlusion term.
//!
//! `AURORA_AO=legacy|gtao|alt` overrides the method of the settings for a
//! comparison; `alt` switches every second, both methods kept ready;
//! `gtao:<0-3>` and `alt:<0-3>` also choose GTAO's quality.
//!
//! The result also carries XeGTAO's bent normal, from which the shading
//! takes a specular occlusion (`specular_occlusion` in common.wgsl): the
//! reflections fade in the creases and recesses GTAO finds. It comes with
//! GTAO; `AURORA_GTAO_SPECULAR=0|1|alt` turns it off, on (the default) or
//! on every other second, to compare.
//!
//! XeGTAO is meant to run under TAA, which spreads its noise over frames;
//! Aurora's default anti-aliasing is SMAA, so the occlusion gathers its own
//! frames (`temporal` in gtao.wgsl): the noise moves every frame and each
//! pixel blends with its reprojected history, which takes the fine grain
//! out of the penumbra that the 3 x 3 blur alone left. The history lives
//! with the targets, so new ones (a resize, a quality change, a photo
//! frame or tile) start again from the current frame, as does a frame
//! after one without GTAO or without the previous camera.
//! `AURORA_GTAO_TEMPORAL=0|1|alt` turns it off (the noise fixed again, as
//! before), on (the default) or on every other second.
//!
//! With the screen-space indirect light of Preferences on, `main_bitmask`
//! runs after the main pass: one bounce of the previous frame's lit colour
//! (`scene_copy`, reprojected) gathered on a visibility bitmask with a
//! thickness per sample (Therrien et al. 2023), blurred like the occlusion
//! into `Targets::indirect`, which the shading adds to the diffuse light
//! (`screen_indirect` in common.wgsl). A photo, drawn into targets of its
//! own, reads the view's last frame, kept for it (`Gtao::keep_screen`). The
//! occlusion stays the main pass's:
//! the same image with the light on or off. `AURORA_SSIL=0|1|alt`
//! overrides the setting (`alt`: on every other second).

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use crate::types::AoMethod;
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

/// XE_GTAO_DEPTH_MIP_LEVELS.
const MIP_LEVELS: u32 = 5;
/// XeGTAO's default constants (XeGTAO.h, GTAOSettings): effect radius 0.5
/// times the radius multiplier 1.457 (metres here), falloff range 0.615,
/// sample distribution power 2, thin occluder compensation 0, final value
/// power 2.2, depth MIP sampling offset 3.30, denoise blur beta 1.2.
const EFFECT_RADIUS: f32 = 0.5 * 1.457;
const FALLOFF_RANGE: f32 = 0.615;
const SAMPLE_DISTRIBUTION_POWER: f32 = 2.0;
const THIN_OCCLUDER_COMPENSATION: f32 = 0.0;
const FINAL_VALUE_POWER: f32 = 2.2;
const DEPTH_MIP_SAMPLING_OFFSET: f32 = 3.30;
const DENOISE_BLUR_BETA: f32 = 1.2;
/// The indirect light's samples: how thick a surface is taken to be behind
/// its front (metres) and how far the light comes from (metres). Its
/// strength is a setting.
const INDIRECT_THICKNESS: f32 = 0.35;
const INDIRECT_RADIUS: f32 = 1.5;
/// Blur passes of the bent normal alone, before the occlusion's last one.
const BENT_BLUR: u32 = 3;
/// Blur passes of the indirect light beyond the occlusion's.
const INDIRECT_EXTRA_BLUR: u32 = 4;
/// The accumulation: the current frame's least weight with the motion
/// vectors (the history then holds about thirty frames) and without them
/// (`AURORA_GTAO_NORMALS=depth`: about ten, as before them, since what
/// moved on its own would trail), the same where the point moves on screen by
/// a pixel a frame or more (about ten frames: the long history lagged
/// behind the camera, and the motion hides the grain it quiets), and the
/// half width of the neighbourhood the history is clipped to, in standard
/// deviations.
const TEMPORAL_MIN_WEIGHT: f32 = 0.03;
const TEMPORAL_DEPTH_MIN_WEIGHT: f32 = 0.1;
const TEMPORAL_MOVING_WEIGHT: f32 = 0.1;
const TEMPORAL_CLIP: f32 = 1.25;
/// Where the point moved on its own (its motion parts from the camera's): the
/// current frame's least weight (about five frames) and the clip's half width.
/// Its occlusion can change because it moved (a hem lifting off the ground
/// keeps the ground's), and GTAO's wide grain leaves the usual clip loose.
const TEMPORAL_OWN_WEIGHT: f32 = 0.2;
const TEMPORAL_OWN_CLIP: f32 = 0.6;
/// Times more slices on a frame that accumulates without a history.
const NO_HISTORY_SLICES: u32 = 4;
/// Frames the noise goes through before it repeats (XeGTAO's 64).
const NOISE_FRAMES: u64 = 64;

/// How much work one quality level does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Quality {
    /// Slices of the hemisphere per pixel.
    pub slices: u32,
    /// Horizon samples on each side of a slice.
    pub steps: u32,
    /// Computed at half the window's resolution.
    pub half_res: bool,
    /// Blur passes (at least one: the last one writes the result).
    pub denoise_passes: u32,
}

/// The four levels of Preferences (0 low … 3 ultra). XeGTAO's own presets
/// are slices 1 / 2 / 3 / 9 with 2 / 2 / 3 / 3 steps; low takes two slices
/// at half resolution and the levels blur more where they sample less, as
/// they did before the accumulation: a frame without history (a photo)
/// looks as it did.
pub(crate) fn quality(level: u8) -> Quality {
    match level {
        0 => Quality {
            slices: 2,
            steps: 2,
            half_res: true,
            denoise_passes: 2,
        },
        1 => Quality {
            slices: 2,
            steps: 2,
            half_res: false,
            denoise_passes: 2,
        },
        2 => Quality {
            slices: 3,
            steps: 3,
            half_res: false,
            denoise_passes: 2,
        },
        _ => Quality {
            slices: 9,
            steps: 3,
            half_res: false,
            denoise_passes: 1,
        },
    }
}

/// From this many pixels the occlusion is computed at half the scene's
/// resolution at every level: a 1080p screen, also maximised short of its
/// title and task bars (1920 x 1009, 1.9 MP; on macOS short of the menu
/// bar and the Dock, 1920 x 928, 1.78 MP), and anything larger. At
/// 1920 x 1080, High took 0.46 ms at full resolution and 0.17 ms at half,
/// the whole GPU frame 1.67 -> 1.38 ms, and Ultra 1.37 -> 0.44 ms, 2.73 ->
/// 1.88 ms (demo plaza, RTX 4090, 2026-11-14): a third of what High adds
/// to Medium on a mid-range card at 1080p, with the same final image (only
/// the occlusion view loses a little fine detail). A 1440p window
/// (2560 x 1369, 3.5 MP) went half first: High 0.84 -> 0.27 ms of a 4.4 ms
/// frame, 219 -> 250 fps (demo crowd of 40, RTX 4090). Smaller windows
/// (1600 x 900, 1.4 MP) stay at full resolution. At
/// 3840 x 2054 ultra took 8.9 ms of a 16.7 ms frame at full resolution and
/// 2.3 ms at half (RTX 5070, #1489): a half-resolution texel still covers less of the scene than a
/// 1080p pixel, the accumulation spreads the samples over frames, and the
/// depth-aware upsample (`upsample` in gtao.wgsl) keeps the occlusion from
/// crossing silhouettes; the frames showed no difference but along them,
/// where the bilinear stretch of low quality left a thin line. The
/// threshold was 1.8 MP, which the macOS window missed: on an M6 Mac at
/// 1920 x 928, High drew in 10.28 ms (97 fps) at full resolution and
/// 8.15 ms (123 fps) at half (demo, 2026-12-02). A 1680 x 1050 screen's
/// window (1680 x 1009, 1.695 MP) stays at full resolution.
const HALF_RES_PIXELS: u64 = 1_700_000;

/// The quality of `level` for a scene of `width` x `height`.
pub(crate) fn quality_for(level: u8, width: u32, height: u32) -> Quality {
    let mut q = quality(level);
    q.half_res |= u64::from(width) * u64::from(height) >= HALF_RES_PIXELS;
    q
}

/// `AURORA_AO`: the method forced for a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Override {
    None,
    Legacy,
    /// With its quality, else the settings' (high under the Legacy method).
    Gtao(Option<u8>),
    /// Legacy and GTAO by turns, one second each.
    Alternate(Option<u8>),
}

impl Override {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        let Some(v) = v.map(|v| v.trim().to_ascii_lowercase()) else {
            return Override::None;
        };
        let (mode, level) = match v.split_once(':') {
            Some((m, l)) => (m.to_owned(), l.trim().parse::<u8>().ok().map(|l| l.min(3))),
            None => (v, None),
        };
        match mode.as_str() {
            "legacy" => Override::Legacy,
            "gtao" => Override::Gtao(level),
            "alt" => Override::Alternate(level),
            _ => Override::None,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Override> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Override::parse(std::env::var("AURORA_AO").ok().as_deref()))
    }

    /// The methods to keep ready for `method` of the settings: (Legacy, GTAO).
    pub(crate) fn needed(self, method: AoMethod) -> (bool, bool) {
        match self {
            Override::Legacy => (true, false),
            Override::Gtao(_) => (false, true),
            Override::Alternate(_) => (true, true),
            Override::None => match method {
                AoMethod::Legacy => (true, false),
                AoMethod::Gtao { .. } => (false, true),
            },
        }
    }

    /// Whether GTAO draws the frame `secs` seconds into the session.
    pub(crate) fn gtao_now(self, method: AoMethod, secs: u64) -> bool {
        match self {
            Override::Alternate(_) => secs % 2 == 1,
            _ => self.needed(method).1,
        }
    }

    /// GTAO's quality for `method`: the one forced, the settings', or high
    /// when GTAO is forced over the Legacy method.
    pub(crate) fn level(self, method: AoMethod) -> u8 {
        match (self, method) {
            (Override::Gtao(Some(q)) | Override::Alternate(Some(q)), _) => q.min(3),
            (_, AoMethod::Gtao { quality }) => quality.min(3),
            (_, AoMethod::Legacy) => 2,
        }
    }
}

/// `AURORA_GTAO_SPECULAR`: the specular occlusion from GTAO's bent normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpecularOcclusion {
    On,
    Off,
    /// On one second, off the next.
    Alternate,
}

impl SpecularOcclusion {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        match v.map(str::trim) {
            Some("0") | Some("off") => SpecularOcclusion::Off,
            Some("alt") => SpecularOcclusion::Alternate,
            _ => SpecularOcclusion::On,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<SpecularOcclusion> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| SpecularOcclusion::parse(std::env::var("AURORA_GTAO_SPECULAR").ok().as_deref()))
    }

    /// Whether the frame drawn `secs` whole seconds into the session takes
    /// it (with GTAO shown).
    pub(crate) fn applied(self, secs: u64) -> bool {
        match self {
            SpecularOcclusion::On => true,
            SpecularOcclusion::Off => false,
            SpecularOcclusion::Alternate => secs.is_multiple_of(2),
        }
    }
}

/// `AURORA_GTAO_TEMPORAL`: the occlusion's accumulation over the frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Temporal {
    On,
    Off,
    /// On one second, off the next.
    Alternate,
}

impl Temporal {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        match v.map(str::trim) {
            Some("0") | Some("off") => Temporal::Off,
            Some("alt") => Temporal::Alternate,
            _ => Temporal::On,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Temporal> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Temporal::parse(std::env::var("AURORA_GTAO_TEMPORAL").ok().as_deref()))
    }

    /// Whether the frame drawn `secs` whole seconds into the session
    /// accumulates.
    pub(crate) fn applied(self, secs: u64) -> bool {
        match self {
            Temporal::On => true,
            Temporal::Off => false,
            Temporal::Alternate => secs.is_multiple_of(2),
        }
    }
}

/// `AURORA_GTAO_NORMALS`: the surface normal the occlusion starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Normals {
    /// The mesh's smooth normal, which the depth prepass draws beside the
    /// depth (the default).
    Mesh,
    /// XeGTAO's from the depth, as before: the flat triangle's, which shows
    /// the facets of low-poly meshes (#993).
    Depth,
    /// The mesh's one second, the depth's the next.
    Alternate,
}

impl Normals {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        match v.map(str::trim) {
            Some("depth") | Some("0") => Normals::Depth,
            Some("alt") => Normals::Alternate,
            _ => Normals::Mesh,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Normals> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Normals::parse(std::env::var("AURORA_GTAO_NORMALS").ok().as_deref()))
    }

    /// Whether the frame drawn `secs` whole seconds into the session reads
    /// the mesh normals.
    pub(crate) fn mesh(self, secs: u64) -> bool {
        match self {
            Normals::Mesh => true,
            Normals::Depth => false,
            Normals::Alternate => secs.is_multiple_of(2),
        }
    }
}

/// What a frame's occlusion knows of its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The renderer's frame counter.
    pub index: u64,
    /// It accumulates (`Temporal::applied`).
    pub temporal: bool,
    /// The previous frame's camera is known (else the reprojection is the
    /// current one's and the history is not read).
    pub previous_camera: bool,
}

/// The accumulation's state between frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct History {
    /// The frame that last wrote the history, and into which of the two.
    written: Option<(u64, usize)>,
}

impl History {
    /// This frame's history target and whether the other one holds the
    /// previous frame's (None: the frame does not accumulate).
    fn next(&mut self, f: Frame) -> Option<(usize, bool)> {
        if !f.temporal {
            // the blur uses the history targets: nothing is left to read
            self.written = None;
            return None;
        }
        let (target, valid) = match self.written {
            Some((frame, last)) if frame.wrapping_add(1) == f.index => (1 - last, f.previous_camera),
            _ => (0, false),
        };
        self.written = Some((f.index, target));
        Some((target, valid))
    }
}

/// `AURORA_SSIL`: the screen-space indirect light forced on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Indirect {
    /// As the settings say.
    Settings,
    On,
    Off,
    /// On one second, off the next (its targets kept ready).
    Alternate,
}

/// `AURORA_SSIL_INTENSITY`: the indirect light's strength in place of the
/// setting's (0 to 8).
pub(crate) fn intensity_override() -> Option<f32> {
    static VALUE: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| parse_intensity(std::env::var("AURORA_SSIL_INTENSITY").ok().as_deref()))
}

fn parse_intensity(v: Option<&str>) -> Option<f32> {
    v.and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 8.0))
}

impl Indirect {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        match v.map(str::trim) {
            Some("1") | Some("on") => Indirect::On,
            Some("0") | Some("off") => Indirect::Off,
            Some("alt") => Indirect::Alternate,
            _ => Indirect::Settings,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Indirect> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Indirect::parse(std::env::var("AURORA_SSIL").ok().as_deref()))
    }

    /// Whether its targets are needed with the setting `on`.
    pub(crate) fn needed(self, on: bool) -> bool {
        match self {
            Indirect::Settings => on,
            Indirect::On | Indirect::Alternate => true,
            Indirect::Off => false,
        }
    }

    /// Whether the frame drawn `secs` whole seconds into the session has it.
    pub(crate) fn applied(self, on: bool, secs: u64) -> bool {
        match self {
            Indirect::Alternate => secs.is_multiple_of(2),
            _ => self.needed(on),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GtaoU {
    proj: [f32; 4],
    depth: [f32; 4],
    radius: [f32; 4],
    quality: [f32; 4],
    misc: [f32; 4],
    reproj: [[f32; 4]; 4],
    il: [f32; 4],
    temporal: [f32; 4],
    /// A mat3x3 (columns padded to four).
    normal_view: [[f32; 4]; 3],
    /// Least weight and clip where the point moved on its own, then
    /// [`surface_gate`] and [`passers_gate`].
    own: [f32; 4],
    /// A tile of a photo: its part of the photo (left, top, width, height,
    /// in fractions of it), and 1 in `context.x` when the samples past it
    /// read the whole photo's depth (`PhotoContext`).
    photo: [f32; 4],
    context: [f32; 4],
}

/// The constants of a frame drawn with `proj` into targets of `size`;
/// `reproj` takes its view space (z in front) to the clip space of the
/// previous frame; `intensity` scales the indirect light; `temporal` is the
/// accumulation's frame, if it accumulates, and whether a history is there;
/// `normals` the frame's view when it reads the mesh normals.
fn uniforms(
    proj: Mat4,
    reproj: Mat4,
    intensity: f32,
    size: (u32, u32),
    q: Quality,
    temporal: Option<(u64, bool)>,
    normals: Option<Mat4>,
) -> GtaoU {
    let (noise, history) = match temporal {
        Some((index, history)) => ((index % NOISE_FRAMES) as f32, history),
        None => (0.0, false),
    };
    // a frame that accumulates without a history (a photo, its tiles, new
    // targets) would show the grain the history takes out: it samples more
    let slices = if temporal.is_some() && !history { NO_HISTORY_SLICES } else { 1 };
    GtaoU {
        // scales and off-centre terms (a photo tile's projection has them)
        proj: [proj.x_axis.x, proj.y_axis.y, proj.z_axis.x, proj.z_axis.y],
        // reversed infinite depth: the buffer holds P32 / (view z) - P22
        depth: [proj.w_axis.z, proj.z_axis.z, size.0 as f32, size.1 as f32],
        radius: [EFFECT_RADIUS, FALLOFF_RANGE, SAMPLE_DISTRIBUTION_POWER, THIN_OCCLUDER_COMPENSATION],
        quality: [FINAL_VALUE_POWER, DEPTH_MIP_SAMPLING_OFFSET, q.slices as f32, q.steps as f32],
        misc: [
            DENOISE_BLUR_BETA,
            if q.half_res { 2.0 } else { 1.0 },
            (q.slices * slices) as f32,
            if normals.is_some() { 1.0 } else { 0.0 },
        ],
        reproj: reproj.to_cols_array_2d(),
        il: [INDIRECT_THICKNESS, INDIRECT_RADIUS, intensity, TEMPORAL_MOVING_WEIGHT],
        temporal: [noise, if history { 0.0 } else { 1.0 }, min_weight(normals.is_some()), TEMPORAL_CLIP],
        normal_view: normals.map_or([[0.0; 4]; 3], |view| {
            let m = normal_view(view);
            [m.x_axis.extend(0.0), m.y_axis.extend(0.0), m.z_axis.extend(0.0)].map(|c| c.to_array())
        }),
        own: [TEMPORAL_OWN_WEIGHT, TEMPORAL_OWN_CLIP, 0.0, 0.0],
        photo: [0.0, 0.0, 1.0, 1.0],
        context: [0.0; 4],
    }
}

/// 1 where a pixel whose history is shorter than the still's takes its
/// frame's occlusion with its surface around (gtao.wgsl `history_lack`): on
/// a frame that reads a history. One without keeps its own look (a photo;
/// it takes [`NO_HISTORY_SLICES`] times the slices), as does `AURORA_RT_AB`'s
/// `around` taken out.
fn surface_gate(history: bool, off: bool) -> f32 {
    if history && !off { 1.0 } else { 0.0 }
}

/// 1 where a still pixel's history gives way to what passes by it (gtao.wgsl
/// `passes_by`): with the prepass's motion, which tells it, and not with
/// `AURORA_RT_AB`'s `wake` taken out.
fn passers_gate(motion: bool, off: bool) -> f32 {
    if motion && !off { 1.0 } else { 0.0 }
}

/// The current frame's least weight in the accumulation: the long history
/// only where the prepass writes the motion (with the mesh normals).
fn min_weight(motion: bool) -> f32 {
    if motion { TEMPORAL_MIN_WEIGHT } else { TEMPORAL_DEPTH_MIN_WEIGHT }
}

/// The rotation from world directions to the view space of the GTAO pass
/// for a frame seen through `view` (its z flipped, as in [`reprojection`]).
pub(crate) fn normal_view(view: Mat4) -> glam::Mat3 {
    glam::Mat3::from_diagonal(glam::Vec3::new(1.0, 1.0, -1.0)) * glam::Mat3::from_mat4(view)
}

/// The matrix from the view space of the GTAO pass (x right, y up, z the
/// distance in front: glam's view space with z flipped) of a frame seen
/// through `view` to the clip space of the previous frame (`prev_view_proj`).
pub(crate) fn reprojection(view: Mat4, prev_view_proj: Mat4) -> Mat4 {
    prev_view_proj * view.inverse() * Mat4::from_scale(glam::Vec3::new(1.0, 1.0, -1.0))
}

/// The same for the frame before, from the two cameras as the motion is told
/// from them (renderer.rs `MotionCamera`): neither view's rounded translation
/// is in it, which high above the ground put the history a pixel from its
/// place at each frame of a camera that moves.
pub(crate) fn reprojection_from(now: &crate::renderer::MotionCamera, before: &crate::renderer::MotionCamera) -> Mat4 {
    (before.clip_from(now.eye) * now.view_from(now.eye).inverse() * glam::DMat4::from_scale(glam::DVec3::new(1.0, 1.0, -1.0))).as_mat4()
}

/// Size of the targets for a window of `w` x `h`.
pub(crate) fn target_size(w: u32, h: u32, q: Quality) -> (u32, u32) {
    if q.half_res {
        (w.div_ceil(2).max(1), h.div_ceil(2).max(1))
    } else {
        (w.max(1), h.max(1))
    }
}

/// Depth levels a target of `w` x `h` can hold, up to XeGTAO's five.
pub(crate) fn mip_count(w: u32, h: u32) -> u32 {
    (32 - w.max(h).max(1).leading_zeros()).min(MIP_LEVELS)
}

/// The view's last lit frame, kept through a photo (`Gtao::keep_screen`).
struct KeptScreen {
    view: wgpu::TextureView,
    clip_from_world: Mat4,
}

/// Where a frame's indirect light reads the lit colour it bounces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Lit {
    /// The frame before, in the targets' own scene copy.
    Previous,
    /// The view's last frame, drawn with this camera, kept for new targets.
    Kept(Mat4),
    /// Nowhere: no bounce light.
    None,
}

impl Lit {
    /// `drawn`: the targets have had a frame, so that their scene copy holds
    /// it; `cube_face`: a face of a 360° capture, where that frame is the
    /// face before and the kept one shows a part of the round view only.
    fn choose(drawn: bool, cube_face: bool, kept: Option<Mat4>) -> Self {
        match kept {
            _ if cube_face => Lit::None,
            _ if drawn => Lit::Previous,
            Some(clip_from_world) => Lit::Kept(clip_from_world),
            None => Lit::None,
        }
    }

    /// The matrix that takes the pass's view space, seen through `view`, to
    /// the frame read; `previous` is that matrix for the frame before
    /// ([`reprojection_from`]).
    pub(crate) fn reprojection(self, view: Mat4, previous: Mat4) -> Mat4 {
        match self {
            Lit::Previous => previous,
            Lit::Kept(clip_from_world) => reprojection(view, clip_from_world),
            // (no point lands in it: gtao.wgsl `previous_radiance`)
            Lit::None => Mat4::ZERO,
        }
    }
}

/// Pipelines and the constants buffer, made once.
pub(crate) struct Gtao {
    prefilter0: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    prefilter: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    main: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    temporal: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    denoise: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    denoise_final: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    denoise_bent: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    main_bitmask: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    denoise_il: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    denoise_il_final: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    upsample: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    upsample_il: (wgpu::ComputePipeline, wgpu::BindGroupLayout),
    buffer: wgpu::Buffer,
    /// The depth levels of a tiled photo's whole frame (`PhotoContext`),
    /// bound by the targets made while it is kept; one texel otherwise.
    context: Option<wgpu::TextureView>,
    no_context: wgpu::TextureView,
    /// During a photo frame, the whole photo's size: the targets' half
    /// resolution follows it, the same in every tile.
    pub(crate) photo: Option<(u32, u32)>,
    /// What the indirect light of a photo, and of the view's first frame
    /// after one, bounces.
    kept: Option<KeptScreen>,
}

/// One turn of the occlusion's blur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blur {
    /// The visibility and the bent normal.
    Both,
    /// The bent normal alone (`denoise_bent`).
    Bent,
    /// Both, into the result (`denoise_final`).
    Final,
}

/// Whether a frame makes the screen-space indirect light: it has the
/// `targets`, it is `on`, and the `traced` indirect light, which the shading
/// reads in its place (renderer.rs, the frame's group), is not.
pub(crate) fn makes_indirect(targets: bool, on: bool, traced: bool) -> bool {
    targets && on && !traced
}

/// The screen-space indirect light's targets and bind groups.
pub(crate) struct IndirectTargets {
    main: wgpu::BindGroup,
    /// `main` reading the kept screen, for the targets' first frame.
    main_kept: Option<wgpu::BindGroup>,
    /// In order; the last one writes `result` (at half resolution the
    /// half-resolution light, which `upsample` takes to `result`).
    denoise: Vec<(wgpu::BindGroup, bool)>,
    upsample: Option<wgpu::BindGroup>,
    /// The light (linear rgb, the units of the lit colour), sampled by the
    /// shading.
    pub result: wgpu::TextureView,
}

/// The targets of one window size and quality, with their bind groups.
pub(crate) struct Targets {
    quality: Quality,
    size: (u32, u32),
    mips: Vec<(u32, u32)>,
    /// The view depth and its levels (a photo context is copied from them).
    depth_mips: wgpu::Texture,
    /// Made while a photo context was kept: they bind it.
    context: bool,
    prefilter0: wgpu::BindGroup,
    prefilter: Vec<wgpu::BindGroup>,
    main: wgpu::BindGroup,
    /// The accumulation writing history target `i` (reading the other).
    temporal: [wgpu::BindGroup; 2],
    /// The blur, in order (the last one writes `result`): from `main`'s
    /// result, or after the accumulation into history target `i`.
    denoise: Vec<(wgpu::BindGroup, Blur)>,
    denoise_temporal: [Vec<(wgpu::BindGroup, Blur)>; 2],
    /// At half resolution: the blur's last turn writes a half-resolution
    /// result, which this takes to `result` at the scene's size.
    upsample: Option<wgpu::BindGroup>,
    /// The scene's size (`result`'s).
    full: (u32, u32),
    history: History,
    /// This frame's history target, when it accumulates (set by `write`).
    accumulate: Option<usize>,
    /// A frame has been drawn with them (set by `lit`).
    drawn: bool,
    /// The visibility in `.r` and the view-space bent normal in `.gba`
    /// (0..1), sampled by the shading.
    pub result: wgpu::TextureView,
    /// The mesh normals (`NORMAL_FORMAT`, the window's size), the depth
    /// prepass's colour target when the frame reads them.
    pub normals: wgpu::TextureView,
    /// With the screen-space indirect light.
    pub indirect: Option<IndirectTargets>,
}

fn uniform_entry() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn storage_entry(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

const UNFILTERED: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// The visibility and the bent normal while they are blurred.
const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const EDGES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const RESULT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The history's view depth and frame count, two halves (pack2x16float).
const META_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
/// The indirect light while it is blurred, and its result.
const LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The mesh normals of the depth prepass (xy, octahedral, halves: eight
/// bits per channel would show steps in a smooth occlusion), and the motion
/// of each pixel (zw, `screen_motion` in common.wgsl).
pub(crate) const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

impl Gtao {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("gtao"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/gtao.wgsl").into()),
        });
        let make = |entry: &'static str, entries: &[wgpu::BindGroupLayoutEntry]| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(entry),
                entries,
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            (pipeline, layout)
        };
        Gtao {
            prefilter0: make(
                "prefilter_depth0",
                &[
                    uniform_entry(),
                    texture_entry(1, wgpu::TextureSampleType::Depth),
                    storage_entry(3, DEPTH_FORMAT),
                ],
            ),
            prefilter: make(
                "prefilter_depth",
                &[uniform_entry(), texture_entry(2, UNFILTERED), storage_entry(3, DEPTH_FORMAT)],
            ),
            main: make(
                "main",
                &[
                    uniform_entry(),
                    texture_entry(4, UNFILTERED),
                    storage_entry(5, AO_FORMAT),
                    storage_entry(6, EDGES_FORMAT),
                    texture_entry(11, UNFILTERED),
                    texture_entry(21, UNFILTERED),
                ],
            ),
            temporal: make(
                "temporal",
                &[
                    uniform_entry(),
                    texture_entry(4, UNFILTERED),
                    texture_entry(7, UNFILTERED),
                    texture_entry(11, UNFILTERED),
                    texture_entry(15, UNFILTERED),
                    texture_entry(16, wgpu::TextureSampleType::Uint),
                    storage_entry(17, AO_FORMAT),
                    storage_entry(18, META_FORMAT),
                ],
            ),
            denoise: make(
                "denoise",
                &[
                    uniform_entry(),
                    storage_entry(5, AO_FORMAT),
                    texture_entry(7, UNFILTERED),
                    texture_entry(8, UNFILTERED),
                ],
            ),
            denoise_final: make(
                "denoise_final",
                &[
                    uniform_entry(),
                    texture_entry(7, UNFILTERED),
                    texture_entry(8, UNFILTERED),
                    storage_entry(9, RESULT_FORMAT),
                ],
            ),
            denoise_bent: make(
                "denoise_bent",
                &[
                    uniform_entry(),
                    storage_entry(5, AO_FORMAT),
                    texture_entry(7, UNFILTERED),
                    texture_entry(8, UNFILTERED),
                ],
            ),
            main_bitmask: make(
                "main_bitmask",
                &[
                    uniform_entry(),
                    texture_entry(4, UNFILTERED),
                    texture_entry(11, UNFILTERED),
                    texture_entry(13, UNFILTERED),
                    storage_entry(14, LIGHT_FORMAT),
                    texture_entry(21, UNFILTERED),
                ],
            ),
            denoise_il: make(
                "denoise_il",
                &[
                    uniform_entry(),
                    texture_entry(8, UNFILTERED),
                    texture_entry(10, UNFILTERED),
                    storage_entry(14, LIGHT_FORMAT),
                ],
            ),
            denoise_il_final: make(
                "denoise_il_final",
                &[
                    uniform_entry(),
                    texture_entry(8, UNFILTERED),
                    texture_entry(10, UNFILTERED),
                    storage_entry(12, LIGHT_FORMAT),
                ],
            ),
            upsample: make(
                "upsample",
                &[
                    uniform_entry(),
                    texture_entry(1, wgpu::TextureSampleType::Depth),
                    texture_entry(4, UNFILTERED),
                    texture_entry(7, UNFILTERED),
                    storage_entry(19, RESULT_FORMAT),
                ],
            ),
            upsample_il: make(
                "upsample_il",
                &[
                    uniform_entry(),
                    texture_entry(1, wgpu::TextureSampleType::Depth),
                    texture_entry(4, UNFILTERED),
                    texture_entry(10, UNFILTERED),
                    storage_entry(20, LIGHT_FORMAT),
                ],
            ),
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gtao params"),
                size: std::mem::size_of::<GtaoU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            context: None,
            photo: None,
            kept: None,
            no_context: device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("gtao no photo context"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: DEPTH_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default()),
        }
    }

    /// Keeps the depth levels `t` just computed, the whole photo's drawn
    /// small before its tiles (`PhotoContext::Record`): the targets made
    /// from now on bind them. Encoded after `encode`.
    pub(crate) fn record_context(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, t: &Targets) {
        let levels = t.mips.len() as u32;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gtao photo context"),
            size: wgpu::Extent3d {
                width: t.size.0,
                height: t.size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, &(w, h)) in t.mips.iter().enumerate() {
            let at = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(
                at(&t.depth_mips),
                at(&texture),
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.context = Some(texture.create_view(&wgpu::TextureViewDescriptor::default()));
    }

    /// Frees a kept photo context; true when there was one (the targets
    /// that bind it must be made again to let it go).
    pub(crate) fn drop_context(&mut self) -> bool {
        self.context.take().is_some()
    }

    /// Targets for a window of `width` x `height` reading `depth` (the
    /// single-sample depth prepass), and with `scene` (the previous frame's
    /// lit colour) those of the indirect light.
    pub(crate) fn targets(
        &self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        scene: Option<&wgpu::TextureView>,
        width: u32,
        height: u32,
        level: u8,
    ) -> Targets {
        let (qw, qh) = self.photo.unwrap_or((width, height));
        let q = quality_for(level, qw, qh);
        let (w, h) = target_size(width, height, q);
        let full = (width.max(1), height.max(1));
        let storage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture_with = |label: &str, format, mips, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let texture = |label: &str, format, mips| texture_with(label, format, mips, storage);
        let mip_count = mip_count(w, h);
        // (copied to the photo context by `record_context`)
        let depth_mips = texture_with("gtao depth", DEPTH_FORMAT, mip_count, storage | wgpu::TextureUsages::COPY_SRC);
        let context = self.context.as_ref().unwrap_or(&self.no_context);
        let mip_view = |level: u32| {
            depth_mips.create_view(&wgpu::TextureViewDescriptor {
                label: Some("gtao depth level"),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let all_mips = depth_mips.create_view(&wgpu::TextureViewDescriptor::default());
        let view = |t: wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        // `main` writes `ao`; the two history targets are the accumulation's
        // (this frame's and the previous one's), and the blur's second
        // working target: the other history once the accumulation has read
        // it, the first one without the accumulation
        let ao = view(texture("gtao a", AO_FORMAT, 1));
        let hist = [
            view(texture("gtao history a", AO_FORMAT, 1)),
            view(texture("gtao history b", AO_FORMAT, 1)),
        ];
        let meta = [
            view(texture("gtao history depth a", META_FORMAT, 1)),
            view(texture("gtao history depth b", META_FORMAT, 1)),
        ];
        let edges = view(texture("gtao edges", EDGES_FORMAT, 1));
        // the shading samples the result at the scene's size: at half
        // resolution the blur ends in `low`, taken up by `upsample`
        let full_texture = |label: &str, format| {
            view(device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: full.0,
                    height: full.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: storage,
                view_formats: &[],
            }))
        };
        let result = full_texture("gtao", RESULT_FORMAT);
        let low = q.half_res.then(|| view(texture("gtao half", RESULT_FORMAT, 1)));
        let blurred = low.as_ref().unwrap_or(&result);
        // drawn by the depth prepass, at the window's size
        let normals = view(device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gtao normals"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: NORMAL_FORMAT,
            // (copied for DLSS Ray Reconstruction before the blended faces
            // are drawn in, renderer.rs `RrInputs`)
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        }));
        let group = |layout: &wgpu::BindGroupLayout, entries: &[(u32, &wgpu::TextureView)]| {
            let mut all = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: self.buffer.as_entire_binding(),
            }];
            all.extend(entries.iter().map(|&(binding, v)| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(v),
            }));
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gtao"),
                layout,
                entries: &all,
            })
        };
        let prefilter0 = group(&self.prefilter0.1, &[(1, depth), (3, &mip_view(0))]);
        let prefilter = (1..mip_count)
            .map(|l| group(&self.prefilter.1, &[(2, &mip_view(l - 1)), (3, &mip_view(l))]))
            .collect();
        let main = group(
            &self.main.1,
            &[(4, &all_mips), (5, &ao), (6, &edges), (11, &normals), (21, context)],
        );
        let temporal = [0, 1].map(|i| {
            group(
                &self.temporal.1,
                &[
                    (4, &all_mips),
                    (7, &ao),
                    (11, &normals),
                    (15, &hist[1 - i]),
                    (16, &meta[1 - i]),
                    (17, &hist[i]),
                    (18, &meta[i]),
                ],
            )
        });
        // the passes read `first` then the two working targets by turns; the
        // bent normal's own turns come before the last, which writes the
        // result
        let passes = q.denoise_passes.max(1);
        let kinds: Vec<Blur> = std::iter::repeat_n(Blur::Both, passes as usize - 1)
            .chain(std::iter::repeat_n(Blur::Bent, BENT_BLUR as usize))
            .chain(std::iter::once(Blur::Final))
            .collect();
        let chain = |first: &wgpu::TextureView, work: [&wgpu::TextureView; 2]| -> Vec<(wgpu::BindGroup, Blur)> {
            kinds
                .iter()
                .enumerate()
                .map(|(i, &kind)| {
                    let src = if i == 0 { first } else { work[(i + 1) % 2] };
                    let dst = work[i % 2];
                    let bg = match kind {
                        Blur::Final => group(&self.denoise_final.1, &[(7, src), (8, &edges), (9, blurred)]),
                        Blur::Both => group(&self.denoise.1, &[(5, dst), (7, src), (8, &edges)]),
                        Blur::Bent => group(&self.denoise_bent.1, &[(5, dst), (7, src), (8, &edges)]),
                    };
                    (bg, kind)
                })
                .collect()
        };
        let denoise = chain(&ao, [&hist[0], &ao]);
        let denoise_temporal = [0, 1].map(|i| chain(&hist[i], [&ao, &hist[1 - i]]));
        let indirect = scene.map(|scene| {
            let light = [
                view(texture("gtao light a", LIGHT_FORMAT, 1)),
                view(texture("gtao light b", LIGHT_FORMAT, 1)),
            ];
            let result = full_texture("gtao light", LIGHT_FORMAT);
            let low = q.half_res.then(|| view(texture("gtao light half", LIGHT_FORMAT, 1)));
            let blurred = low.as_ref().unwrap_or(&result);
            let main_reading = |scene| {
                group(
                    &self.main_bitmask.1,
                    &[(4, &all_mips), (11, &normals), (13, scene), (14, &light[0]), (21, context)],
                )
            };
            let main = main_reading(scene);
            let main_kept = self.kept.as_ref().map(|k| main_reading(&k.view));
            // four turns more than the occlusion's blur: one bounce from a few
            // samples is grainy, and the light has no sharp detail to keep
            let il_passes = passes + INDIRECT_EXTRA_BLUR;
            let denoise = (0..il_passes)
                .map(|i| {
                    let (src, dst) = (&light[i as usize % 2], &light[(i as usize + 1) % 2]);
                    if i + 1 == il_passes {
                        (group(&self.denoise_il_final.1, &[(8, &edges), (10, src), (12, blurred)]), true)
                    } else {
                        (group(&self.denoise_il.1, &[(8, &edges), (10, src), (14, dst)]), false)
                    }
                })
                .collect();
            let upsample = low
                .as_ref()
                .map(|low| group(&self.upsample_il.1, &[(1, depth), (4, &all_mips), (10, low), (20, &result)]));
            IndirectTargets {
                main,
                main_kept,
                denoise,
                upsample,
                result,
            }
        });
        let upsample = low
            .as_ref()
            .map(|low| group(&self.upsample.1, &[(1, depth), (4, &all_mips), (7, low), (19, &result)]));
        let mips = (0..mip_count).map(|l| ((w >> l).max(1), (h >> l).max(1))).collect();
        Targets {
            quality: q,
            size: (w, h),
            mips,
            depth_mips,
            context: self.context.is_some(),
            prefilter0,
            prefilter,
            main,
            temporal,
            denoise,
            denoise_temporal,
            upsample,
            full,
            history: History::default(),
            accumulate: None,
            drawn: false,
            result,
            normals,
            indirect,
        }
    }

    /// Before a photo's targets are made: keeps `scene_copy`, the view's last
    /// lit frame, and the camera it was drawn with, for the photo's indirect
    /// light (its own scene copy holds nothing yet). The first call of a
    /// photo counts (its tiles follow one another with no frame of the view
    /// between them); nothing is kept unless the view's frame, drawn with
    /// `t`, had the indirect light's targets.
    pub(crate) fn keep_screen(&mut self, t: &Targets, scene_copy: &wgpu::TextureView, clip_from_world: Mat4) {
        if self.kept.is_none() && t.drawn && t.indirect.is_some() {
            self.kept = Some(KeptScreen {
                view: scene_copy.clone(),
                clip_from_world,
            });
        }
    }

    /// After a frame of the view: the screen kept for a photo is let go.
    pub(crate) fn release_screen(&mut self) {
        self.kept = None;
    }

    /// Where this frame's indirect light reads the lit colour, once a frame
    /// before [`Gtao::write`].
    pub(crate) fn lit(&self, t: &mut Targets, cube_face: bool) -> Lit {
        let drawn = std::mem::replace(&mut t.drawn, true);
        let kept = t.indirect.as_mut().and_then(|il| {
            if drawn {
                il.main_kept = None;
            }
            il.main_kept.as_ref().and(self.kept.as_ref())
        });
        Lit::choose(drawn, cube_face, kept.map(|k| k.clip_from_world))
    }

    /// The constants of this frame (before the encoder runs): `proj` its
    /// projection, `reproj` from [`Lit::reprojection`], `intensity` the indirect
    /// light's strength, `frame` what it knows of the frames before,
    /// `normals` the view when the depth prepass draws the mesh normals,
    /// `photo` a photo tile's part of the photo (`photo_part`), `context`
    /// when its samples past it read the kept photo context.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn write(
        &self,
        queue: &wgpu::Queue,
        t: &mut Targets,
        proj: Mat4,
        reproj: Mat4,
        intensity: f32,
        frame: Frame,
        normals: Option<Mat4>,
        photo: Option<[f32; 4]>,
        context: bool,
    ) {
        let next = t.history.next(frame);
        t.accumulate = next.map(|(target, _)| target);
        let temporal = next.map(|(_, history)| (frame.index, history));
        let mut u = uniforms(proj, reproj, intensity, t.size, t.quality, temporal, normals);
        u.own[2] = surface_gate(matches!(temporal, Some((_, true))), crate::rt_shadows::ab_around_off());
        u.own[3] = passers_gate(normals.is_some(), crate::rt_shadows::ab_wake_off());
        if let Some(part) = photo {
            u.photo = part;
        }
        // (only with targets that bind a context)
        if context && t.context {
            u.context[0] = 1.0;
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
    }

    /// The passes, after the depth prepass; `indirect` with the indirect
    /// light (when its targets exist).
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, t: &Targets, indirect: bool) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gtao"),
            timestamp_writes: None,
        });
        let groups = |(w, h): (u32, u32)| (w.div_ceil(8), h.div_ceil(8), 1);
        let dispatch = |pass: &mut wgpu::ComputePass, (x, y, z): (u32, u32, u32)| pass.dispatch_workgroups(x, y, z);
        pass.set_pipeline(&self.prefilter0.0);
        pass.set_bind_group(0, &t.prefilter0, &[]);
        dispatch(&mut pass, groups(t.mips[0]));
        pass.set_pipeline(&self.prefilter.0);
        for (bg, size) in t.prefilter.iter().zip(&t.mips[1..]) {
            pass.set_bind_group(0, bg, &[]);
            dispatch(&mut pass, groups(*size));
        }
        // the occlusion (and the edges the blurs follow), with or without the
        // light, then the light alone
        pass.set_pipeline(&self.main.0);
        pass.set_bind_group(0, &t.main, &[]);
        dispatch(&mut pass, groups(t.size));
        let il = t.indirect.as_ref().filter(|_| indirect);
        if let Some(il) = il {
            pass.set_pipeline(&self.main_bitmask.0);
            pass.set_bind_group(0, il.main_kept.as_ref().unwrap_or(&il.main), &[]);
            dispatch(&mut pass, groups(t.size));
        }
        let denoise = match t.accumulate {
            Some(i) => {
                pass.set_pipeline(&self.temporal.0);
                pass.set_bind_group(0, &t.temporal[i], &[]);
                dispatch(&mut pass, groups(t.size));
                &t.denoise_temporal[i]
            }
            None => &t.denoise,
        };
        for (bg, kind) in denoise {
            pass.set_pipeline(match kind {
                Blur::Both => &self.denoise.0,
                Blur::Bent => &self.denoise_bent.0,
                Blur::Final => &self.denoise_final.0,
            });
            pass.set_bind_group(0, bg, &[]);
            dispatch(&mut pass, groups(t.size));
        }
        for (bg, last) in il.iter().flat_map(|il| &il.denoise) {
            pass.set_pipeline(if *last { &self.denoise_il_final.0 } else { &self.denoise_il.0 });
            pass.set_bind_group(0, bg, &[]);
            dispatch(&mut pass, groups(t.size));
        }
        // half resolution: back to the scene's size, along the depth
        if let Some(bg) = &t.upsample {
            pass.set_pipeline(&self.upsample.0);
            pass.set_bind_group(0, bg, &[]);
            dispatch(&mut pass, groups(t.full));
        }
        if let Some(bg) = il.and_then(|il| il.upsample.as_ref()) {
            pass.set_pipeline(&self.upsample_il.0);
            pass.set_bind_group(0, bg, &[]);
            dispatch(&mut pass, groups(t.full));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_sample_more_as_they_go_up_and_low_is_half_resolution() {
        let q: Vec<Quality> = (0..4).map(quality).collect();
        assert!(q[0].half_res && q[1..].iter().all(|q| !q.half_res));
        let samples: Vec<u32> = q.iter().map(|q| q.slices * q.steps).collect();
        assert!(samples.windows(2).all(|w| w[0] <= w[1]), "{samples:?}");
        assert!(q.iter().all(|q| q.denoise_passes >= 1));
        // XeGTAO's high and ultra presets
        assert_eq!((q[2].slices, q[2].steps), (3, 3));
        assert_eq!((q[3].slices, q[3].steps), (9, 3));
        // anything above ultra is ultra
        assert_eq!(quality(7), q[3]);
    }

    #[test]
    fn large_scenes_compute_every_level_at_half_resolution() {
        for level in 0..4 {
            // windows smaller than a maximised 1080p: as the level says
            for (w, h) in [(1600, 900), (1680, 1009), (1280, 1024)] {
                assert_eq!(quality_for(level, w, h), quality(level), "{w} x {h}");
            }
            // 1080p and its window short of its bars, 2560 x 1080, 1440p
            // and its window, 4K and a 150 % 4K window: half, the rest
            // unchanged
            for (w, h) in [
                (1920, 1080),
                (1920, 1009),
                // maximised on a 1080p Mac, short of its menu bar and Dock
                (1920, 928),
                (2560, 1080),
                (2560, 1369),
                (2560, 1440),
                (3840, 2054),
                (5760, 3081),
            ] {
                let q = quality_for(level, w, h);
                assert!(q.half_res, "level {level} at {w} x {h}");
                assert_eq!((q.slices, q.steps, q.denoise_passes), {
                    let l = quality(level);
                    (l.slices, l.steps, l.denoise_passes)
                });
            }
        }
        assert_eq!(target_size(3840, 2054, quality_for(3, 3840, 2054)), (1920, 1027));
    }

    #[test]
    fn target_size_and_levels_follow_the_window() {
        assert_eq!(target_size(2560, 1369, quality(0)), (1280, 685));
        assert_eq!(target_size(2560, 1369, quality(2)), (2560, 1369));
        assert_eq!(mip_count(2560, 1369), 5);
        assert_eq!(mip_count(8, 3), 4);
        assert_eq!(mip_count(1, 1), 1);
    }

    #[test]
    fn override_picks_the_methods_kept_ready_and_alternates_every_second() {
        let gtao = AoMethod::Gtao { quality: 1 };
        assert_eq!(Override::parse(None), Override::None);
        assert_eq!(Override::parse(Some(" GTAO ")), Override::Gtao(None));
        assert_eq!(Override::parse(Some("gtao:1")), Override::Gtao(Some(1)));
        assert_eq!(Override::parse(Some("alt:9")), Override::Alternate(Some(3)));
        assert_eq!(Override::parse(Some("legacy")), Override::Legacy);
        assert_eq!(Override::parse(Some("alt")), Override::Alternate(None));
        assert_eq!(Override::parse(Some("other")), Override::None);
        assert_eq!(Override::None.needed(AoMethod::Legacy), (true, false));
        assert_eq!(Override::None.needed(gtao), (false, true));
        assert_eq!(Override::Legacy.needed(gtao), (true, false));
        assert_eq!(Override::Alternate(None).needed(AoMethod::Legacy), (true, true));
        let alt: Vec<bool> = (0..4).map(|s| Override::Alternate(None).gtao_now(AoMethod::Legacy, s)).collect();
        assert_eq!(alt, [false, true, false, true]);
        assert!((0..4).all(|s| Override::None.gtao_now(gtao, s)));
        assert!((0..4).all(|s| !Override::None.gtao_now(AoMethod::Legacy, s)));
        assert_eq!(Override::None.level(gtao), 1);
        assert_eq!(Override::Gtao(None).level(AoMethod::Legacy), 2);
        assert_eq!(Override::Gtao(Some(0)).level(gtao), 0);
    }

    #[test]
    fn specular_switch_is_on_by_default_and_alternates_every_second() {
        assert_eq!(SpecularOcclusion::parse(None), SpecularOcclusion::On);
        assert_eq!(SpecularOcclusion::parse(Some("1")), SpecularOcclusion::On);
        assert_eq!(SpecularOcclusion::parse(Some(" 0 ")), SpecularOcclusion::Off);
        assert_eq!(SpecularOcclusion::parse(Some("alt")), SpecularOcclusion::Alternate);
        let alt: Vec<bool> = (0..4).map(|s| SpecularOcclusion::Alternate.applied(s)).collect();
        assert_eq!(alt, [true, false, true, false]);
        assert!((0..4).all(|s| SpecularOcclusion::On.applied(s) && !SpecularOcclusion::Off.applied(s)));
    }

    #[test]
    fn temporal_switch_is_on_by_default_and_alternates_every_second() {
        assert_eq!(Temporal::parse(None), Temporal::On);
        assert_eq!(Temporal::parse(Some("1")), Temporal::On);
        assert_eq!(Temporal::parse(Some(" off ")), Temporal::Off);
        assert_eq!(Temporal::parse(Some("0")), Temporal::Off);
        let alt: Vec<bool> = (0..4).map(|s| Temporal::Alternate.applied(s)).collect();
        assert_eq!(alt, [true, false, true, false]);
        assert!((0..4).all(|s| Temporal::On.applied(s) && !Temporal::Off.applied(s)));
    }

    #[test]
    fn normals_switch_is_the_mesh_by_default_and_alternates_every_second() {
        assert_eq!(Normals::parse(None), Normals::Mesh);
        assert_eq!(Normals::parse(Some("mesh")), Normals::Mesh);
        assert_eq!(Normals::parse(Some(" depth ")), Normals::Depth);
        assert_eq!(Normals::parse(Some("0")), Normals::Depth);
        assert_eq!(Normals::parse(Some("alt")), Normals::Alternate);
        let alt: Vec<bool> = (0..4).map(|s| Normals::Alternate.mesh(s)).collect();
        assert_eq!(alt, [true, false, true, false]);
        assert!((0..4).all(|s| Normals::Mesh.mesh(s) && !Normals::Depth.mesh(s)));
    }

    /// The mesh normals reach the pass's view space (x right, y up, z in
    /// front): a face turned to the camera points back along z, the ground
    /// up, and the flag tells the shader to read them.
    #[test]
    fn mesh_normals_turn_into_the_pass_view_space() {
        let eye = glam::Vec3::new(10.0, 5.0, 2.0);
        let view = glam::camera::rh::view::look_at_mat4(eye, glam::Vec3::new(14.0, 5.0, 2.0), glam::Vec3::Z);
        let m = normal_view(view);
        // a wall facing the camera (it looks along +x)
        assert!((m * -glam::Vec3::X - glam::Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
        assert!((m * glam::Vec3::Z - glam::Vec3::Y).length() < 1e-5);
        // the camera's right (+x on screen) is -y in the world here
        assert!((m * -glam::Vec3::Y - glam::Vec3::X).length() < 1e-5);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let on = uniforms(proj, Mat4::IDENTITY, 1.0, (64, 64), quality(2), None, Some(view));
        assert_eq!(on.misc[3], 1.0);
        let col = |i: usize| glam::Vec3::from_slice(&on.normal_view[i][..3]);
        assert!(glam::Mat3::from_cols(col(0), col(1), col(2)).abs_diff_eq(m, 1e-6));
        let off = uniforms(proj, Mat4::IDENTITY, 1.0, (64, 64), quality(2), None, None);
        assert_eq!(off.misc[3], 0.0);
        // the long history only where the prepass writes the motion
        assert_eq!(on.temporal[2], TEMPORAL_MIN_WEIGHT);
        assert_eq!(off.temporal[2], TEMPORAL_DEPTH_MIN_WEIGHT);
        // a point that moved on its own keeps a shorter, tighter history
        assert_eq!(on.own[..2], [TEMPORAL_OWN_WEIGHT, TEMPORAL_OWN_CLIP]);
    }

    /// The history targets take turns while frames follow each other; a
    /// frame skipped, one without the accumulation or without the previous
    /// camera, and new targets start again from the current frame.
    #[test]
    fn history_takes_turns_and_starts_again_after_a_gap() {
        let frame = |index, temporal, previous_camera| Frame {
            index,
            temporal,
            previous_camera,
        };
        let mut h = History::default();
        assert_eq!(h.next(frame(10, true, true)), Some((0, false)), "new targets");
        assert_eq!(h.next(frame(11, true, true)), Some((1, true)));
        assert_eq!(h.next(frame(12, true, true)), Some((0, true)));
        assert_eq!(h.next(frame(14, true, true)), Some((0, false)), "a frame without GTAO");
        assert_eq!(h.next(frame(15, true, false)), Some((1, false)), "no previous camera");
        assert_eq!(h.next(frame(16, true, true)), Some((0, true)));
        assert_eq!(h.next(frame(17, false, true)), None);
        assert_eq!(h.next(frame(18, true, true)), Some((0, false)), "after a frame without it");
        // the frame counter wraps
        let mut h = History::default();
        h.next(frame(u64::MAX, true, true));
        assert_eq!(h.next(frame(0, true, true)), Some((1, true)));
    }

    /// #3451: a photo is drawn into new targets, whose scene copy holds
    /// nothing yet: its bounce light is read from the view's last frame.
    #[test]
    fn new_targets_take_their_bounce_light_from_the_kept_frame() {
        let view = Mat4::from_translation(glam::Vec3::X);
        assert_eq!(Lit::choose(true, false, Some(view)), Lit::Previous, "the view, frame after frame");
        assert_eq!(Lit::choose(true, false, None), Lit::Previous);
        assert_eq!(
            Lit::choose(false, false, Some(view)),
            Lit::Kept(view),
            "a photo, or the view's first frame after one"
        );
        assert_eq!(Lit::choose(false, false, None), Lit::None, "nothing drawn yet");
        // a 360° capture's faces share their targets: the scene copy of the
        // second holds the first, which looked elsewhere
        assert_eq!(Lit::choose(false, true, Some(view)), Lit::None);
        assert_eq!(Lit::choose(true, true, Some(view)), Lit::None);
    }

    #[test]
    fn noise_moves_only_while_accumulating_and_history_is_read_only_when_there() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let u = |t| uniforms(proj, Mat4::IDENTITY, 1.0, (64, 64), quality(2), t, None).temporal;
        assert_eq!(u(None)[..2], [0.0, 1.0]);
        assert_eq!(u(Some((3, true)))[..2], [3.0, 0.0]);
        assert_eq!(u(Some((NOISE_FRAMES + 5, false)))[..2], [5.0, 1.0]);
        // without a history the frame samples more slices; without the
        // accumulation, as before
        let slices = |t| uniforms(proj, Mat4::IDENTITY, 1.0, (64, 64), quality(2), t, None).misc[2];
        assert_eq!(slices(None), 3.0);
        assert_eq!(slices(Some((3, true))), 3.0);
        assert_eq!(slices(Some((3, false))), 3.0 * NO_HISTORY_SLICES as f32);
    }

    // While the view turns, a point's history holds ten frames at most (its
    // weight where it moves), each with the noise of the pixel the point
    // was on, where a still pixel's holds thirty of a noise made to even out
    // over them; a point a nearer limb just uncovered holds none. The
    // occlusion on a body's skin showed its grain for as long as the view
    // turned, most beside its arms (2026-12-20, grid; the demo's mesh body
    // under `AURORA_DEMO_CAMERA=drift`, `AURORA_RT_AB`'s `around`). The
    // frame's occlusion is taken there with its surface around, each texel
    // weighing what the history lacks of the still's.
    #[test]
    fn a_history_shorter_than_the_stills_takes_its_surface_around_gpu() {
        let shader = include_str!("shaders/gtao.wgsl").replace("\r\n", "\n");
        let function = |name| crate::blend_tests::shader_function(&shader, name, &[]);
        let rule = format!(
            "{}fn rule(v: vec4<f32>) -> f32 {{ return history_lack(v.x, v.y, v.z); }}",
            function("history_lack"),
        );
        // (frames the history holds, the frame's least weight there, the
        // still's): still and full; the view turning; the point moving on
        // its own; just uncovered; nine frames after; and the depth's
        // normals, whose still weighs what the turning does
        let still = TEMPORAL_MIN_WEIGHT;
        let cases = [
            [100.0, still, still, 0.0],
            [100.0, TEMPORAL_MOVING_WEIGHT, still, 0.0],
            [100.0, TEMPORAL_OWN_WEIGHT, still, 0.0],
            [0.0, still, still, 0.0],
            [9.0, still, still, 0.0],
            [100.0, TEMPORAL_MOVING_WEIGHT, TEMPORAL_DEPTH_MIN_WEIGHT, 0.0],
        ];
        let temporal = function("temporal");
        assert_eq!(
            temporal
                .matches("let lack = history_lack(count, floor_w, g.temporal.z) * g.own.z;")
                .count(),
            1
        );
        // nothing read where the history lacks nothing: a still view costs
        // and looks as before
        assert!(temporal.contains("if (lack > 0.0) {\n        fresh = surface_occlusion(px, cur, zc, tilt, lack);"));
        assert!(temporal.contains("let alpha = max(1.0 / (count + 1.0), floor_w);"));
        assert!(temporal.contains("mix(hist, fresh, alpha)") && !temporal.contains("mix(hist, cur, alpha)"));
        // the surface around: the pixel's depth, within its slope over the
        // texels between
        let surface = function("surface_occlusion");
        assert!(surface.contains("abs(depth0(q) - zc) > 0.01 * zc + slope * f32(SURFACE_STRIDE)"));
        // only on a frame that reads a history: one without keeps its look
        assert_eq!(
            [surface_gate(true, false), surface_gate(false, false), surface_gate(true, true)],
            [1.0, 0.0, 0.0]
        );
        let Some(lack) = crate::blend_tests::evaluate(&rule, &cases) else {
            return;
        };
        for (got, want) in lack.iter().zip([0.0, 0.7, 0.85, 0.97, 0.7, 0.0]) {
            assert!((got - want).abs() < 1e-5, "{lack:?}");
        }
    }

    // The ground beside a wheel that rolls past owes its occlusion to it: the
    // history gives way there as fast as the wheel goes, whether the eye
    // stands or goes along, and nowhere else. Kept for thirty frames, it
    // drew a dark trail behind every wheel and foot.
    #[test]
    fn the_ground_forgets_the_occlusion_of_what_passes_by_gpu() {
        let shader = include_str!("shaders/gtao.wgsl").replace("\r\n", "\n");
        let function = |name| crate::blend_tests::shader_function(&shader, name, &["PASSER_LAG", "FAR"]);
        let once = |name: &str| crate::blend_tests::shader_function(&shader, name, &[]);
        let temporal = once("temporal");
        assert!(temporal.contains("floor_w = max(floor_w, passes_by(uv, zc));"));
        // one look a pixel, for its whole workgroup: eight of its own cost
        // 0.05 ms a frame with nothing on the move
        assert_eq!(temporal.matches("look_around(").count(), 1);
        assert!(temporal.contains("passers[atomicAdd(&passers_found, 1u)] = met;"));
        assert!(!once("passes_by").contains("textureLoad") && !once("passes_by").contains("depth0"));
        assert_eq!(
            [passers_gate(true, false), passers_gate(false, false), passers_gate(true, true)],
            [1.0, 0.0, 0.0]
        );
        let passes = [once("look_around"), function("passes_by")]
            .concat()
            .replace("textureLoad(normal_tex, src, 0)", "drawn_at(src)")
            .replace("textureDimensions(normal_tex)", "vec2<u32>(1024u)")
            .replace("atomicLoad(&passers_found)", "passers_found");
        // a wheel 0.3 m wide, 0.6 m long and high on the ground 5 m ahead and
        // 1.6 m under the eye; a frame moves it `wheel` m on, and the eye
        // `eye` m
        let rule = format!(
            "struct Gtao {{ proj: vec4<f32>, depth: vec4<f32>, radius: vec4<f32>, misc: vec4<f32>, temporal: vec4<f32>, reproj: mat4x4<f32>, normal_view: mat3x3<f32> }}
var<private> g: Gtao;
var<private> wheel: f32;
var<private> eye: f32;
var<private> passers: array<vec4<f32>, 64>;
var<private> passers_found: u32;
{}
// (`pixel_noise` of a whole frame, the same in the renderer)
fn pixel_noise(px: vec2<u32>, t: u32) -> vec2<f32> {{
    let index = hilbert_index(px.x % HILBERT_WIDTH, px.y % HILBERT_WIDTH) + 288u * (t % 64u);
    return fract(vec2<f32>(0.5) + f32(index) * vec2<f32>(0.75487766624669276005, 0.5698402909980532659114));
}}
{}{}
// how far the ground or the wheel is through `uv`, and 1 on the wheel
fn scene(uv: vec2<f32>) -> vec2<f32> {{
    let to = view_position(uv, 1.0);
    let front = to * 5.0;
    if (abs(front.x) < 0.15 && front.y > -1.6 && front.y < -1.0) {{ return vec2<f32>(5.0, 1.0); }}
    let over = -1.0 / min(to.y, -1e-4);
    if (abs(to.x * over) < 0.15 && over > 5.0 && over < 5.6) {{ return vec2<f32>(over, 1.0); }}
    return vec2<f32>(min(1.6 / max(-to.y, 1e-4), FAR), 0.0);
}}
fn uv_of(q: vec2<i32>) -> vec2<f32> {{ return (vec2<f32>(q) + vec2<f32>(0.5)) / target_size(); }}
fn depth0(q: vec2<i32>) -> f32 {{ return scene(uv_of(q)).x; }}
fn drawn_at(q: vec2<i32>) -> vec4<f32> {{
    let uv = uv_of(q);
    let met = scene(uv);
    if (met.x >= FAR * 0.5) {{ return vec4<f32>(0.0); }}
    let then = view_position(uv, met.x) + vec3<f32>(0.0, 0.0, eye - wheel * met.y);
    let was = vec2<f32>(then.x, -then.y) * g.proj.xy / then.z * 0.5 + vec2<f32>(0.5);
    return vec4<f32>(0.5, 0.5, uv - was);
}}
{passes}
fn rule(v: vec4<f32>) -> f32 {{
    let f = 1.7;
    wheel = v.z;
    eye = v.w;
    g.proj = vec4<f32>(f, f, 0.0, 0.0);
    g.depth = vec4<f32>(0.1, 0.0, 1024.0, 1024.0);
    g.radius = vec4<f32>({EFFECT_RADIUS:?}, 0.0, 0.0, 0.0);
    g.misc = vec4<f32>(0.0, 1.0, 1.0, 1.0);
    g.reproj = mat4x4<f32>(vec4<f32>(f, 0.0, 0.0, 0.0), vec4<f32>(0.0, f, 0.0, 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0), vec4<f32>(0.0, 0.0, 0.1, eye));
    g.normal_view = mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0));
    // the ground `v.y` m this side of the wheel, over 64 frames
    let at = vec3<f32>(v.x, -1.6, 5.0 - v.y);
    let uv = vec2<f32>(at.x, -at.y) * f / at.z * 0.5 + vec2<f32>(0.5);
    let px = vec2<i32>(uv * target_size());
    var sum = 0.0;
    for (var t = 0u; t < 64u; t++) {{
        g.temporal = vec4<f32>(f32(t), 0.0, 0.0, 0.0);
        // (its workgroup's looks)
        passers_found = 0u;
        for (var i = 0; i < 64; i++) {{
            let q = px / 8 * 8 + vec2<i32>(i % 8, i / 8);
            let met = look_around(q, depth0(q));
            if (met.w > 0.0) {{
                passers[passers_found] = met;
                passers_found += 1u;
            }}
        }}
        sum += passes_by(uv_of(px), depth0(px)) / 64.0;
    }}
    return sum;
}}",
            crate::blend_tests::shader_function(&shader, "hilbert_index", &["HILBERT_WIDTH"]),
            once("target_size"),
            [once("view_position"), once("ground_step")].concat(),
        );
        // beside it, 10 cm and 40 cm behind it, and out of its reach
        let of = |wheel: f32, eye: f32| {
            let places = [[0.0, 0.1], [0.0, 0.4], [0.0, 1.2]].map(|[x, y]| [x, y, wheel, eye]);
            crate::blend_tests::evaluate(&rule, &places)
        };
        let Some(still) = of(0.0, 0.0) else {
            return;
        };
        assert_eq!(still, [0.0; 3]);
        for eye in [0.02, 0.05, 0.5] {
            let still = of(0.0, eye).expect("a GPU, as above");
            assert!(still.iter().all(|w| *w < 0.01), "the eye alone, {eye} m a frame: {still:?}");
        }
        for (wheel, eye) in [(0.05, 0.0), (0.05, 0.05), (0.5, 0.5)] {
            let w = of(wheel, eye).expect("a GPU, as above");
            assert!(
                w[0] > 0.6 && w[1] > 0.15 && w[1] <= w[0] && w[2] == 0.0,
                "{wheel} m a frame, the eye {eye}: {w:?}"
            );
        }
    }

    // What a pixel takes of its surface around lies at its depth within the
    // surface's slope, told by the smaller step to its two neighbours on
    // each axis. A strip one texel wide has what lies behind it on both
    // sides, the sky or a wall: that step is no slope, and with it the
    // strip took the sky's occlusion, or the wall's, for as long as it
    // moved. The history's own test keeps its slope as it was.
    #[test]
    fn a_strip_one_texel_wide_has_no_slope_across_it_gpu() {
        let shader = include_str!("shaders/gtao.wgsl").replace("\r\n", "\n");
        let function = |name| crate::blend_tests::shader_function(&shader, name, &[]);
        let temporal = function("temporal");
        assert_eq!(temporal.matches("tilt = surface_slope(steps);").count(), 1);
        assert!(temporal.contains("let slope = 1.5 * (gx + gy);"));
        let rule = format!(
            "{}fn rule(v: vec4<f32>) -> f32 {{ return surface_slope(v); }}",
            function("surface_slope"),
        );
        // how far the neighbours lie from the pixel's depth (left, right,
        // up, down): a plane tilted across; tilted both ways; a depth edge
        // on its left; a strip before the sky; before a wall 5 m behind; the
        // bottom of a groove; and an edge beside a level surface
        let cases = [
            [-0.02, 0.02, 0.0, 0.0],
            [-0.02, 0.021, 0.01, -0.011],
            [5.0, -0.02, 0.0, 0.0],
            [99_999.0, 99_999.0, -0.001, 0.001],
            [5.0, 5.0, 0.0, 0.0],
            [-0.3, -0.2, 0.01, -0.01],
            [5.0, 0.0, 0.0, 0.0],
        ];
        let Some(slope) = crate::blend_tests::evaluate(&rule, &cases) else {
            return;
        };
        for (got, want) in slope.iter().zip([0.03, 0.045, 0.03, 0.0015, 0.0, 0.015, 0.0]) {
            assert!((got - want).abs() < 1e-6, "{slope:?}");
        }
    }

    #[test]
    fn intensity_override_is_a_clamped_number() {
        assert_eq!(parse_intensity(None), None);
        assert_eq!(parse_intensity(Some(" 2.5 ")), Some(2.5));
        assert_eq!(parse_intensity(Some("40")), Some(8.0));
        assert_eq!(parse_intensity(Some("-1")), Some(0.0));
        assert_eq!(parse_intensity(Some("NaN")), None);
        assert_eq!(parse_intensity(Some("much")), None);
    }

    #[test]
    fn no_frame_makes_the_indirect_light_the_traced_one_stands_for() {
        assert!(makes_indirect(true, true, false));
        assert!(
            !makes_indirect(true, true, true),
            "nothing reads it: the traced light is bound in its place"
        );
        assert!(!makes_indirect(true, false, false) && !makes_indirect(false, true, false));
    }

    #[test]
    fn indirect_switch_follows_the_settings_unless_forced() {
        assert_eq!(Indirect::parse(None), Indirect::Settings);
        assert_eq!(Indirect::parse(Some(" 1")), Indirect::On);
        assert_eq!(Indirect::parse(Some("0")), Indirect::Off);
        assert_eq!(Indirect::parse(Some("alt")), Indirect::Alternate);
        assert!(Indirect::Settings.needed(true) && !Indirect::Settings.needed(false));
        assert!(Indirect::On.needed(false) && !Indirect::Off.needed(true));
        // alternate keeps the targets and lights every other second
        assert!(Indirect::Alternate.needed(false));
        let alt: Vec<bool> = (0..4).map(|s| Indirect::Alternate.applied(false, s)).collect();
        assert_eq!(alt, [true, false, true, false]);
        assert!((0..4).all(|s| Indirect::Settings.applied(true, s) && !Indirect::Off.applied(true, s)));
    }

    /// The shader's `sector` and `sectors_between` (gtao.wgsl), line for line.
    fn sector(angle: f32, nn: f32) -> f32 {
        ((angle - nn).clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2).sin() + 1.0) * 0.5
    }

    fn sectors_between(t0: f32, t1: f32) -> u32 {
        let lo = (t0.min(t1) * 32.0).floor().clamp(0.0, 32.0) as u32;
        let hi = (t0.max(t1) * 32.0).ceil().clamp(0.0, 32.0) as u32;
        if hi <= lo {
            return 0;
        }
        let count = hi - lo;
        let ones = if count >= 32 { u32::MAX } else { (1 << count) - 1 };
        ones << lo
    }

    /// The sectors are cosine-weighted: a wall standing beside the pixel
    /// from its horizon up to 45° above it hides 1 - sin 45° of its side's
    /// half, an object straight above hides the middle, and the order of
    /// the front and the back does not matter.
    #[test]
    fn sectors_cover_the_cosine_weighted_half_disc() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
        let all = sectors_between(sector(-FRAC_PI_2, 0.0), sector(FRAC_PI_2, 0.0));
        assert_eq!(all, u32::MAX);
        assert_eq!(sectors_between(0.5, 0.5), 0);
        // from 45° to the horizon on the positive side: (1 - sin 45°) / 2 of
        // the 32 sectors, rounded outwards
        let wall = sectors_between(sector(FRAC_PI_4, 0.0), sector(FRAC_PI_2, 0.0));
        let share = wall.count_ones() as f32 / 32.0;
        assert!((share - (1.0 - FRAC_PI_4.sin()) / 2.0).abs() <= 1.0 / 32.0, "{share}");
        assert_eq!(wall.leading_zeros(), 0, "the wall's sectors end at the horizon");
        // a thin object right above: a few sectors in the middle
        let above = sectors_between(sector(0.05, 0.0), sector(-0.05, 0.0));
        assert!(above.count_ones() <= 3 && above & (1 << 16) != 0, "{above:032b}");
        assert_eq!(sectors_between(0.2, 0.6), sectors_between(0.6, 0.2));
        // the table of the sectors' centres is their angle
        let centre = |k: f32| ((k + 0.5) / 16.0 - 1.0).asin();
        assert!((sector(centre(7.0), 0.0) * 32.0 - 7.5).abs() < 1e-4);
    }

    /// A point of the GTAO pass's view space lands where the previous
    /// frame's camera saw it: the same camera gives the same clip position,
    /// a camera moved sideways shifts it.
    #[test]
    fn reprojection_finds_the_point_in_the_previous_frame() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let view = glam::camera::rh::view::look_at_mat4(glam::Vec3::new(10.0, 5.0, 2.0), glam::Vec3::new(14.0, 7.0, 2.5), glam::Vec3::Z);
        let world = glam::Vec3::new(13.0, 8.0, 2.2);
        let v = view.transform_point3(world);
        // the pass's view space: z in front
        let p = glam::Vec4::new(v.x, v.y, -v.z, 1.0);
        let same = reprojection(view, proj * view) * p;
        let expect = proj * view * world.extend(1.0);
        assert!((same / same.w - expect / expect.w).length() < 1e-4, "{same} {expect}");
        let moved = glam::camera::rh::view::look_at_mat4(glam::Vec3::new(10.5, 5.0, 2.0), glam::Vec3::new(14.5, 7.0, 2.5), glam::Vec3::Z);
        let before = reprojection(view, proj * moved) * p;
        let expect = proj * moved * world.extend(1.0);
        assert!((before / before.w - expect / expect.w).length() < 1e-4);
        assert!((before.x / before.w - same.x / same.w).abs() > 0.01);
    }

    /// The shader's `cone_specular_occlusion` (common.wgsl), line for line.
    fn cone_specular_occlusion(bent: glam::Vec3, visibility: f32, r: glam::Vec3, roughness: f32) -> f32 {
        fn caps(cos_a: f32, cos_b: f32, cos_d: f32) -> f32 {
            let (ra, rb, d) = (
                cos_a.clamp(-1.0, 1.0).acos(),
                cos_b.clamp(-1.0, 1.0).acos(),
                cos_d.clamp(-1.0, 1.0).acos(),
            );
            if ra.min(rb) <= ra.max(rb) - d {
                return 1.0 - cos_a.max(cos_b);
            }
            if ra + rb <= d {
                return 0.0;
            }
            let delta = (ra - rb).abs();
            let x = 1.0 - ((d - delta) / (ra + rb - delta).max(1e-4)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x) * (1.0 - cos_a.max(cos_b))
        }
        let smooth = |e0: f32, e1: f32, x: f32| {
            let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let a = roughness * roughness;
        let cos_v = (1.0 - visibility).max(0.0).sqrt();
        let cos_s = (-std::f32::consts::LOG2_10 * a * a).exp2().min(0.9);
        let cos_b = bent.dot(r);
        let open = caps(0.0, cos_s, cos_b);
        let so = if open > 1e-6 { caps(cos_v, cos_s, cos_b) / open } else { 0.0 };
        1.0 + (so.clamp(0.0, 1.0).max(visibility) - 1.0) * smooth(0.01, 0.09, a)
    }

    /// Open surroundings let a reflection through, a crease hides the rays
    /// that leave away from its opening, and a mirror keeps its reflection.
    #[test]
    fn specular_occlusion_follows_the_opening_and_spares_mirrors() {
        let up = glam::Vec3::Z;
        // nothing around: the visibility cone is the whole hemisphere, and
        // a grazing ray (the rim of a sphere) keeps its reflection too
        assert!((cone_specular_occlusion(up, 1.0, up, 0.6) - 1.0).abs() < 1e-5);
        let rim = glam::Vec3::new(1.0, 0.0, 0.05).normalize();
        assert!((cone_specular_occlusion(up, 1.0, rim, 0.6) - 1.0).abs() < 1e-5);
        // a crease opening upwards: a ray up passes, a grazing one is hidden
        // down to the crease's ambient light, no further
        let grazing = glam::Vec3::new(1.0, 0.0, 0.1).normalize();
        let along = cone_specular_occlusion(up, 0.35, up, 0.6);
        let across = cone_specular_occlusion(up, 0.35, grazing, 0.6);
        assert!(along > 0.7 && (across - 0.35).abs() < 1e-5, "{along} {across}");
        // the less visible, the less reflection (same ray, rough enough)
        let r = glam::Vec3::new(0.5, 0.0, 1.0).normalize();
        let v: Vec<f32> = [1.0, 0.8, 0.6, 0.4, 0.2]
            .iter()
            .map(|&vis| cone_specular_occlusion(up, vis, r, 0.7))
            .collect();
        assert!(v.windows(2).all(|w| w[0] >= w[1] - 1e-5), "{v:?}");
        // a mirror (roughness below 0.3) is left alone, in any crease
        assert!((cone_specular_occlusion(up, 0.2, grazing, 0.1) - 1.0).abs() < 1e-6);
        // and the result stays between 0 and 1
        for vis in [0.0, 0.03, 0.5, 1.0] {
            for rough in [0.0, 0.3, 0.5, 1.0] {
                let so = cone_specular_occlusion(up, vis, grazing, rough);
                assert!((0.0..=1.0).contains(&so), "{vis} {rough} {so}");
            }
        }
    }

    /// Under something that hovers low over a floor seen along it, the bent
    /// normal leans to the camera and the mirrored ray leaves the other
    /// way, the whole lobe behind the bent normal's hemisphere: the
    /// reflection is as hidden there as just before the lobe left, where it
    /// was shown whole (a pale patch in the middle of the shade).
    #[test]
    fn specular_occlusion_does_not_jump_behind_the_bent_normal() {
        let bent = glam::Vec3::Z;
        let ray = |degrees: f32| {
            let a = degrees.to_radians();
            glam::Vec3::new(a.sin(), 0.0, a.cos())
        };
        // (at a roughness of 0.6 the lobe is 42 degrees wide: it leaves the
        // hemisphere at 132 degrees from the bent normal)
        for vis in [0.1, 0.35, 0.8] {
            let before = cone_specular_occlusion(bent, vis, ray(125.0), 0.6);
            let behind = cone_specular_occlusion(bent, vis, ray(140.0), 0.6);
            assert!((before - vis).abs() < 1e-5, "{vis} {before}");
            assert!((behind - vis).abs() < 1e-5, "{vis} {behind}");
        }
        // open surroundings keep their reflection whole, behind too
        assert!((cone_specular_occlusion(bent, 1.0, ray(140.0), 0.6) - 1.0).abs() < 1e-5);
        // and a mirror is left alone
        assert!((cone_specular_occlusion(bent, 0.2, ray(140.0), 0.1) - 1.0).abs() < 1e-6);
    }

    /// The view depth the shader rebuilds from the projection's terms is the
    /// distance in front of the camera, and the position matches the point.
    #[test]
    fn uniforms_rebuild_view_positions() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let u = uniforms(proj, Mat4::IDENTITY, 1.0, (1600, 1000), quality(2), None, None);
        // a point 7 m in front, 1 m right and 0.5 m up (right-handed view: -z)
        let p = glam::Vec4::new(1.0, 0.5, -7.0, 1.0);
        let clip = proj * p;
        let (ndc, d) = (glam::Vec2::new(clip.x / clip.w, clip.y / clip.w), clip.z / clip.w);
        let z = u.depth[0] / (d + u.depth[1]);
        assert!((z - 7.0).abs() < 1e-4, "{z}");
        let xy = (ndc + glam::Vec2::new(u.proj[2], u.proj[3])) / glam::Vec2::new(u.proj[0], u.proj[1]) * z;
        assert!((xy.x - 1.0).abs() < 1e-4 && (xy.y - 0.5).abs() < 1e-4, "{xy}");
    }

    /// The upsample as it was written before it was written out for the
    /// Apple GPUs: its texels and weights in arrays, gone through in loops.
    const UPSAMPLE_IN_LOOPS: &str = r#"struct UpsampleTaps {
    p: array<vec2<i32>, 4>,
    w: vec4<f32>,
}

// The four half-resolution texels around full-resolution pixel `px`, and
// their weights. Texel `i` holds full pixel `2 i` (the top left of its
// 2 x 2, `prefilter_depth0`), so pixel `2 i + 1` sits halfway to the next.
// Its depth is level 0 of `depth_mips`, the one the occlusion came from.
fn upsample_taps(px: vec2<i32>) -> UpsampleTaps {
    let low = vec2<i32>(textureDimensions(depth_mips, 0));
    let p = vec2<f32>(px) * 0.5;
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    let full = vec2<i32>(textureDimensions(depth_tex));
    let z = view_depth(textureLoad(depth_tex, min(px, full - vec2<i32>(1)), 0));
    let offsets = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));
    let bilinear = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    var t: UpsampleTaps;
    var nearest = 0;
    var nearest_rel = 1e30;
    for (var i = 0; i < 4; i++) {
        let q = clamp(base + offsets[i], vec2<i32>(0), low - vec2<i32>(1));
        let rel = abs(textureLoad(depth_mips, q, 0).x - z) / max(z, 1e-4);
        t.p[i] = q;
        t.w[i] = bilinear[i] * exp(-rel * UPSAMPLE_DEPTH_FALLOFF);
        if (rel < nearest_rel) {
            nearest_rel = rel;
            nearest = i;
        }
    }
    let sum = dot(t.w, vec4<f32>(1.0));
    if (sum < 1e-4) {
        // every texel across an edge (a thin object one pixel wide): the
        // closest in depth alone
        t.w = vec4<f32>(0.0);
        t.w[nearest] = 1.0;
    } else {
        t.w /= sum;
    }
    return t;
}

@compute @workgroup_size(8, 8)
fn upsample(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(up_out))) {
        return;
    }
    let px = vec2<i32>(id.xy);
    let t = upsample_taps(px);
    var v = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        v += textureLoad(ao_in, t.p[i], 0) * t.w[i];
    }
    textureStore(up_out, px, v);
}

@compute @workgroup_size(8, 8)
fn upsample_il(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(up_il_out))) {
        return;
    }
    let px = vec2<i32>(id.xy);
    let t = upsample_taps(px);
    var v = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        v += textureLoad(il_in, t.p[i], 0) * t.w[i];
    }
    textureStore(up_il_out, px, v);
}
"#;

    /// The written-out upsample gives what the loops gave, for the occlusion
    /// (eight bits) and for the indirect light (halves): over a scene of
    /// surfaces, edges and thin things one pixel wide, where every texel is
    /// across an edge and the closest in depth is taken alone.
    #[test]
    fn the_upsample_written_out_gives_what_its_loops_gave_gpu() {
        let _gpu = crate::test_gpu::lock();
        // the renderer's own API only: the loops of before do not compile
        // for Direct3D (FXC refuses a write to a vector's component chosen
        // at run time), which the renderer never uses
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let production = include_str!("shaders/gtao.wgsl");
        let at = production.find("struct UpsampleTaps {").expect("the upsample's struct");
        let loops = format!("{}{UPSAMPLE_IN_LOOPS}", &production[..at]);
        assert!(
            production[at..].contains("fn upsample_il("),
            "the upsample is the shader's last part"
        );

        // odd sizes: the last column and row are clamped
        let (full, low) = ((67u32, 45u32), (34u32, 23u32));
        let mut seed = 0x2545_f491u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let texture = |label, (width, height): (u32, u32), format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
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
        let sampled = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        // The scene's depth: every pixel 5 m away. A depth buffer is not
        // written from the CPU: a triangle draws it.
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let u = uniforms(proj, Mat4::IDENTITY, 1.0, full, quality(2), None, None);
        let d = u.depth[0] / 5.0 - u.depth[1];
        let depth = texture(
            "depth",
            full,
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let depth_view = depth.create_view(&Default::default());
        let triangle = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("depth"),
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
                        return vec4<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), {d:?}, 1.0);
                    }}"
                )
                .into(),
            ),
        });
        let draw = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("depth"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &triangle,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        // The half-resolution depths around those 5 m: the surface itself,
        // a little off it, and far across an edge (most texels, so that
        // many pixels have all four across one).
        let depths: Vec<f32> = (0..low.0 * low.1)
            .map(|_| match next() % 8 {
                0 => 5.0,
                1 => 5.0 * (1.0 + (next() % 1000) as f32 * 1e-4),
                2 => 5.0 * (1.0 - (next() % 1000) as f32 * 1e-4),
                _ => 5.0 * (1.5 + (next() % 1000) as f32 * 0.02),
            })
            .collect();
        let depth_mips = texture("depth mips", low, wgpu::TextureFormat::R32Float, sampled);
        write(&depth_mips, bytemuck::cast_slice(&depths), 4);
        // halves between 2^-14 and 2, as bits
        let mut halves = || -> Vec<u16> {
            (0..low.0 * low.1 * 4)
                .map(|_| ((1 + (next() % 15) as u16) << 10) | (next() & 0x3ff) as u16)
                .collect()
        };
        let ao_in = texture("ao", low, wgpu::TextureFormat::Rgba16Float, sampled);
        write(&ao_in, bytemuck::cast_slice(&halves()), 8);
        let il_in = texture("il", low, wgpu::TextureFormat::Rgba16Float, sampled);
        write(&il_in, bytemuck::cast_slice(&halves()), 8);
        let params = crate::gpu_alloc::buffer_init(&device, "gtao", bytemuck::bytes_of(&u), wgpu::BufferUsages::UNIFORM);

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth"),
                color_attachments: &[],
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
            pass.set_pipeline(&draw);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);

        // one entry point of one source: its result's bytes
        let run = |source: &str, entry: &str, input: (u32, &wgpu::Texture), output: u32, format: wgpu::TextureFormat, texel: u32| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(entry),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            let out = texture(
                "out",
                full,
                format,
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let (mips_view, in_view, out_view) = (view(&depth_mips), view(input.1), view(&out));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(entry),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&depth_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&mips_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: input.0,
                        resource: wgpu::BindingResource::TextureView(&in_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: output,
                        resource: wgpu::BindingResource::TextureView(&out_view),
                    },
                ],
            });
            let row = (full.0 * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let read = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("read"),
                size: crate::readback::readback_size(u64::from(row * full.1)),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups(full.0.div_ceil(8), full.1.div_ceil(8), 1);
            }
            encoder.copy_texture_to_buffer(
                out.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                out.size(),
            );
            queue.submit([encoder.finish()]);
            read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let data = read.slice(..).get_mapped_range().expect("mapped");
            let width = (full.0 * texel) as usize;
            data.chunks(row as usize).flat_map(|r| r[..width].to_vec()).collect::<Vec<u8>>()
        };
        for (entry, input, output, format, texel) in [
            ("upsample", (7, &ao_in), 19, wgpu::TextureFormat::Rgba8Unorm, 4),
            ("upsample_il", (10, &il_in), 20, wgpu::TextureFormat::Rgba16Float, 8),
        ] {
            let was = run(&loops, entry, input, output, format, texel);
            let now = run(production, entry, input, output, format, texel);
            assert_eq!(was.len(), (full.0 * full.1 * texel) as usize);
            // (a result that is nothing would compare equal too)
            assert!(was.iter().filter(|&&b| b != 0).count() > was.len() / 4, "{entry}: an empty result");
            let different = was.iter().zip(&now).filter(|(a, b)| a != b).count();
            assert_eq!(different, 0, "{entry}: {different} of {} bytes differ", was.len());
        }
    }

    /// The Hilbert index (shader's `hilbert_index`) visits every pixel of a
    /// 64 x 64 tile once, each step to a neighbour.
    #[test]
    fn hilbert_index_walks_the_tile() {
        fn hilbert(mut x: u32, mut y: u32) -> u32 {
            let mut index = 0;
            let mut level = 32;
            while level > 0 {
                let rx = u32::from(x & level > 0);
                let ry = u32::from(y & level > 0);
                index += level * level * ((3 * rx) ^ ry);
                if ry == 0 {
                    if rx == 1 {
                        x = 63 - x;
                        y = 63 - y;
                    }
                    std::mem::swap(&mut x, &mut y);
                }
                level /= 2;
            }
            index
        }
        let mut at = vec![(0u32, 0u32); 64 * 64];
        let mut seen = vec![false; 64 * 64];
        for y in 0..64 {
            for x in 0..64 {
                let i = hilbert(x, y) as usize;
                assert!(!seen[i], "index {i} twice");
                seen[i] = true;
                at[i] = (x, y);
            }
        }
        for w in at.windows(2) {
            let d = w[0].0.abs_diff(w[1].0) + w[0].1.abs_diff(w[1].1);
            assert_eq!(d, 1, "{:?} -> {:?}", w[0], w[1]);
        }
    }
}
