// build_dispatch_list ports Bend Studio's BuildDispatchList (bend_sss_cpu.h).
// Original notice:
//
// Copyright 2023 Sony Interactive Entertainment.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Screen-space contact shadows of the sun or the moon: Bend Studio's
//! screen space shadows (Apache 2.0, see NOTICE.md) in one compute shader
//! run over a few dispatches from the single-sample depth prepass
//! (shaders/contact_shadows.wgsl). The sun's shadow map lacks the
//! resolution for what touches: feet on the ground, objects resting on a
//! surface, folds, jewellery; a short march towards the light on screen
//! finds those occluders and the shading takes the darker of the two
//! (`contact_light` in common.wgsl). Opaque faces of the main view only.
//!
//! The dispatches are laid out around the light's point on screen
//! ([`build_dispatch_list`], a port of Bend's `BuildDispatchList`,
//! bend_sss_cpu.h): each workgroup is a wavefront of [`WAVE_SIZE`] pixels
//! along a ray towards that point, in up to eight dispatches.
//!
//! What casts: the depth prepass (opaque and masked faces, terrain), and,
//! drawn into a copy of it each frame, the blended faces opaque to the eye
//! (`SCREEN_BLEND_ALPHA`: the many mesh bodies, shoes and hair whose faces
//! are blended though they look opaque) and the impostor cards; those
//! blended faces then also receive them.
//!
//! How deep a caster is: one depth a pixel does not say. Right behind its
//! visible face, and near the pixel, the march is sure, and so it is of a
//! caster it meets within a centimetre or two. Further off, it guesses the
//! caster as deep as it is wide along the ray ([`OCCLUDER_DEPTH`],
//! [`DEPTH_FOR_WIDTH`]) and leaves the guess in the mask: the sun's shadow
//! map, too coarse to draw a contact but not to say whether the place is in
//! the shade, settles it (`contact_light` in common.wgsl). Further off than a
//! few centimetres the shadow is the map's alone. The edges are then softened,
//! more and more with the distance to the caster
//! (contact_shadows_filter.wgsl).
//!
//! How far the march goes: 60 pixels, and 15 cm at least from 40 cm on: a
//! pixel near the camera takes its last samples further and further apart
//! (`stretch_of`), or the march would end inside the toe it meets and take it
//! for a thin thing.
//!
//! What takes none: with ray tracing, a face showing a bake
//! (`contact_skin` in common.wgsl, `flags::SKIN` in types.rs: a system
//! avatar part, or a worn rigged face whose base texture is a bake
//! placeholder with a bake wearer - a mesh head or body after its bakes;
//! rigged clothing on its own texture, an animesh face showing the
//! placeholder as an ordinary texture, and a face whose bake a media
//! texture replaces, still take them) takes the traced sun alone. Without
//! ray tracing only a head bake face takes none (`contact_head_skin`,
//! `flags::SKIN_HEAD`): at the millimetres of a face the march lays the
//! lips' own lip-shaped band on the philtrum and the chin, which no guard
//! covers, while a body's contact shadows are real. Such a face still
//! casts (the ground under the feet), it only does not receive. And a
//! surface turned from the light (`turned_from_light`,
//! contact_shadows.wgsl). The march finds that surface itself in front of
//! its ray, and on a rounded mesh, whose smooth normals still light the
//! faces just past the edge of shade, each such face came out dark as a
//! whole: steps of shade along the triangles of an avatar or of a dress.
//!
//! `AURORA_CONTACT_SHADOWS=0|1|alt|prepass|shell` overrides the setting for
//! a comparison; `alt` switches every second, `prepass`: the prepass alone
//! casts (before the blended faces and the cards were added), `shell`: the
//! occluders are Bend's thin shell instead of [`OCCLUDER_DEPTH`] deep.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// Pixels per wavefront (one workgroup). Must match the shader's.
pub(crate) const WAVE_SIZE: i32 = 64;

/// Bend's samples per pixel (SampleCount): the shadow's length in pixels
/// of the window, and HardShadowSamples, the first of them that alone can
/// shadow the pixel (the last twice as many fade out).
const SAMPLE_COUNT: f32 = 60.0;
const HARD_SHADOW_SAMPLES: f32 = 4.0;

/// The most samples per pixel (8 times Bend's), for a photo up to 8 times
/// taller than the viewfinder's view of it: 9 depth reads per thread, 39
/// where the wavefront has a pixel near the camera ([`STRETCH_MOST`]), and
/// 10 KB of workgroup memory (of the 16 KB every device has).
pub(crate) const MAX_SAMPLE_COUNT: i32 = 480;

/// How many times its samples the march is long at most, in pixels, for a
/// pixel near the camera (contact_shadows.wgsl `STRETCH_MOST`).
const STRETCH_MOST: i32 = 5;

/// The samples per pixel and the hard ones for an image `scale` times
/// taller than the viewfinder's view of the same field (1 in the window).
/// At a fixed 60 pixels a 4K or 8K photo, 3 to 7 times the window's
/// height, had shadows 3 to 7 times shorter than the viewfinder showed
/// (issue #1662); in proportion they keep their length in the image.
pub(crate) fn samples(scale: f32) -> (i32, i32) {
    let scale = if scale.is_finite() { scale.max(1.0) } else { 1.0 };
    let count = ((SAMPLE_COUNT * scale).round() as i32).min(MAX_SAMPLE_COUNT);
    let hard = ((HARD_SHADOW_SAMPLES * count as f32 / SAMPLE_COUNT).round() as i32).max(1);
    (count, hard)
}

/// The shader for `count` samples per pixel, `hard` of them hard
/// ([`samples`]): Bend's own for 60 and 4, otherwise its constants
/// rewritten, the last fifth fading out and as many depth reads per
/// thread as the samples need. A constant of the shader rather than of the
/// dispatch: with loops of a count only known when it runs, the window's
/// pass took 0.84 ms instead of 0.45 (crowd of 40, 2400 x 1350), so the
/// window keeps Bend's pipeline and a photo gets its own.
pub(crate) fn shader_source(count: i32, hard: i32) -> String {
    let source = include_str!("shaders/contact_shadows.wgsl");
    if (count, hard) == (SAMPLE_COUNT as i32, HARD_SHADOW_SAMPLES as i32) {
        return source.to_owned();
    }
    let constant = |name: &str, bend: i32, value: i32| (format!("const {name}: i32 = {bend};"), format!("const {name}: i32 = {value};"));
    let mut out = source.to_owned();
    for (from, to) in [
        constant("SAMPLE_COUNT", 60, count),
        constant("HARD_SHADOW_SAMPLES", 4, hard),
        constant("FADE_OUT_SAMPLES", 12, count / 5),
        constant("READ_COUNT", 2, count / WAVE_SIZE + 2),
        constant("READ_MOST", 6, STRETCH_MOST * count / WAVE_SIZE + 2),
    ] {
        out = out.replacen(&from, &to, 1);
    }
    out
}

/// How far, in pixels of the image, the contact shadow of a pixel reads the
/// depth around it at `scale` ([`samples`]): its samples, stretched as they
/// are near the camera ([`STRETCH_MOST`]), the bilinear read beside the ray,
/// and the filter's two radii (contact_shadows_filter.wgsl).
/// A photo drawn in tiles draws this much around each one; 0 when the
/// contact shadows are off (`on`, the setting; `AURORA_CONTACT_SHADOWS`
/// included).
pub fn tile_reach(on: bool, scale: f32) -> u32 {
    if Override::from_env().needed(on) {
        let count = samples(scale).0;
        let spread: f32 = spread_lengths(count).iter().map(|l| SPREAD_MOST * l / SAMPLE_COUNT).sum();
        (STRETCH_MOST * count) as u32 + 1 + 2 + spread.ceil() as u32
    } else {
        0
    }
}

/// The most the filter's second pass widens an edge on each side, in pixels
/// for a march of 60 (contact_shadows_filter.wgsl `SPREAD_MOST`).
const SPREAD_MOST: f32 = 7.0;

/// The marches the passes of the filter's `spread` are made for (its
/// `LENGTH`), for a march of `count` samples: that one alone in the window.
/// A photo's edges are as many times wider in pixels, and five taps across
/// them would show: narrower passes come first, each half as wide as the
/// next. An odd number: they go from one mask to the other and end in the
/// one the shading reads.
fn spread_lengths(count: i32) -> Vec<f32> {
    let passes = match count {
        ..=90 => 1,
        91..=240 => 3,
        _ => 5,
    };
    (0..passes).rev().map(|k| count as f32 / (1 << k) as f32).collect()
}

/// Bend's starting values (DispatchParameters::SetDefaults): the surface
/// thickness is a share of the depth left to the far plane (0.5 %: about
/// 5 cm at 10 m with the reversed depth of an infinite projection), the
/// edge threshold of the bilinear reads, the contrast of the shadow's
/// border.
const SURFACE_THICKNESS: f32 = 0.005;
const BILINEAR_THRESHOLD: f32 = 0.02;
const SHADOW_CONTRAST: f32 = 4.0;

/// The deepest a caster is taken to be behind its visible face, in metres.
/// Bend's window is a shell of one surface thickness (1.5 cm at 3 m): a ray
/// that went under a shoe or a hoof, through its body behind the visible
/// faces, was not stopped, and only the outline where the edges cross the ray
/// darkened the ground (issue 988). The shader takes a caster as deep as it
/// is wide along the ray ([`caster_width`]), up to this: the length of a
/// foot's front half, or a forearm's width. A hand or a foot off the surface
/// by more than this leaves its shadow to the shadow map.
const OCCLUDER_DEPTH: f32 = 0.12;

/// How deep a caster is taken to be for each metre of its width along the
/// ray. Over 1: the march crosses a foot or an arm at a slant and seldom
/// through its middle, so that it sees less than its width. At 1 the ground
/// under a paw kept lit patches (demo `AURORA_DEMO_CONTACT_SHADOWS=paws`);
/// at 2 a post 3 cm wide casts a wider shadow than the traced sun gives it
/// (`thin`).
const DEPTH_FOR_WIDTH: f32 = 1.6;

/// The shader's `tuning.w`: [`OCCLUDER_DEPTH`] in units of surface
/// thickness per unit of reversed depth. With an infinite reversed
/// projection a pixel at `z` metres has the depth `near / z`, so `depth`
/// metres are `depth / (thickness × z)` units, `depth × d / (thickness ×
/// near)`; 0 (Bend's shell) without a usable near plane.
pub(crate) fn occluder_units(depth: f32, near: f32) -> f32 {
    if near > 0.0 && depth > 0.0 {
        depth / (SURFACE_THICKNESS * near)
    } else {
        0.0
    }
}

/// The shader's `caster.x`: the depth of a caster for each pixel of its
/// width along the ray ([`DEPTH_FOR_WIDTH`]), in units of surface thickness,
/// through a lens whose pixel is `pixel` metres high a metre away ([`lens`]).
/// A pixel at `z` metres is `pixel × z` metres high and a unit `thickness ×
/// z` metres deep: the distance drops out.
pub(crate) fn caster_width(pixel: f32) -> f32 {
    let width = DEPTH_FOR_WIDTH * pixel.abs() / SURFACE_THICKNESS;
    if width.is_finite() { width } else { 0.0 }
}

/// One compute dispatch: workgroup counts and its first wave relative to
/// the light (`DispatchData`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Dispatch {
    pub wave_count: [i32; 3],
    pub wave_offset: [i32; 2],
}

/// The dispatches of one light (`DispatchList`): at most eight.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DispatchList {
    /// The light on screen: x, y in pixels (y down), z its depth, w 1 in
    /// front of the camera, -1 behind.
    pub light: [f32; 4],
    pub dispatch: [Dispatch; 8],
    pub count: usize,
}

impl DispatchList {
    pub(crate) fn dispatches(&self) -> &[Dispatch] {
        &self.dispatch[..self.count]
    }
}

/// Port of Bend's `BuildDispatchList` (bend_sss_cpu.h): the dispatches
/// that cover `min_bounds..=max_bounds` of a viewport of `viewport` pixels
/// for a light whose homogeneous clip position is `light` (a direction
/// with w = 0 for the sun). Depth in [0, 1] (no expanded range).
pub(crate) fn build_dispatch_list(
    light: [f32; 4],
    viewport: [i32; 2],
    min_bounds: [i32; 2],
    max_bounds: [i32; 2],
    wave: i32,
) -> DispatchList {
    let mut out = DispatchList::default();
    // the division loses precision when the light is very far off screen
    let mut xy_light_w = light[3];
    let fp_limit = 0.000002 * wave as f32;
    if xy_light_w >= 0.0 && xy_light_w < fp_limit {
        xy_light_w = fp_limit;
    } else if xy_light_w < 0.0 && xy_light_w > -fp_limit {
        xy_light_w = -fp_limit;
    }
    out.light[0] = ((light[0] / xy_light_w) * 0.5 + 0.5) * viewport[0] as f32;
    out.light[1] = ((light[1] / xy_light_w) * -0.5 + 0.5) * viewport[1] as f32;
    out.light[2] = if light[3] == 0.0 { 0.0 } else { light[2] / light[3] };
    // the side its point was just put on. Bend takes the sign of `light[3]`
    // itself, which calls a light exactly at right angles to the view
    // (w = 0: the sun overhead, a level view) behind the camera while its
    // point is the one in front: the rays then march away from the light,
    // down a ground that rises into them, and the whole ground is in shadow
    out.light[3] = if xy_light_w > 0.0 { 1.0 } else { -1.0 };

    let light_xy = [(out.light[0] + 0.5) as i32, (out.light[1] + 0.5) as i32];
    // the bounds, inclusive, relative to the light
    let biased = [
        min_bounds[0] - light_xy[0],
        -(max_bounds[1] - light_xy[1]),
        max_bounds[0] - light_xy[0],
        -(min_bounds[1] - light_xy[1]),
    ];
    // four quadrants around the light, each split in two on its longer axis
    // when it is not square
    for q in 0..4 {
        let vertical = q == 0 || q == 3;
        let bounds = [
            (if q & 1 != 0 { biased[0] } else { -biased[2] }).max(0) / wave,
            (if q & 2 != 0 { biased[1] } else { -biased[3] }).max(0) / wave,
            ((if q & 1 != 0 { biased[2] } else { -biased[0] }) + wave * if vertical { 1 } else { 2 } - 1).max(0) / wave,
            ((if q & 2 != 0 { biased[3] } else { -biased[1] }) + wave * if vertical { 2 } else { 1 } - 1).max(0) / wave,
        ];
        if bounds[2] - bounds[0] <= 0 || bounds[3] - bounds[1] <= 0 {
            continue;
        }
        let bias_x = i32::from(q == 2 || q == 3);
        let bias_y = i32::from(q == 1 || q == 3);
        let first = out.count;
        out.dispatch[first] = Dispatch {
            wave_count: [wave, bounds[2] - bounds[0], bounds[3] - bounds[1]],
            wave_offset: [
                (if q & 1 != 0 { bounds[0] } else { -bounds[2] }) + bias_x,
                (if q & 2 != 0 { -bounds[3] } else { bounds[1] }) + bias_y,
            ],
        };
        out.count += 1;
        // where the diagonal from the light meets the far corner of the
        // quadrant
        let mut axis_delta = biased[0] - biased[1];
        if q == 1 {
            axis_delta = biased[2] + biased[1];
        }
        if q == 2 {
            axis_delta = -biased[0] - biased[3];
        }
        if q == 3 {
            axis_delta = -biased[2] + biased[3];
        }
        axis_delta = (axis_delta + wave - 1) / wave;
        if axis_delta <= 0 {
            continue;
        }
        let second = out.count;
        let mut disp = out.dispatch[first];
        let mut disp2 = disp;
        match q {
            0 => {
                // split on y, the split one larger on x
                disp2.wave_count[2] = disp.wave_count[2].min(axis_delta);
                disp.wave_count[2] -= disp2.wave_count[2];
                disp2.wave_offset[1] = disp.wave_offset[1] + disp.wave_count[2];
                disp2.wave_offset[0] -= 1;
                disp2.wave_count[1] += 1;
            }
            1 => {
                // split on x, the split one larger on y
                disp2.wave_count[1] = disp.wave_count[1].min(axis_delta);
                disp.wave_count[1] -= disp2.wave_count[1];
                disp2.wave_offset[0] = disp.wave_offset[0] + disp.wave_count[1];
                disp2.wave_count[2] += 1;
            }
            2 => {
                // split on x, the split one larger on y
                disp2.wave_count[1] = disp.wave_count[1].min(axis_delta);
                disp.wave_count[1] -= disp2.wave_count[1];
                disp.wave_offset[0] += disp2.wave_count[1];
                disp2.wave_count[2] += 1;
                disp2.wave_offset[1] -= 1;
            }
            _ => {
                // split on y, the split one larger on x
                disp2.wave_count[2] = disp.wave_count[2].min(axis_delta);
                disp.wave_count[2] -= disp2.wave_count[2];
                disp.wave_offset[1] += disp2.wave_count[2];
                disp2.wave_count[1] += 1;
            }
        }
        out.dispatch[first] = disp;
        out.dispatch[second] = disp2;
        out.count += 1;
        // drop the empty ones (the original's swap with the last entry)
        if disp2.wave_count[1] <= 0 || disp2.wave_count[2] <= 0 {
            out.count -= 1;
            out.dispatch[second] = out.dispatch[out.count];
        }
        if disp.wave_count[1] <= 0 || disp.wave_count[2] <= 0 {
            out.count -= 1;
            out.dispatch[first] = out.dispatch[out.count];
        }
    }
    // the shader takes the offsets in pixels
    for d in &mut out.dispatch[..out.count] {
        d.wave_offset[0] *= wave;
        d.wave_offset[1] *= wave;
    }
    out
}

/// `AURORA_CONTACT_SHADOWS`: the setting forced for a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Override {
    None,
    Off,
    On,
    /// Off and on by turns, one second each (on in odd seconds).
    Alternate,
    /// On, with the depth prepass alone as caster.
    Prepass,
    /// On, the occluders taken as Bend's shell of one surface thickness
    /// (before issue 988).
    Shell,
}

impl Override {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        match v.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("0" | "off") => Override::Off,
            Some("1" | "on") => Override::On,
            Some("alt") => Override::Alternate,
            Some("prepass") => Override::Prepass,
            Some("shell") => Override::Shell,
            _ => Override::None,
        }
    }

    pub(crate) fn from_env() -> Self {
        static MODE: std::sync::OnceLock<Override> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Override::parse(std::env::var("AURORA_CONTACT_SHADOWS").ok().as_deref()))
    }

    /// Whether the targets are kept for the setting `on`.
    pub(crate) fn needed(self, on: bool) -> bool {
        match self {
            Override::None => on,
            Override::Off => false,
            Override::On | Override::Alternate | Override::Prepass | Override::Shell => true,
        }
    }

    /// The deepest an occluder is taken to be behind its visible face,
    /// metres ([`OCCLUDER_DEPTH`], none with `shell`).
    pub(crate) fn occluder_depth(self) -> f32 {
        if self == Override::Shell { 0.0 } else { OCCLUDER_DEPTH }
    }

    /// Whether the blended faces and the impostor cards cast too.
    pub(crate) fn all_casters(self) -> bool {
        self != Override::Prepass
    }

    /// Whether the frame drawn `secs` seconds into the session has them.
    pub(crate) fn on_now(self, on: bool, secs: u64) -> bool {
        match self {
            Override::Alternate => secs % 2 == 1,
            _ => self.needed(on),
        }
    }
}

/// The window's shader, without one of Bend's constructs when it is not
/// `Bend` (`variant_source`). `AURORA_CONTACT_VARIANT` chooses one, as a
/// diagnostic of the GPU hangs (device lost) of the AMD RX 9000 cards; with
/// the variable unset, those cards get `NoShared` ([`Variant::for_card`]).
/// A photo's pipeline is `NoShared` too when the window's is, Bend's
/// otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// The shader as it is.
    Bend,
    /// No early exit of an all-sky wavefront through `workgroupUniformLoad`:
    /// every wavefront goes on to the barrier. Same mask.
    NoEarlyOut,
    /// No workgroup memory and no barrier: each thread reads from the
    /// texture what the others would have shared. Same mask, slower.
    NoShared,
    /// 16 samples per pixel instead of 60 (smaller unrolled loops): the
    /// shadows are about four times shorter.
    Short,
    /// No dispatch of the shader at all (the mask stays cleared, then
    /// filtered): no contact shadow.
    Skip,
}

impl Variant {
    pub(crate) fn parse(v: Option<&str>) -> Self {
        match v.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("no-early-out") => Variant::NoEarlyOut,
            Some("no-shared") => Variant::NoShared,
            Some("short") => Variant::Short,
            Some("skip") => Variant::Skip,
            _ => Variant::Bend,
        }
    }

    /// The variant for the card `info` names: `AURORA_CONTACT_VARIANT` when
    /// it is set (`bend` keeps Bend's on an RX 9000, to compare), else
    /// [`Variant::for_card`].
    pub(crate) fn for_adapter(info: &wgpu::AdapterInfo) -> Self {
        let env = std::env::var("AURORA_CONTACT_VARIANT").ok();
        let v = Variant::choose(env.as_deref(), info.vendor, &info.name);
        if env.as_deref().is_some_and(|e| !e.trim().is_empty()) {
            log::info!("contact shadows: diagnostic variant {v:?} (AURORA_CONTACT_VARIANT)");
        } else if v == Variant::NoShared {
            log::info!(
                "contact shadows: without workgroup memory on {} (AMD RX 9000: Bend's shader hangs the card, #2238)",
                info.name
            );
        }
        v
    }

    fn choose(env: Option<&str>, vendor: u32, name: &str) -> Self {
        match env.map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => Variant::parse(Some(e)),
            None => Variant::for_card(vendor, name),
        }
    }

    /// `NoShared` on the AMD RX 9000 cards (RDNA 4), Bend's elsewhere. On
    /// an RX 9070 XT (Windows, AMD's driver 26.10), Bend's shader hung the
    /// card within seconds of the pass running, and so did `Short` and
    /// `NoEarlyOut`; `NoShared` ran for half an hour with a teleport into a
    /// busy region (2026-11-10, #2238). The same mask, about 0.5 ms more per
    /// frame (0.41 -> 0.94 ms at 2560 x 1385 on an RTX 4090): only those
    /// cards pay it. The other AMD cards' GPU losses happened with the
    /// contact shadows off, so they keep Bend's.
    pub(crate) fn for_card(vendor: u32, name: &str) -> Self {
        if vendor == AMD && is_rdna4(name) {
            Variant::NoShared
        } else {
            Variant::Bend
        }
    }
}

/// PCI vendor id of AMD (wgpu::AdapterInfo::vendor).
const AMD: u32 = 0x1002;

/// Whether an AMD card's name is one of the RDNA 4 family: the RX 9000
/// series ("AMD Radeon RX 9070 XT", "RX 9060"), the Radeon AI PRO R9000
/// ones ("AMD Radeon AI PRO R9700"), and any that Mesa names with its GFX12
/// target ("(RADV GFX1201)"). The older R9 cards ("R9 290") are not.
fn is_rdna4(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let series = |prefix: &str| {
        name.match_indices(prefix).any(|(at, _)| {
            let digits = &name.as_bytes()[at + prefix.len()..];
            digits.len() >= 3 && digits[..3].iter().all(u8::is_ascii_digit) && digits.get(3).is_none_or(|c| !c.is_ascii_digit())
        })
    };
    name.contains("GFX12") || series("RX 9") || series("PRO R9")
}

/// Bend's shader `src` (line feeds only) without its workgroup memory and
/// its barrier: each thread recomputes from the depth texture what the
/// others would have shared (contact_shadows_no_shared.wgsl). Works on the
/// window's shader and on a photo's ([`shader_source`]), whatever its
/// samples. Panics when a construct is not found, so a change to the
/// shader cannot leave the rewrite silently undone (the tests build it).
fn without_shared(mut src: String) -> String {
    cut(&mut src, "var<workgroup> depth_data", "var<workgroup> any_live: atomic<u32>;\n", "");
    cut(
        &mut src,
        "    // ---- early out of a wavefront",
        "    if (skip_pixel) {\n        store_lit(write_xy);\n        return;\n    }\n",
        "    let skip_pixel = sampling_depth[0] >= NEAR_DEPTH || sampling_depth[0] <= FAR_DEPTH;\n    if (skip_pixel) {\n        store_lit(write_xy);\n        return;\n    }\n    let wave = Wave(start_xy, end_xy, xy_delta, x_axis_major, reverse_direction, major_axis_start, ma_light_frac, direction, z_sign);\n",
    );
    let read = "depth_data[";
    assert_eq!(src.matches(read).count(), 5, "contact shadows variant: the shared reads");
    while let Some(at) = src.find(read) {
        let end = at + src[at..].find(']').expect("contact shadows variant: a read's end");
        let index = src[at + read.len()..end].to_owned();
        src.replace_range(at..=end, &format!("stored_depth(wave, {index})"));
    }
    src.push_str(&include_str!("shaders/contact_shadows_no_shared.wgsl").replace("\r\n", "\n"));
    src
}

/// Replaces `src` from the first `from` to the end of the first `to` after
/// it with `with`; panics when either is missing.
fn cut(src: &mut String, from: &str, to: &str, with: &str) {
    let start = src.find(from).unwrap_or_else(|| panic!("contact shadows variant: no `{from}`"));
    let len = src[start..]
        .find(to)
        .unwrap_or_else(|| panic!("contact shadows variant: no `{to}`"))
        + to.len();
    src.replace_range(start..start + len, with);
}

/// The window's shader for `variant`: Bend's as it is, or without one of
/// its constructs. Each rewrite panics when its text is not found, so a
/// change to the shader cannot leave a variant silently equal to Bend's
/// (the tests build every one).
pub(crate) fn variant_source(variant: Variant) -> String {
    let bend = include_str!("shaders/contact_shadows.wgsl");
    let lf = || bend.replace("\r\n", "\n");
    match variant {
        Variant::Bend | Variant::Skip => bend.to_owned(),
        Variant::Short => shader_source(16, 1),
        Variant::NoEarlyOut => {
            let mut src = lf();
            // (every wavefront reads as far as a near pixel looks)
            cut(
                &mut src,
                "    let live = workgroupUniformLoad(&any_live);\n",
                "    }\n",
                "    let live = 3u;\n",
            );
            src
        }
        Variant::NoShared => without_shared(lf()),
    }
}

/// A photo's shader for `count` samples ([`shader_source`]), without
/// workgroup memory when the window's is `NoShared`: an RX 9000 hangs on
/// Bend's whatever its samples.
pub(crate) fn photo_source(variant: Variant, count: i32, hard: i32) -> String {
    let source = shader_source(count, hard);
    if variant == Variant::NoShared {
        without_shared(source.replace("\r\n", "\n"))
    } else {
        source
    }
}

/// Must match `Params` in contact_shadows.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParamsU {
    light: [f32; 4],
    wave_offset: [i32; 4],
    tuning: [f32; 4],
    lens: [f32; 4],
    caster: [f32; 4],
}

/// The shader's `lens` for an image of `size` pixels drawn through `proj`
/// (off its centre for a tiled photo, jittered under TAA): what a pixel is
/// of the view's width and height a metre away, and the pixel the camera
/// looks along (contact_shadows.wgsl `plane_normal`).
pub(crate) fn lens(proj: Mat4, size: (u32, u32)) -> [f32; 4] {
    let (w, h) = (size.0 as f32, size.1 as f32);
    [
        2.0 / (w * proj.x_axis.x),
        2.0 / (h * proj.y_axis.y),
        0.5 * w * (1.0 - proj.z_axis.x),
        0.5 * h * (1.0 + proj.z_axis.y),
    ]
}

/// The light of the frame as Bend takes it: the direction towards it (w =
/// 0) through the view-projection the depth prepass was drawn with.
pub(crate) fn light_projection(view_proj: Mat4, towards_light: Vec3) -> [f32; 4] {
    (view_proj * towards_light.normalize_or(Vec3::Z).extend(0.0)).to_array()
}

/// The view the contact shadows of a frame are for.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// The projection the depth prepass was drawn with.
    pub proj: Mat4,
    /// How many times taller the image is than the viewfinder's view of it
    /// ([`samples`]).
    pub scale: f32,
    /// The sun is ray-traced: its shadow is exact down to what casts it, and
    /// a guess at a caster's depth would only smudge its edge. The casters are
    /// then Bend's shell.
    pub traced: bool,
}

/// The pipeline and the constants of the dispatches, made once.
pub(crate) struct ContactShadows {
    /// Bend's 60 samples: the window's.
    pipeline: wgpu::ComputePipeline,
    /// A photo's, for its samples ([`shader_source`]), made with its first
    /// frame and kept for the next photo of the same scale.
    photo: Option<Photo>,
    /// This frame's samples: those of `photo` when it is not Bend's.
    samples: (i32, i32),
    pipeline_layout: wgpu::PipelineLayout,
    /// The whole mask lit, for `Variant::Skip` only; the wavefronts write
    /// every other pixel but the light's, which `clear_light` writes.
    clear: wgpu::ComputePipeline,
    clear_light: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    /// Bytes between the constants of two dispatches.
    stride: u64,
    /// This frame's dispatches (`write`, then `encode`).
    list: DispatchList,
    filter: Filter,
    /// The window's shader ([`Variant::for_adapter`]); `Skip` dispatches no
    /// wavefront, `NoShared` makes the photo's without workgroup memory too.
    variant: Variant,
}

/// The pipelines of a photo of one scale.
struct Photo {
    samples: (i32, i32),
    march: wgpu::ComputePipeline,
    spread: Vec<wgpu::ComputePipeline>,
}

/// The softening of the mask before the shading reads it
/// (shaders/contact_shadows_filter.wgsl).
struct Filter {
    soft: wgpu::ComputePipeline,
    /// The window's second pass, whose edges widen with the distance to the
    /// caster; a photo has its own ([`Filter::spread`]).
    spread: Vec<wgpu::ComputePipeline>,
    copy: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    module: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
}

impl Filter {
    /// `skip_lit`: a tile with no shadow under it is written lit without
    /// the filter's taps (`SKIP_LIT`, contact_shadows_filter.wgsl); off for
    /// the AMD RX 9000 cards ([`Variant::NoShared`]), which keep the filter
    /// without an atomic in workgroup memory, like their pass.
    fn new(device: &wgpu::Device, skip_lit: bool) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("contact shadows filter"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/contact_shadows_filter.wgsl").into()),
        });
        let texture = |binding: u32, sample_type: wgpu::TextureSampleType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("contact shadows filter"),
            entries: &[
                texture(0, wgpu::TextureSampleType::Depth),
                texture(1, wgpu::TextureSampleType::Float { filterable: false }),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: RESULT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("contact shadows filter"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |entry, constants: &[(&str, f64)]| Self::pipeline(device, &pl, &module, entry, constants);
        Filter {
            soft: make("main", &[("SKIP_LIT", f64::from(skip_lit))]),
            spread: Self::spread(device, &pl, &module, samples(1.0).0),
            copy: make("copy", &[]),
            layout,
            module,
            pipeline_layout: pl,
        }
    }

    fn pipeline(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        entry: &'static str,
        constants: &[(&str, f64)],
    ) -> wgpu::ComputePipeline {
        device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("contact shadows filter"),
            layout: Some(layout),
            module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            cache: None,
        })
    }

    /// The second pass for a march of `count` samples ([`spread_lengths`]).
    fn spread(device: &wgpu::Device, layout: &wgpu::PipelineLayout, module: &wgpu::ShaderModule, count: i32) -> Vec<wgpu::ComputePipeline> {
        spread_lengths(count)
            .into_iter()
            .map(|length| Self::pipeline(device, layout, module, "spread", &[("LENGTH", f64::from(length))]))
            .collect()
    }
}

/// `AURORA_CONTACT_SOFT=0`: the mask reaches the shading as the pass wrote
/// it, hard pixel steps, for a comparison.
fn soft_from_env() -> bool {
    static SOFT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SOFT.get_or_init(|| std::env::var("AURORA_CONTACT_SOFT").map_or(true, |v| v.trim() != "0"))
}

/// The mask of one window size, the depth it may read instead of the
/// prepass, and their bind groups.
pub(crate) struct Targets {
    size: (u32, u32),
    /// Reading the depth prepass.
    group: wgpu::BindGroup,
    /// Reading `depth`: the prepass with the blended faces and the cards.
    group_more: wgpu::BindGroup,
    /// The filter's, reading the same depths: from the pass's mask to the
    /// second one, then back.
    filter_group: [wgpu::BindGroup; 2],
    filter_group_more: [wgpu::BindGroup; 2],
    depth_texture: wgpu::Texture,
    depth: wgpu::TextureView,
    /// The shadow in `.r`, 0 lit, 1 in contact shadow, softened, and the
    /// march's guesses in `.ba` (`caster_guess`, contact_shadows.wgsl); read by
    /// the shading. The pass writes it, the filter takes it to `between` and
    /// back.
    pub result: wgpu::TextureView,
    /// The mask after the filter's first pass (its test).
    #[cfg(test)]
    between: wgpu::TextureView,
}

const RESULT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Targets {
    /// The copy of the prepass the other casters are drawn into.
    pub(crate) fn depth_texture(&self) -> &wgpu::Texture {
        &self.depth_texture
    }

    pub(crate) fn depth_view(&self) -> &wgpu::TextureView {
        &self.depth
    }
}

impl ContactShadows {
    /// The pass for the card `info` names ([`Variant::for_adapter`]).
    pub(crate) fn new(device: &wgpu::Device, info: &wgpu::AdapterInfo) -> Self {
        Self::with_variant(device, Variant::for_adapter(info))
    }

    /// [`Self::new`] with the window's shader of `variant`.
    pub(crate) fn with_variant(device: &wgpu::Device, variant: Variant) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("contact shadows"),
            source: wgpu::ShaderSource::Wgsl(variant_source(variant).into()),
        });
        let stride = std::mem::size_of::<ParamsU>().next_multiple_of(device.limits().min_uniform_buffer_offset_alignment as usize) as u64;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("contact shadows"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<ParamsU>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: RESULT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("contact shadows"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |entry: &'static str| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some("contact shadows"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (pipeline, clear, clear_light) = (make("main"), make("clear"), make("clear_light"));
        let filter = Filter::new(device, variant != Variant::NoShared);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("contact shadows params"),
            size: stride * 8,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        ContactShadows {
            pipeline,
            photo: None,
            samples: samples(1.0),
            pipeline_layout: pl,
            clear,
            clear_light,
            layout,
            buffer,
            stride,
            list: DispatchList::default(),
            filter,
            variant,
        }
    }

    /// Choose the pipeline of an image `scale` times taller than the
    /// viewfinder's view of it ([`samples`]), making a photo's the first
    /// time its samples are asked (once per photo size: a few milliseconds
    /// on the photo's first frame, never in the window's).
    fn prepare(&mut self, device: &wgpu::Device, scale: f32) {
        self.samples = samples(scale);
        if self.samples == samples(1.0) || self.photo.as_ref().is_some_and(|p| p.samples == self.samples) {
            return;
        }
        let (count, hard) = self.samples;
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("contact shadows (photo)"),
            source: wgpu::ShaderSource::Wgsl(photo_source(self.variant, count, hard).into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("contact shadows (photo)"),
            layout: Some(&self.pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        log::info!("contact shadows: {count} samples per pixel for the photo");
        self.photo = Some(Photo {
            samples: self.samples,
            march: pipeline,
            spread: Filter::spread(device, &self.filter.pipeline_layout, &self.filter.module, count),
        });
    }

    /// The mask for a window of `width` x `height` reading `depth` (the
    /// single-sample depth prepass).
    pub(crate) fn targets(
        &self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        depth_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Targets {
        let size = (width.max(1), height.max(1));
        let mask = |label: &str| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: RESULT_FORMAT,
                    // copied in and out by the variants' test only
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        // the pass writes `result`, the filter goes to `between` and back
        let (between, result) = (mask("contact shadows filter"), mask("contact shadows"));
        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("contact shadows depth"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: depth_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let own_depth = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let group = |depth: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("contact shadows"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<ParamsU>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&result),
                    },
                ],
            })
        };
        let filter_group = |depth: &wgpu::TextureView, from: &wgpu::TextureView, to: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("contact shadows filter"),
                layout: &self.filter.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(from),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(to),
                    },
                ],
            })
        };
        let there_and_back = |depth: &wgpu::TextureView| [filter_group(depth, &result, &between), filter_group(depth, &between, &result)];
        Targets {
            size,
            group: group(depth),
            group_more: group(&own_depth),
            filter_group: there_and_back(depth),
            filter_group_more: there_and_back(&own_depth),
            depth_texture,
            depth: own_depth,
            result,
            #[cfg(test)]
            between,
        }
    }

    /// The dispatches and their constants for a light at `light` (clip
    /// position, [`light_projection`]) seen through `view` (its pipeline,
    /// [`Self::prepare`]), before the encoder runs.
    pub(crate) fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, t: &Targets, light: [f32; 4], view: View) {
        let proj = view.proj;
        self.prepare(device, view.scale);
        // an infinite reversed projection keeps its near plane there
        // (centred or not: tiled photos)
        let near = proj.w_axis.z;
        let (w, h) = (t.size.0 as i32, t.size.1 as i32);
        self.list = build_dispatch_list(light, [w, h], [0, 0], [w, h], WAVE_SIZE);
        let occluder = if view.traced {
            0.0
        } else {
            occluder_units(Override::from_env().occluder_depth(), near)
        };
        let lens = lens(proj, t.size);
        let mut bytes = vec![0u8; (self.stride as usize) * self.list.count];
        for (i, d) in self.list.dispatches().iter().enumerate() {
            let u = ParamsU {
                light: self.list.light,
                // z: what `AURORA_RT_AB` takes out, 1 for the surfaces turned
                // from the light shadowed as they were (`turned`), 2 for
                // the faces of a pixel's own rounding casting on it
                // (`beside`), 4 for a caster told lit from the march's own
                // samples (`march`)
                wave_offset: [
                    d.wave_offset[0],
                    d.wave_offset[1],
                    i32::from(crate::rt_shadows::ab_turned_off())
                        | i32::from(crate::rt_shadows::ab_beside_off()) << 1
                        | i32::from(crate::rt_shadows::ab_march_off()) << 2,
                    0,
                ],
                tuning: [SURFACE_THICKNESS, BILINEAR_THRESHOLD, SHADOW_CONTRAST, occluder],
                lens,
                caster: [caster_width(lens[1]), 0.0, 0.0, 0.0],
            };
            let at = i * self.stride as usize;
            bytes[at..at + std::mem::size_of::<ParamsU>()].copy_from_slice(bytemuck::bytes_of(&u));
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.buffer, 0, &bytes);
        }
    }

    /// The dispatches of `write`, after the depth prepass (`more`: after
    /// the blended faces and the cards were drawn into `depth`). No barrier is
    /// needed between them: each writes its own pixels, the sky lit (0).
    /// The pixel under the light's point, which no wavefront writes, is set
    /// lit first, so every pixel of the target is written each frame without
    /// emptying it. Then the filter softens the mask, over the same depth.
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, t: &Targets, more: bool) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("contact shadows"),
            timestamp_writes: None,
        });
        self.march(&mut pass, t, more);
        self.soften(&mut pass, t, more);
    }

    /// The pipelines of this frame's photo, None for the window's.
    fn photo(&self) -> Option<&Photo> {
        self.photo.as_ref().filter(|p| p.samples == self.samples)
    }

    fn march(&self, pass: &mut wgpu::ComputePass<'_>, t: &Targets, more: bool) {
        let group = if more { &t.group_more } else { &t.group };
        pass.set_bind_group(0, group, &[0]);
        if self.variant == Variant::Skip {
            pass.set_pipeline(&self.clear);
            pass.dispatch_workgroups(t.size.0.div_ceil(8), t.size.1.div_ceil(8), 1);
        } else {
            pass.set_pipeline(&self.clear_light);
            pass.dispatch_workgroups(1, 1, 1);
        }
        pass.set_pipeline(self.photo().map_or(&self.pipeline, |p| &p.march));
        let list = if self.variant == Variant::Skip {
            &[][..]
        } else {
            self.list.dispatches()
        };
        for (i, d) in list.iter().enumerate() {
            pass.set_bind_group(0, group, &[(i as u64 * self.stride) as u32]);
            pass.dispatch_workgroups(d.wave_count[0] as u32, d.wave_count[1] as u32, d.wave_count[2] as u32);
        }
    }

    /// The filter's passes, from the mask to the other one and back.
    fn soften(&self, pass: &mut wgpu::ComputePass<'_>, t: &Targets, more: bool) {
        let groups = if more { &t.filter_group_more } else { &t.filter_group };
        let copy = [&self.filter.copy, &self.filter.copy];
        let spread = self.photo().map_or(&self.filter.spread, |p| &p.spread);
        let passes: Vec<&wgpu::ComputePipeline> = if soft_from_env() {
            std::iter::once(&self.filter.soft).chain(spread).collect()
        } else {
            copy.to_vec()
        };
        for (i, pipeline) in passes.into_iter().enumerate() {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &groups[i & 1], &[]);
            pass.dispatch_workgroups(t.size.0.div_ceil(8), t.size.1.div_ceil(8), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel each thread of each wavefront writes, as the shader finds
    /// it (`ComputeWavefrontExtents`, contact_shadows.wgsl): a CPU copy of
    /// its first lines.
    fn written_pixels(list: &DispatchList, wave: i32, mut each: impl FnMut(i32, i32)) {
        let light = list.light;
        let light_xy = [light[0].floor() + 0.5, light[1].floor() + 0.5];
        let frac = [light[0] - light_xy[0], light[1] - light_xy[1]];
        let reverse = light[3] > 0.0;
        for d in list.dispatches() {
            for gz in 0..d.wave_count[2] {
                for gy in 0..d.wave_count[1] {
                    for gx in 0..d.wave_count[0] {
                        let mut xy = [gy * wave + d.wave_offset[0], gz * wave + d.wave_offset[1]];
                        let sign = [xy[0].signum(), xy[1].signum()];
                        let horizontal = (xy[0] + sign[1]).abs() < (xy[1] - sign[0]).abs();
                        let axis = if horizontal { [sign[1], 0] } else { [0, -sign[0]] };
                        xy = [axis[0] * gx + xy[0], axis[1] * gx + xy[1]];
                        let f = [xy[0] as f32, xy[1] as f32];
                        let x_major = f[0].abs() > f[1].abs();
                        let major = if x_major { f[0] } else { f[1] };
                        let (start_m, end_m) = (major.abs(), major.abs() - wave as f32);
                        let mut ma = if x_major { frac[0] } else { frac[1] };
                        if major > 0.0 {
                            ma = -ma;
                        }
                        let mut start = [f[0] + light_xy[0], f[1] + light_xy[1]];
                        let t = (end_m + ma) / (start_m + ma);
                        let mut end = [light[0] + (start[0] - light[0]) * t, light[1] + (start[1] - light[1]) * t];
                        if light[0].abs() > FAR_LIGHT || light[1].abs() > FAR_LIGHT {
                            start = [
                                (xy[0] + light[0].floor() as i32) as f32 + 0.5,
                                (xy[1] + light[1].floor() as i32) as f32 + 0.5,
                            ];
                            let per_wave = wave as f32 / (start_m + ma);
                            end = [start[0] - (f[0] - frac[0]) * per_wave, start[1] - (f[1] - frac[1]) * per_wave];
                        }
                        for tid in 0..wave {
                            let step = (tid ^ if reverse { 0 } else { wave - 1 }) as f32;
                            let p = [
                                start[0] + (end[0] - start[0]) * step / wave as f32,
                                start[1] + (end[1] - start[1]) * step / wave as f32,
                            ];
                            each(p[0].floor() as i32, p[1].floor() as i32);
                        }
                    }
                }
            }
        }
    }

    /// FAR_LIGHT of contact_shadows.wgsl: beyond it, in pixels, a light's
    /// point no longer goes through Bend's lerp.
    const FAR_LIGHT: f32 = 1_048_576.0;

    /// The clip height of the direction straight up through a level view of
    /// 60° (cot 30°): the sun overhead as mouselook starts.
    const STRAIGHT_UP: f32 = 1.732_050_8;

    fn coverage(light: [f32; 4], w: i32, h: i32) -> (usize, DispatchList) {
        let list = build_dispatch_list(light, [w, h], [0, 0], [w, h], WAVE_SIZE);
        let mut seen = vec![false; (w * h) as usize];
        written_pixels(&list, WAVE_SIZE, |x, y| {
            if x >= 0 && y >= 0 && x < w && y < h {
                seen[(y * w + x) as usize] = true;
            }
        });
        // the pixel under the light's point is left out (it stays lit)
        let at = (list.light[0].floor() as i32, list.light[1].floor() as i32);
        let missed = (0..w * h).filter(|&i| !seen[i as usize] && (i % w, i / w) != at).count();
        (missed, list)
    }

    /// Every pixel of the screen gets a value, wherever the light falls:
    /// off screen on each side, on screen, behind the camera (but the one
    /// under the light's point, cleared to lit).
    #[test]
    fn the_dispatches_cover_every_pixel() {
        let (w, h) = (640, 360);
        for light in [
            // directional lights well off screen (w = 0 as for the sun)
            [0.3, 0.8, 0.1, 0.0],
            [-2.0, 0.1, 0.1, 0.0],
            [0.0, -3.0, 0.1, 0.0],
            // on screen, in front of the camera and behind it
            [0.2, -0.3, 0.5, 1.0],
            [-0.6, 0.4, 0.5, -1.0],
            [0.0, 0.0, 0.5, 1.0],
        ] {
            let (missed, list) = coverage(light, w, h);
            assert_eq!(missed, 0, "light {light:?}: {} dispatches", list.count);
            assert!((1..=8).contains(&list.count), "{}", list.count);
        }
    }

    /// The sun overhead for a camera that looks level (mouselook as it
    /// starts): its point is as far off screen as it gets, further than
    /// f32 holds half a pixel in a window more than some 1240 pixels high.
    /// Every pixel is still written; an unwritten one keeps an earlier
    /// frame's shadow (the target is never emptied).
    #[test]
    fn a_light_far_off_screen_covers_every_pixel_of_a_tall_window() {
        assert!(
            include_str!("shaders/contact_shadows.wgsl").contains("const FAR_LIGHT: f32 = 1048576.0;"),
            "FAR_LIGHT of the shader and of these tests"
        );
        for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2048), (3840, 2160), (5120, 2880)] {
            // the last ones on either side of FAR_LIGHT in the windows 2048 high
            for light_w in [
                0.0, -0.0, 1e-7, -1e-7, 1e-5, -1e-5, 1e-4, -1e-4, 1e-3, -1e-3, 1.6e-3, 1.7e-3, -1.7e-3, 1e-2,
            ] {
                let (missed, list) = coverage([0.0, STRAIGHT_UP, 0.0, light_w], w, h);
                assert_eq!(missed, 0, "{w}x{h}, w {light_w}: the light at {:?}", list.light);
            }
        }
    }

    /// The light's point on screen and its side of the camera: Bend's, but
    /// for a light exactly at right angles to the view.
    #[test]
    fn the_light_lands_on_its_pixel() {
        let list = build_dispatch_list([0.5, 0.5, 0.25, 1.0], [800, 600], [0, 0], [800, 600], WAVE_SIZE);
        assert_eq!(list.light, [600.0, 150.0, 0.25, 1.0]);
        let behind = build_dispatch_list([0.5, 0.5, 0.25, -1.0], [800, 600], [0, 0], [800, 600], WAVE_SIZE);
        assert_eq!(behind.light[3], -1.0);
        // a direction at right angles to the view (w = 0): far off along its
        // axis, depth 0, and in front of the camera like the point it is
        // given (Bend says behind, and marches away from the light)
        for w in [0.0, -0.0] {
            let sun = build_dispatch_list([1.0, 0.0, 0.0, w], [800, 600], [0, 0], [800, 600], WAVE_SIZE);
            assert!(sun.light[0] > 1e6 && sun.light[2] == 0.0 && sun.light[3] == 1.0, "{:?}", sun.light);
        }
        // either side of it, the point and its side agree as well
        let ahead = build_dispatch_list([1.0, 0.0, 0.0, 1e-7], [800, 600], [0, 0], [800, 600], WAVE_SIZE);
        assert!(ahead.light[0] > 1e6 && ahead.light[3] == 1.0);
        let behind = build_dispatch_list([1.0, 0.0, 0.0, -1e-7], [800, 600], [0, 0], [800, 600], WAVE_SIZE);
        assert!(behind.light[0] < -1e6 && behind.light[3] == -1.0);
    }

    /// The sun in front of the camera lands where a far point along it
    /// projects; one behind the camera gives a negative w.
    #[test]
    fn light_projection_follows_the_view() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::X, Vec3::Z);
        let vp = proj * view;
        let dir = Vec3::new(1.0, 0.2, 0.3);
        let ahead = light_projection(vp, dir);
        assert!(ahead[3] > 0.0);
        // a point far along the direction lands on the same spot of the screen
        let far = vp * (dir.normalize() * 1e5).extend(1.0);
        assert!((ahead[0] / ahead[3] - far.x / far.w).abs() < 1e-3);
        assert!((ahead[1] / ahead[3] - far.y / far.w).abs() < 1e-3);
        let behind = light_projection(vp, Vec3::new(-1.0, 0.0, 0.5));
        assert!(behind[3] < 0.0);
    }

    /// The occluders' depth in the shader's units: `tuning.w` times the
    /// pixel's reversed depth is that many metres over one surface
    /// thickness at the pixel's distance (issue 988).
    #[test]
    fn occluder_depth_is_metres_over_the_surface_thickness() {
        let near = 0.1;
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, near);
        let w = occluder_units(OCCLUDER_DEPTH, proj.w_axis.z);
        for z in [1.0f32, 3.0, 10.0, 40.0] {
            let clip = proj * glam::Vec4::new(0.0, 0.0, -z, 1.0);
            let units = w * clip.z / clip.w;
            let expected = OCCLUDER_DEPTH / (SURFACE_THICKNESS * z);
            assert!(
                (units - expected).abs() < expected * 1e-3,
                "{z} m: {units} units, {expected} expected"
            );
        }
        // 12 cm is 24 shells at 1 m, less than one past 24 m (the shader
        // keeps one there)
        assert!((w * near / 1.0 - 24.0).abs() < 1e-3);
        assert!(w * near / 25.0 < 1.0);
        assert_eq!(occluder_units(Override::Shell.occluder_depth(), near), 0.0);
        assert_eq!(occluder_units(OCCLUDER_DEPTH, 0.0), 0.0);
        assert_eq!(Override::None.occluder_depth(), OCCLUDER_DEPTH);
    }

    #[test]
    fn override_keeps_the_mask_and_alternates_every_second() {
        assert_eq!(Override::parse(None), Override::None);
        assert_eq!(Override::parse(Some(" ALT ")), Override::Alternate);
        assert_eq!(Override::parse(Some("0")), Override::Off);
        assert_eq!(Override::parse(Some("1")), Override::On);
        assert_eq!(Override::parse(Some("maybe")), Override::None);
        assert_eq!(Override::parse(Some("prepass")), Override::Prepass);
        assert_eq!(Override::parse(Some("shell")), Override::Shell);
        assert!(Override::Shell.needed(false) && Override::Shell.all_casters());
        assert!(Override::Prepass.needed(false) && !Override::Prepass.all_casters());
        assert!(Override::None.all_casters() && Override::Alternate.all_casters());
        assert!(Override::None.needed(true) && !Override::None.needed(false));
        assert!(!Override::Off.needed(true) && Override::On.needed(false));
        assert!(Override::Alternate.needed(false));
        let alt: Vec<bool> = (0..4).map(|s| Override::Alternate.on_now(false, s)).collect();
        assert_eq!(alt, [false, true, false, true]);
        assert!((0..4).all(|s| Override::None.on_now(true, s)));
    }

    #[test]
    fn a_photo_keeps_the_shadows_length_in_the_image() {
        // the window: Bend's 60 samples, 4 hard
        assert_eq!(samples(1.0), (60, 4));
        // never shorter than the window's, whatever comes in
        assert_eq!(samples(0.5), (60, 4));
        assert_eq!(samples(f32::NAN), (60, 4));
        // an 8K photo of a 1080p viewfinder, 4 times taller
        assert_eq!(samples(4.0), (240, 16));
        assert_eq!(samples(3.2), (192, 13));
        // up to the workgroup memory the shader has
        assert_eq!(samples(8.0), (480, 32));
        assert_eq!(samples(20.0), (MAX_SAMPLE_COUNT, 32));
        // the tiles' guard band covers the samples and the filter: the rays at
        // their longest, the bilinear read, the filter's 2 pixels, then what
        // its second pass spreads (7 pixels for a march of 60; three passes at
        // this scale, for marches of 60, 120 and 240)
        assert_eq!(tile_reach(true, 1.0), 300 + 1 + 2 + 7);
        assert_eq!(tile_reach(true, 4.0), 1200 + 1 + 2 + 49);
    }

    #[test]
    fn a_photos_shader_rewrites_bends_constants() {
        let bend = include_str!("shaders/contact_shadows.wgsl");
        assert!(bend.contains(&format!("const WAVE_SIZE: i32 = {WAVE_SIZE};")));
        // the window keeps Bend's shader as it is
        assert_eq!(shader_source(60, 4), bend);
        let photo = shader_source(240, 16);
        for line in [
            "const SAMPLE_COUNT: i32 = 240;",
            "const HARD_SHADOW_SAMPLES: i32 = 16;",
            "const FADE_OUT_SAMPLES: i32 = 48;",
            "const READ_COUNT: i32 = 5;",
            "const READ_MOST: i32 = 20;",
        ] {
            assert!(photo.contains(line), "{line}");
        }
        assert!(bend.contains(&format!("const STRETCH_MOST: i32 = {STRETCH_MOST};")));
        // the furthest sample a thread reads is in the memory the wavefront
        // shares
        for count in [60, 16, 240, MAX_SAMPLE_COUNT] {
            let furthest = WAVE_SIZE + STRETCH_MOST * (count - 1) + 2;
            assert!(4 * WAVE_SIZE * (STRETCH_MOST * count / WAVE_SIZE + 2) <= 16_000, "{count}");
            assert!(furthest < WAVE_SIZE * (STRETCH_MOST * count / WAVE_SIZE + 2), "{count}");
        }
        for line in [
            "const SAMPLE_COUNT: i32 = 60;",
            "const READ_COUNT: i32 = 2;",
            "const READ_MOST: i32 = 6;",
        ] {
            assert!(!photo.contains(line), "{line}");
        }
    }

    /// The filter's second pass ends in the mask the shading reads: after the
    /// first one, an odd number of passes, the last for the whole march.
    #[test]
    fn the_edges_spread_in_an_odd_number_of_passes() {
        for count in 60..=MAX_SAMPLE_COUNT {
            let lengths = spread_lengths(count);
            assert_eq!(lengths.len() % 2, 1, "{count}");
            assert_eq!(lengths.last(), Some(&(count as f32)));
            assert!(lengths.windows(2).all(|p| p[1] == 2.0 * p[0]), "{count}: {lengths:?}");
            // no first pass so wide that its five taps show (3.5 pixels
            // apart for a march of 60)
            assert!(lengths[0] <= 90.0, "{count}: {lengths:?}");
        }
        assert_eq!(spread_lengths(60), [60.0]);
        let filter = include_str!("shaders/contact_shadows_filter.wgsl");
        assert!(filter.contains(&format!("const SPREAD_MOST: f32 = {SPREAD_MOST:.1};")));
        assert!(filter.contains(&format!("override LENGTH: f32 = {SAMPLE_COUNT:.1};")));
    }

    /// A caster's pixels along the ray give its depth in the units the shader
    /// compares: [`DEPTH_FOR_WIDTH`] times its width in metres, at any
    /// distance.
    #[test]
    fn a_casters_width_gives_its_depth() {
        let (near, size) = (0.1, (1600u32, 900u32));
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, near);
        let pixel = lens(proj, size)[1];
        let width = 0.05;
        for z in [0.5f32, 2.0, 8.0] {
            let pixels = width / (pixel * z);
            let units = pixels * caster_width(pixel);
            let expected = DEPTH_FOR_WIDTH * width / (SURFACE_THICKNESS * z);
            assert!((units - expected).abs() < expected * 1e-3, "{z} m: {units}, {expected} expected");
        }
        // (an image upside down, no image)
        assert_eq!(caster_width(-pixel), caster_width(pixel));
        assert_eq!(caster_width(f32::INFINITY), 0.0);
    }

    #[test]
    fn the_diagnostic_variant_comes_from_its_name() {
        assert_eq!(Variant::parse(None), Variant::Bend);
        assert_eq!(Variant::parse(Some("")), Variant::Bend);
        assert_eq!(Variant::parse(Some("bend")), Variant::Bend);
        assert_eq!(Variant::parse(Some("whatever")), Variant::Bend);
        assert_eq!(Variant::parse(Some("no-early-out")), Variant::NoEarlyOut);
        assert_eq!(Variant::parse(Some(" No-Shared ")), Variant::NoShared);
        assert_eq!(Variant::parse(Some("short")), Variant::Short);
        assert_eq!(Variant::parse(Some("SKIP")), Variant::Skip);
    }

    #[test]
    fn the_rx_9000_cards_get_the_shader_without_workgroup_memory() {
        for name in [
            "AMD Radeon RX 9070 XT",
            "AMD Radeon RX 9070",
            "AMD Radeon RX 9070 GRE",
            "AMD Radeon RX 9060 XT",
            "AMD Radeon AI PRO R9700",
            "AMD Radeon RX 9070 XT (RADV GFX1201)",
            "AMD Radeon Graphics (RADV GFX1200)",
        ] {
            assert_eq!(Variant::for_card(AMD, name), Variant::NoShared, "{name}");
        }
        for name in [
            "AMD Radeon RX 7900 XTX",
            "AMD Radeon RX 6600",
            "AMD Radeon RX 5600 XT",
            "AMD Radeon RX 590",
            "AMD Radeon R9 290",
            "AMD Radeon(TM) Graphics",
            "AMD Radeon RX 7600 XT (RADV NAVI33)",
        ] {
            assert_eq!(Variant::for_card(AMD, name), Variant::Bend, "{name}");
        }
        // the name alone is not enough: another vendor keeps Bend's
        assert_eq!(Variant::for_card(0x10DE, "NVIDIA GeForce RTX 4090"), Variant::Bend);
        assert_eq!(Variant::for_card(0x10DE, "RX 9070 XT"), Variant::Bend);
    }

    #[test]
    fn the_variable_wins_over_the_card() {
        let rx = "AMD Radeon RX 9070 XT";
        assert_eq!(Variant::choose(None, AMD, rx), Variant::NoShared);
        assert_eq!(Variant::choose(Some("  "), AMD, rx), Variant::NoShared);
        assert_eq!(Variant::choose(Some("bend"), AMD, rx), Variant::Bend);
        assert_eq!(Variant::choose(Some("skip"), AMD, rx), Variant::Skip);
        assert_eq!(Variant::choose(None, 0x10DE, "NVIDIA GeForce RTX 4090"), Variant::Bend);
        assert_eq!(
            Variant::choose(Some("no-shared"), 0x10DE, "NVIDIA GeForce RTX 4090"),
            Variant::NoShared
        );
    }

    #[test]
    fn a_photo_follows_the_window_without_workgroup_memory() {
        let (count, hard) = samples(4.0);
        assert_eq!(photo_source(Variant::Bend, count, hard), shader_source(count, hard));
        assert_eq!(photo_source(Variant::NoEarlyOut, count, hard), shader_source(count, hard));
        let photo = photo_source(Variant::NoShared, count, hard);
        for gone in ["var<workgroup>", "workgroupBarrier", "workgroupUniformLoad", "depth_data"] {
            assert!(!photo.contains(gone), "{gone}");
        }
        assert!(photo.contains(&format!("const SAMPLE_COUNT: i32 = {count};")));
        assert_eq!(photo.matches("stored_depth(wave, sample_index").count(), 5);
    }

    /// Each variant drops what it says and only that (the shaders' own
    /// validity: `contact_shadows_shader_is_valid` in lib.rs).
    #[test]
    fn each_variant_drops_its_construct() {
        let bend = include_str!("shaders/contact_shadows.wgsl");
        assert_eq!(variant_source(Variant::Bend), bend);
        assert_eq!(variant_source(Variant::Skip), bend);
        let no_exit = variant_source(Variant::NoEarlyOut);
        assert!(!no_exit.contains("workgroupUniformLoad") && no_exit.contains("workgroupBarrier()"));
        let no_shared = variant_source(Variant::NoShared);
        for gone in ["var<workgroup>", "workgroupBarrier", "workgroupUniformLoad", "depth_data"] {
            assert!(!no_shared.contains(gone), "{gone}");
        }
        assert_eq!(no_shared.matches("stored_depth(wave, sample_index").count(), 5);
        assert!(variant_source(Variant::Short).contains("const SAMPLE_COUNT: i32 = 16;"));
    }

    /// A device and a reversed depth of its own, for the tests that run the
    /// pass on the GPU.
    struct Rig {
        /// The near plane its depths are read with, metres ([`Rig::closer`]).
        near: f32,
        device: wgpu::Device,
        queue: wgpu::Queue,
        _depth: wgpu::Texture,
        depth_view: wgpu::TextureView,
        w: u32,
        h: u32,
    }

    const RIG_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

    /// The projection the rig's depths are read through: a view 90 degrees
    /// high, its near plane 0.1 m away.
    fn rig_proj(w: u32, h: u32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(std::f32::consts::FRAC_PI_2, w as f32 / h as f32, 0.1)
    }

    impl Rig {
        /// `None` without a GPU. `depth` is the body of a fragment shader
        /// that returns the reversed depth at `pos`: a full-screen triangle
        /// draws it (a depth texture takes no copy).
        fn new(w: u32, h: u32, depth: &str) -> Option<Self> {
            let instance = wgpu::Instance::default();
            let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("test depth"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: RIG_DEPTH,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("test depth"),
                source: wgpu::ShaderSource::Wgsl(
                    format!(
                        "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
                            let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                            return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
                        }}
                        @fragment fn fs(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {{
                            {depth}
                        }}"
                    )
                    .into(),
                ),
            });
            let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some("test depth"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: RIG_DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            });
            let depth_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("test depth"),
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
                pass.set_pipeline(&pipeline);
                pass.draw(0..3, 0..1);
            }
            queue.submit([encoder.finish()]);
            Some(Self {
                near: 0.1,
                device,
                queue,
                _depth: texture,
                depth_view,
                w,
                h,
            })
        }

        /// The same view a tenth of the size: a scene metres away, a pixel
        /// of it centimetres wide, comes to where a contact is looked at (the
        /// march is sure of the last 3 to 6 cm only).
        fn closer(mut self) -> Self {
            self.near *= 0.1;
            self
        }

        fn extent(&self) -> wgpu::Extent3d {
            wgpu::Extent3d {
                width: self.w,
                height: self.h,
                depth_or_array_layers: 1,
            }
        }

        fn write(&self, texture: &wgpu::Texture, pixels: &[u8]) {
            self.queue.write_texture(
                texture.as_image_copy(),
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.w * 4),
                    rows_per_image: Some(self.h),
                },
                self.extent(),
            );
        }

        /// The pixels of `texture`, row by row.
        fn read_all(&self, texture: &wgpu::Texture) -> Vec<u8> {
            let (w, h) = (self.w, self.h);
            let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size((row * h) as u64),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                self.extent(),
            );
            self.queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
            self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let data = buffer.slice(..).get_mapped_range().expect("mapped");
            data.chunks(row as usize)
                .flat_map(|r| r[..(w * 4) as usize].iter().copied())
                .collect()
        }

        /// The pass's mask and the filter's result for `light` (each pixel's
        /// shadow or guess, the greater), the mask
        /// filled with `fill` first (the target is not emptied each frame:
        /// every pixel must be written whatever it held), and the result
        /// checked against the filter's without its skip of the tiles with no
        /// shadow, over the same mask.
        fn run(&self, variant: Variant, scale: f32, light: [f32; 4], fill: u8) -> (Vec<u8>, Vec<u8>) {
            let dark = |all: Vec<u8>| -> Vec<u8> { all.chunks(4).map(|p| p[0].max(p[2]).max(p[3])).collect() };
            let (mask, result) = self.masks(variant, scale, light, fill);
            (dark(mask), dark(result))
        }

        /// [`Self::run`] with every channel of the two masks.
        fn masks(&self, variant: Variant, scale: f32, light: [f32; 4], fill: u8) -> (Vec<u8>, Vec<u8>) {
            let (w, h) = (self.w, self.h);
            let mut cs = ContactShadows::with_variant(&self.device, variant);
            let t = cs.targets(&self.device, &self.depth_view, RIG_DEPTH, w, h);
            let fill = vec![fill; (w * h * 4) as usize];
            self.write(t.result.texture(), &fill);
            let mut proj = rig_proj(w, h);
            proj.w_axis.z = self.near;
            let view = View {
                proj,
                scale,
                traced: false,
            };
            cs.write(&self.device, &self.queue, &t, light, view);
            let pass = |work: &dyn Fn(&mut wgpu::ComputePass<'_>)| {
                let mut encoder = self.device.create_command_encoder(&Default::default());
                work(&mut encoder.begin_compute_pass(&Default::default()));
                self.queue.submit([encoder.finish()]);
            };
            pass(&|p| cs.march(p, &t, false));
            let mask = self.read_all(t.result.texture());
            pass(&|p| cs.soften(p, &t, false));
            let result = self.read_all(t.result.texture());
            // the first pass again over the same mask, without its skip
            let between = self.read_all(t.between.texture());
            self.write(t.result.texture(), &mask);
            let full = Filter::new(&self.device, false);
            pass(&|p| {
                p.set_pipeline(&full.soft);
                p.set_bind_group(0, &t.filter_group[0], &[]);
                p.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
            });
            if cs.photo().is_none() {
                let differ = between
                    .iter()
                    .zip(self.read_all(t.between.texture()))
                    .filter(|(a, b)| **a != *b)
                    .count();
                assert_eq!(differ, 0, "{variant:?}: the filter's skip changed {differ} values");
            }
            (mask, result)
        }
    }

    /// The mask each variant draws over a ground with a box on it, read
    /// back: `no-early-out` and `no-shared` must draw Bend's exactly, or
    /// the tester's answers would compare different work.
    #[test]
    #[ignore = "requires a GPU"]
    fn the_variants_that_keep_the_image_draw_bends_mask() {
        let _gpu = crate::test_gpu::lock();
        let (w, h) = (320u32, 192u32);
        // a ground rising towards the camera, a box nearer, sky along the top
        let Some(rig) = Rig::new(
            w,
            h,
            "let ground = 0.0005 * (pos.y + 96.0);
            let in_box = pos.x >= 120.0 && pos.x < 170.0 && pos.y >= 90.0 && pos.y < 130.0;
            return select(select(ground, ground * 1.02, in_box), 0.0, pos.y < 20.0);",
        ) else {
            return;
        };
        // the sun ahead and high, its point on screen above the image
        let light = [0.2, 1.6, 0.0, 0.8];
        let mask_at = |variant: Variant, scale: f32| rig.run(variant, scale, light, 0).0;
        let mask = |variant: Variant| mask_at(variant, 1.0);
        let bend = mask(Variant::Bend);
        let shadowed = bend.iter().filter(|&&v| v > 128).count();
        assert!(shadowed > 50 && shadowed < bend.len() / 2, "a shadow to compare: {shadowed} pixels");
        // the pixels two wavefronts write (where Bend's dispatches meet) take
        // whichever lands last: only the others are compared
        let mut writes = vec![0u8; (w * h) as usize];
        let list = build_dispatch_list(light, [w as i32, h as i32], [0, 0], [w as i32, h as i32], WAVE_SIZE);
        written_pixels(&list, WAVE_SIZE, |x, y| {
            if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                writes[(y * w as i32 + x) as usize] += 1;
            }
        });
        let once = writes.iter().filter(|&&n| n == 1).count();
        assert!(once > writes.len() * 3 / 4, "{once} pixels written once");
        let differ = |other: &[u8]| -> Vec<(usize, u8, u8)> {
            bend.iter()
                .zip(other)
                .enumerate()
                .filter(|(i, (a, b))| a != b && writes[*i] == 1)
                .map(|(i, (a, b))| (i, *a, *b))
                .collect()
        };
        let again = differ(&mask(Variant::Bend));
        assert!(
            again.is_empty(),
            "Bend twice: {} pixels differ, {:?}",
            again.len(),
            &again[..again.len().min(8)]
        );
        for variant in [Variant::NoEarlyOut, Variant::NoShared] {
            let d = differ(&mask(variant));
            assert!(d.is_empty(), "{variant:?}: {} pixels differ, {:?}", d.len(), &d[..d.len().min(8)]);
        }
        assert!(mask(Variant::Skip).iter().all(|&v| v == 0), "skip: nothing");
        // a photo's pipeline (twice the samples) on an RX 9000: the same mask
        // as Bend's photo pipeline
        let bend_photo = mask_at(Variant::Bend, 2.0);
        assert_ne!(bend_photo, bend, "the photo's samples make longer shadows");
        let d: Vec<usize> = bend_photo
            .iter()
            .zip(mask_at(Variant::NoShared, 2.0))
            .enumerate()
            .filter(|(i, (a, b))| **a != *b && writes[*i] == 1)
            .map(|(i, _)| i)
            .collect();
        assert!(d.is_empty(), "NoShared photo: {} pixels differ", d.len());
        // whatever the mask held, the pass writes every pixel, the light's
        // own one when it falls on the screen included (only the pixels two
        // wavefronts write, which take either, may differ between runs)
        for light in [light, [0.2, -0.3, 0.5, 1.0], [-0.6, 0.4, 0.5, -1.0]] {
            let list = build_dispatch_list(light, [w as i32, h as i32], [0, 0], [w as i32, h as i32], WAVE_SIZE);
            let mut writes = vec![0u8; (w * h) as usize];
            written_pixels(&list, WAVE_SIZE, |x, y| {
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    writes[(y * w as i32 + x) as usize] += 1;
                }
            });
            for variant in [Variant::Bend, Variant::NoShared] {
                let (a, b) = (rig.run(variant, 1.0, light, 0).0, rig.run(variant, 1.0, light, 77).0);
                let left = a.iter().zip(&b).enumerate().filter(|(i, (a, b))| a != b && writes[*i] < 2).count();
                assert_eq!(left, 0, "{variant:?}, light {light:?}: {left} pixels keep what the mask held");
            }
        }
    }

    /// A rounded mesh's faces turned from the light: the ray of each of their
    /// pixels goes under the faces between it and the light, which Bend's
    /// march takes for a caster, so each such face came out dark as a whole
    /// where its smooth normal still lit it: a stepped edge of shade along
    /// the triangles of an avatar's chest or of a dress (2026-12-07, demo
    /// `AURORA_DEMO_SHEER`). A ridge seen from in front, the light on its
    /// left: its right side, turned from the light, takes no shadow from the
    /// ridge itself, and its left side keeps the shadow of the box on it.
    #[test]
    #[ignore = "requires a GPU"]
    fn a_face_turned_from_the_light_takes_no_shadow_of_its_own_mesh() {
        let _gpu = crate::test_gpu::lock();
        let (w, h) = (320u32, 192u32);
        let Some(rig) = Rig::new(
            w,
            h,
            "let ridge = select(0.052 - 0.0001 * (pos.x - 160.0), 0.02 + 0.0002 * pos.x, pos.x < 160.0);
            let in_box = pos.x >= 60.0 && pos.x < 80.0 && pos.y >= 80.0 && pos.y < 112.0;
            return select(ridge, ridge * 1.02, in_box);",
        )
        .map(Rig::closer) else {
            return;
        };
        // the light in front of the camera, its point a screen's width to
        // the left of the image at mid height
        let light = [-3.0, 0.0, 0.0, 1.0];
        let at = |x: u32, y: u32| (y * w + x) as usize;
        for variant in [Variant::Bend, Variant::NoShared] {
            let (raw, soft) = rig.run(variant, 1.0, light, 0);
            // the side turned from the light, two pixels clear of the ridge
            // and of the image's edges
            let turned: Vec<(u32, u32)> = (4..h - 4).flat_map(|y| (164..w - 4).map(move |x| (x, y))).collect();
            let dark = turned.iter().filter(|&&(x, y)| raw[at(x, y)] != 0).count();
            assert_eq!(
                dark,
                0,
                "{variant:?}: {dark} of {} pixels turned from the light are in contact shadow",
                turned.len()
            );
            let dark = turned.iter().filter(|&&(x, y)| soft[at(x, y)] != 0).count();
            assert_eq!(
                dark, 0,
                "{variant:?}: {dark} pixels turned from the light are in shadow after the filter"
            );
            // the box's shadow on the side that faces the light, right of it
            let cast = (84..92)
                .flat_map(|y| (81..86).map(move |x| (x, y)))
                .filter(|&(x, y)| raw[at(x, y)] > 128)
                .count();
            assert!(cast >= 20, "{variant:?}: {cast} of 40 pixels behind the box are in its shadow");
            // and the rest of that side is lit
            let lit = (4..h - 4)
                .flat_map(|y| (4..56).map(move |x| (x, y)))
                .filter(|&(x, y)| raw[at(x, y)] == 0)
                .count();
            assert_eq!(
                lit,
                (h as usize - 8) * 52,
                "{variant:?}: the side that faces the light, away from the box, is lit"
            );
        }
    }

    /// The depth of a valley seen from in front, its crease down the middle
    /// of a 320 by 192 image and 3 m away: the left side rises towards the
    /// camera at `left` degrees, the right side at `right`, and a box stands
    /// on the right side.
    fn valley(left: f32, right: f32) -> String {
        format!(
            "let side = select(vec2<f32>(-sin({r}), cos({r})), vec2<f32>(sin({l}), cos({l})), pos.x < 160.0);
            let away = -3.0 * side.y / (side.x * (pos.x / 160.0 - 1.0) * (320.0 / 192.0) - side.y);
            let in_box = pos.x >= 220.0 && pos.x < 240.0 && pos.y >= 80.0 && pos.y < 112.0;
            return select(0.1 / away, 0.102 / away, in_box);",
            l = left.to_radians(),
            r = right.to_radians(),
        )
    }

    /// The inside of a rounded shape, as a sky dome's wall seen from its
    /// platform: the light skims the right side of a shallow valley, 10
    /// degrees over it, and comes through the back of the left side, whose
    /// faces follow the right side round (25 degrees between them). The
    /// right side takes no shadow from the left one (`on_rounding`), which
    /// drew a dark band along every such crease, and keeps the shadow of the
    /// box on it. A left side that stands 73 degrees from it is a wall, and
    /// still shadows its foot.
    #[test]
    #[ignore = "requires a GPU"]
    fn a_face_takes_no_shadow_of_the_next_face_round_a_hollow() {
        let _gpu = crate::test_gpu::lock();
        let (w, h) = (320u32, 192u32);
        // the light on the left, a little further from the camera than the
        // crease's plane
        let towards_light = Vec3::new(-3f32.to_radians().cos(), 0.0, -3f32.to_radians().sin());
        let light = (rig_proj(w, h) * towards_light.extend(0.0)).to_array();
        let at = |x: u32, y: u32| (y * w + x) as usize;
        let beside = |raw: &[u8]| {
            (4..h - 4)
                .flat_map(|y| (162..172).map(move |x| (x, y)))
                .filter(|&(x, y)| raw[at(x, y)] != 0)
                .count()
        };
        let Some(hollow) = Rig::new(w, h, &valley(12.0, 13.0)).map(Rig::closer) else {
            return;
        };
        let wall = Rig::new(w, h, &valley(60.0, 13.0)).expect("the second depth").closer();
        for variant in [Variant::Bend, Variant::NoShared] {
            let (raw, soft) = hollow.run(variant, 1.0, light, 0);
            // the right side, from two pixels clear of the crease to the box
            let lit: Vec<(u32, u32)> = (4..h - 4).flat_map(|y| (162..216).map(move |x| (x, y))).collect();
            let dark = lit.iter().filter(|&&(x, y)| raw[at(x, y)] != 0).count();
            assert_eq!(
                dark,
                0,
                "{variant:?}: {dark} of {} pixels beside the crease are in contact shadow",
                lit.len()
            );
            let dark = lit.iter().filter(|&&(x, y)| soft[at(x, y)] != 0).count();
            assert_eq!(
                dark, 0,
                "{variant:?}: {dark} pixels beside the crease are in shadow after the filter"
            );
            // the box's shadow, right of it
            let cast = (84..92)
                .flat_map(|y| (241..246).map(move |x| (x, y)))
                .filter(|&(x, y)| raw[at(x, y)] > 128)
                .count();
            assert!(cast >= 20, "{variant:?}: {cast} of 40 pixels behind the box are in its shadow");
            let (raw, _) = wall.run(variant, 1.0, light, 0);
            let foot = beside(&raw);
            assert!(
                foot >= 368,
                "{variant:?}: {foot} of 1840 pixels at the wall's foot are in its shadow"
            );
        }
    }

    /// A ball 10 cm wide, 2 cm over the ground, seen from above as a resident
    /// looks at their own feet: a toe, a claw's root, a hovering shoe. What
    /// the mask says of the ground is held against the ball's exact shadow.
    /// Bend's shell gave the ground a band in the shape of the ball's
    /// outline, with a lit gap between the two: the ray from right under the
    /// ball goes further behind its visible face than the shell (grid report
    /// of 2026-12-27). In an image three times finer, as seen from a third of
    /// the distance, the march of 60 pixels ended inside the ball, and its
    /// shadow came out in pieces.
    #[test]
    #[ignore = "requires a GPU"]
    fn the_shadow_of_what_hovers_reaches_it() {
        let _gpu = crate::test_gpu::lock();
        for (w, h) in [(960, 540), (1620, 1620)] {
            hovering_ball(w, h);
        }
    }

    /// [`the_shadow_of_what_hovers_reaches_it`] in an image of `w` by `h`.
    fn hovering_ball(w: u32, h: u32) {
        // the camera's space: 0.5 m from the ball, 40 degrees down at it
        let pitch = 40f32.to_radians();
        let up = Vec3::new(0.0, pitch.cos(), pitch.sin());
        let (ball, radius) = (Vec3::new(0.0, 0.0, -0.5), 0.05);
        let ground = up.dot(ball) - radius - 0.02;
        let depth = format!(
            "let ray = vec3<f32>((pos.x / {w}.0 * 2.0 - 1.0) * {w}.0 / {h}.0, 1.0 - pos.y / {h}.0 * 2.0, -1.0);
            let up = vec3<f32>(0.0, {uy}, {uz});
            let on_ground = {ground} / dot(ray, up);
            let b = dot(ray, vec3<f32>(0.0, 0.0, {bz}));
            let a = dot(ray, ray);
            let under = b * b - a * ({bz} * {bz} - {radius} * {radius});
            let on_ball = (b - sqrt(max(under, 0.0))) / a;
            let away = select(select(on_ground, 1e9, on_ground <= 0.0), on_ball, under > 0.0);
            return select(0.1 / away, 0.0, away > 1e8);",
            uy = up.y,
            uz = up.z,
            bz = ball.z,
        );
        let Some(rig) = Rig::new(w, h, &depth) else {
            return;
        };
        // ahead of the camera, behind it and beside it, high and low
        for (azimuth, elevation) in [(0f32, 60f32), (30.0, 40.0), (90.0, 55.0), (160.0, 70.0), (-60.0, 45.0)] {
            let (azimuth, elevation) = (azimuth.to_radians(), elevation.to_radians());
            let ahead = Vec3::new(0.0, up.z, -up.y);
            let sun = (ahead * azimuth.cos() + Vec3::X * azimuth.sin()) * elevation.cos() + up * elevation.sin();
            let light = (rig_proj(w, h) * sun.extend(0.0)).to_array();
            for variant in [Variant::Bend, Variant::NoShared] {
                let (_, soft) = rig.masks(variant, 1.0, light, 0);
                // the ground within 5 cm of the ball on the screen (further
                // off the shadow map takes over): how far from the shadow's
                // edge each pixel is (metres, under 0 inside), and what the
                // mask says; within 1 cm, whatever the map says
                let (mut shade, mut told, mut close, mut sure, mut lit, mut wrong) = (0, 0, 0, 0, 0, 0);
                for y in 0..h {
                    for x in 0..w {
                        let ray = Vec3::new(
                            ((x as f32 + 0.5) / w as f32 * 2.0 - 1.0) * w as f32 / h as f32,
                            1.0 - (y as f32 + 0.5) / h as f32 * 2.0,
                            -1.0,
                        );
                        let miss = (ball - ray * (ball.dot(ray) / ray.length_squared())).length() - radius;
                        let away = ground / ray.dot(up);
                        if miss < 1.0 / h as f32 || miss > 0.05 || away <= 0.0 {
                            continue;
                        }
                        let to_ball = ball - ray * away;
                        let edge = (to_ball - sun * to_ball.dot(sun)).length() - radius;
                        let mask = &soft[((y * w + x) * 4) as usize..][..4];
                        // (the edges' softness apart: 6 mm)
                        if edge < -0.006 {
                            shade += 1;
                            told += usize::from(mask[0].max(mask[2]) > 128);
                            if miss < 0.01 {
                                close += 1;
                                sure += usize::from(mask[0] > 128);
                            }
                        } else if edge > 0.012 {
                            lit += 1;
                            wrong += usize::from(mask[0] > 64);
                        }
                    }
                }
                let what = format!(
                    "{w} x {h}, {variant:?}, sun {:.0} {:.0}",
                    azimuth.to_degrees(),
                    elevation.to_degrees()
                );
                println!("{what}: shade {shade}, told {told}; close {close}, sure {sure}; lit {lit}, wrong {wrong}");
                assert!(shade > 200, "{what}: {shade} pixels of shade to compare");
                assert!(
                    told * 100 >= shade * 90,
                    "{what}: {told} of {shade} pixels in the ball's shadow are told so"
                );
                assert!(
                    sure * 100 >= close * 90,
                    "{what}: {sure} of {close} pixels in shadow beside the ball are surely so"
                );
                assert!(wrong * 100 <= lit * 3, "{what}: {wrong} of {lit} pixels in the sun are dark");
            }
        }
    }

    /// A level view under a sun straight overhead, as mouselook starts at
    /// midday: the light's point is as far off screen as it gets, some 1e7
    /// pixels in a window 2048 high. A bare ground must come out lit
    /// whatever the mask held. Bend's arithmetic left one row in 64
    /// unwritten there, and marched away from a light exactly at right
    /// angles to the view, which put the whole ground in shadow.
    #[test]
    #[ignore = "requires a GPU"]
    fn a_ground_seen_level_under_an_overhead_sun_stays_lit() {
        let _gpu = crate::test_gpu::lock();
        let (w, h) = (256u32, 2048u32);
        // the ground from the horizon at mid height down, sky above
        let Some(rig) = Rig::new(w, h, "return max(0.00005 * (pos.y - 1024.0), 0.0);") else {
            return;
        };
        // the last four on either side of FAR_LIGHT: Bend's lerp just under it
        for light_w in [0.0, -0.0, 1e-7, -1e-7, 1e-5, -1e-5, 1e-3, -1e-3, 1.6e-3, -1.6e-3, 1.7e-3, -1.7e-3] {
            for variant in [Variant::Bend, Variant::NoShared] {
                let (raw, _) = rig.run(variant, 1.0, [0.0, STRAIGHT_UP, 0.0, light_w], 77);
                let wrong = raw.iter().filter(|&&v| v != 0).count();
                let rows = raw.chunks(w as usize).filter(|r| r.iter().any(|&v| v != 0)).count();
                assert_eq!(wrong, 0, "{variant:?}, w {light_w}: {wrong} pixels in {rows} rows are not lit");
            }
        }
    }
    /// The wall of a sculpted sky dome seen from its platform, 500 m away,
    /// as a megaprim's sculpt map makes it: 32 facets round, their corners
    /// on the map's 8 bits, 4 to 15 degrees from one to the next, and each
    /// sloping across the image as well as along it. Under a sun that skims
    /// the wall, a facet it still reaches takes no shadow from the next ones
    /// round, which are turned from it (`on_rounding`). The march used to
    /// tell such a caster lit from three of its own samples and skip the
    /// rule (`march_side`): the samples sit on pixel centres, off the
    /// march's line, so their slope was the facet's along the image's major
    /// axis alone, wrong by half or more where the facet slopes across it.
    /// Each such facet edge kept a hatched dark band, 20 to 60 pixels wide:
    /// 2.4 % of the pixels the sun reaches (2026-12-13, grid report: dark
    /// bars, an L and a hatched strip on a weather dome's wall). A valley
    /// that slopes along the march alone, as the test above draws, never
    /// showed it. What is left, under one pixel in 2500, lies beside the
    /// corners where several facets meet and no plane is the sample's own.
    #[test]
    #[ignore = "requires a GPU"]
    fn a_facet_takes_no_shadow_of_the_next_one_round_whatever_way_it_slopes() {
        let _gpu = crate::test_gpu::lock();
        let (w, h) = (1024u32, 1536u32);
        let (radius, side) = (500.0f32, 32i32);
        let corner = |i: i32, j: i32| -> Vec3 {
            let theta = j as f32 / (side - 1) as f32 * std::f32::consts::PI;
            let phi = i.rem_euclid(side) as f32 / side as f32 * std::f32::consts::TAU;
            let p = Vec3::new(theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos());
            (((p * 0.5 + Vec3::splat(0.5)) * 255.0).round() / 255.0 - Vec3::splat(0.5)) * 2.0 * radius
        };
        // the part of the wall the view takes in, two triangles a quad
        let mut facets: Vec<[Vec3; 3]> = Vec::new();
        for i in -7..7 {
            for j in 3..25 {
                let (a, b, c, d) = (corner(i, j), corner(i + 1, j), corner(i + 1, j + 1), corner(i, j + 1));
                facets.extend([[a, b, c], [a, c, d]]);
            }
        }
        // the eye off the dome's centre, looking at the wall 25 degrees up
        let eye = Vec3::new(-100.0, 40.0, -60.0);
        let forward = Vec3::new(25f32.to_radians().cos(), 0.0, 25f32.to_radians().sin());
        let right = forward.cross(Vec3::Z).normalize();
        let up = right.cross(forward);
        let aspect = w as f32 / h as f32;
        let v3 = |v: Vec3| format!("vec3<f32>({:?}, {:?}, {:?})", v.x, v.y, v.z);
        let corners: Vec<String> = facets.iter().flatten().map(|&p| v3(p - eye)).collect();
        // each pixel's ray against every facet (Moller and Trumbore's
        // test, the eye at the origin), the nearest one's distance drawn
        let depth = format!(
            "var facet = array<vec3<f32>, {n}>({corners});
            let dir = {right} * ((pos.x / {w}.0 * 2.0 - 1.0) * {aspect:?}) + {up} * (1.0 - pos.y / {h}.0 * 2.0) + {forward};
            var away = 1e30;
            for (var k = 0; k < {count}; k++) {{
                let a = facet[3 * k];
                let e1 = facet[3 * k + 1] - a;
                let e2 = facet[3 * k + 2] - a;
                let p = cross(dir, e2);
                let det = dot(e1, p);
                let q = cross(-a, e1);
                let u = dot(-a, p) / det;
                let v = dot(dir, q) / det;
                let t = dot(e2, q) / det;
                if (abs(det) > 1e-9 && u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0 && t < away) {{ away = t; }}
            }}
            return select(0.1 / away, 0.0, away > 1e29);",
            n = facets.len() * 3,
            corners = corners.join(", "),
            count = facets.len(),
            right = v3(right),
            up = v3(up),
            forward = v3(forward),
        );
        let Some(rig) = Rig::new(w, h, &depth) else {
            return;
        };
        // the same ray here, for the normal of the facet under each pixel
        // (towards the inside of the dome), four pixels clear of the
        // image's edges, where no plane can be read
        let mut normals: Vec<Option<Vec3>> = vec![None; (w * h) as usize];
        for y in 4..h - 4 {
            for x in 4..w - 4 {
                let dir =
                    right * (((x as f32 + 0.5) / w as f32 * 2.0 - 1.0) * aspect) + up * (1.0 - (y as f32 + 0.5) / h as f32 * 2.0) + forward;
                let mut best = (f32::MAX, None);
                for t in &facets {
                    let (e1, e2, s) = (t[1] - t[0], t[2] - t[0], eye - t[0]);
                    let p = dir.cross(e2);
                    let det = e1.dot(p);
                    let q = s.cross(e1);
                    let (u, v, away) = (s.dot(p) / det, dir.dot(q) / det, e2.dot(q) / det);
                    if det.abs() > 1e-9 && u >= 0.0 && v >= 0.0 && u + v <= 1.0 && away > 0.0 && away < best.0 {
                        let n = e1.cross(e2).normalize();
                        best = (away, Some(if n.dot(t[0]) < 0.0 { n } else { -n }));
                    }
                }
                normals[(y * w + x) as usize] = best.1;
            }
        }
        // the sun `over` degrees above the plane of the wall ahead (under
        // it: negative), `round` degrees round in that plane from level
        for (round, over) in [(45f32, 2f32), (90.0, -4.0), (135.0, 2.0), (45.0, 15.0)] {
            let (g, a) = (over.to_radians(), round.to_radians());
            let sun = Vec3::new(-g.sin(), g.cos() * a.cos(), g.cos() * a.sin());
            let light = (rig_proj(w, h) * Vec3::new(sun.dot(right), sun.dot(up), -sun.dot(forward)).extend(0.0)).to_array();
            for variant in [Variant::Bend, Variant::NoShared] {
                let (raw, _) = rig.run(variant, 1.0, light, 0);
                // the facets the sun reaches by a degree or more
                let reached = || normals.iter().zip(&raw).filter(|(n, _)| n.is_some_and(|n| n.dot(sun) >= 0.0175));
                let (lit, dark) = (reached().count(), reached().filter(|(_, v)| **v != 0).count());
                assert!(
                    lit > 300_000,
                    "{variant:?}, sun {round} round, {over} over: {lit} pixels of the wall face it"
                );
                assert!(
                    dark * 2500 <= lit,
                    "{variant:?}, sun {round} round, {over} over: {dark} of {lit} pixels the sun reaches are in the contact shadow of the next facets round"
                );
            }
        }
    }
}
