// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class2/deferred/alphaF.glsl,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class3/deferred/spotLightF.glsl
//     Copyright (C) 2007-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Ray-traced shadows of the local point lights (rt_shadows.rs `Lights`):
//
// `cs_lights`, a pixel of the depth prepass at a time: the light it traces,
// drawn among the point lights that reach it in exact proportion to the
// diffuse light each would give unshadowed, by a sequence that visits them
// evenly from frame to frame and from a pixel to its neighbours (`turn`),
// not at random nor carried over from last frame, so the frames a pixel's
// history averages cover its lights instead of repeating a choice; then
// one shadow ray toward it. A light has a size (`light_size`): the ray
// goes to a point of its disc, which faces the pixel (a softbox's lies
// across its beam, `light_ray`), another each frame, so
// its shadow has a penumbra, narrow at the foot of what casts it and wider
// away from it. The light drawn and what the ray found are written to `mid`.
// `cs_lights_reuse`: the share of the local light that arrives, from the
// pixel's own sample and `neighbours` around it on the same surface, as
// Tokuyoshi's visibility reuse (AMD, "Efficient Visibility Reuse for
// Real-time ReSTIR", 2024): each sample's light was drawn in proportion to
// its unshadowed light, so the visibilities found, weighed by how much
// their light gives this pixel against how likely it was drawn there,
// average to the share (the ratio estimator, Heitz et al. 2018). Where a
// neighbour's light is the one the pixel traced, the neighbour's
// visibility counts only within the penumbra the rays found there (another
// point of the same soft edge); further than that the pixel's own replaces
// it, so a shadow stays sharp where it is sharp. The same samples give
// the share of each colour (the tint): each visibility weighed by its
// light's red, green and blue in place of its luminance, so where a warm
// lamp is hidden and a blue one is not, the blue arrives whole and the
// warm does not, whatever their number. The tint,
// blended with last frame's reprojected as rt_gi.wgsl's history, is what
// the shading multiplies its point lights by (common.wgsl `local_share`),
// whose light stays the Legacy Viewer's where nothing is in the way. The
// share is what the denoiser measures the noise by (rt_denoise.wgsl): its
// guide keeps the second moment beside.
// The history follows its lights: a light that moves takes the frames over
// which it goes a quarter of its diameter (`light_fresh`), so the shadows
// it carries across a floor do not trail behind it, and where a lamp came,
// went or changed its brightness
// (rt_history.wgsl `light_changed`) the history holds a few frames, so a
// lamp switched on has its shadows at once.
// The sun's soft shadow shares this history: `cs_lights_reuse` averages
// the sun's ray of each frame (rt_shadows.wgsl) beside the share. Where a
// shadow moved off a still surface (a walking avatar's, off the floor) or
// onto it, the sun's history and the share's are kept within what this
// frame's rays found around the pixel, as AMD's FidelityFX shadow denoiser
// does (`lamp_range`), so the floor clears at once instead of holding a
// trail. The colour the glass gives the sun
// (rt_shadows.wgsl `out_glass`, its ray as noisy as the shadow's) is
// averaged the same way beside it (`glass_history`), then over the rays
// that arrived (`glass_of`).
// `cs_lights_filter`: the denoised tint and sun, written with the contact
// shadows into the mask the frame binds: `.r` the sun's shadow (1 in
// shadow, the darker of the traced and the contact shadow), `.gba` the
// tint (the share, where the lights are not traced: 1).
//
// The lights are weighed by the mesh's smooth normal where the prepass drew
// it (rt_history.wgsl `smooth_normal`), as the shading lights them; the
// rays of a triangle turned from its light take rt_common.wgsl `shadows`.
//
// A light's own prim does not shadow it (its bulb, its lamp's body, a strip
// light's tube): a ray goes the opaque way up to the sphere about the
// light that holds its prim (`source.x`), then on to the light past every
// face but those of its prim (`source.w`, rt_common.wgsl `shadows_but`),
// so what stands inside that sphere beside the prim still casts. With
// `EMITTER_SPHERE` (`AURORA_RT_EMITTER=sphere`, rt_shadows.rs `source`)
// the rays stop at the sphere, for a comparison.
//
// A projector is one of the lights drawn and shared like the others, over
// its frustum, weighed by its colour without its texture, its rays aimed
// at the apex of its frustum (`light_target`, `light_aim`): the tint then
// shadows its beam (common.wgsl `projector_at`) in its shadow map's place:
// the map is no longer drawn (renderer.rs `projector_cast`), so the
// faces this pass does not see (the blended ones, the reflections) take
// the beam unshadowed, as the Legacy Viewer's blended faces (alphaF.glsl).
// The Legacy Viewer shadows two projectors, by
// maps (spotLightF.glsl, pipeline.cpp RenderShadowDetail); traced, every
// projector of the list casts, at any distance.
//
// Glass: a ray that nothing stops goes on through the blended faces on its
// way (`lamp_trace`), and what they leave of the light's red, green and
// blue is the sample's visibility in place of its 1 (`mid`'s z, packed),
// which the share takes by its luminance and the tint by colour: a lamp
// behind a red pane lights red.

// After rt_common.wgsl, rt_view.wgsl, rt_light.wgsl, rt_history.wgsl and
// wgpu_ray_query's enable (rt_shadows.rs `source`).

struct Params {
    // This frame's projection inverted (with the prepass's jitter), and
    // last frame's projection.
    world_from_clip: mat4x4<f32>,
    prev_clip_from_world: mat4x4<f32>,
    // This frame's clip space to last frame's without its jitter, under
    // this frame's (rt_shadows.rs `prev_clip_from_clip`): where the history
    // is read (rt_history.wgsl `prev_pixel_through`).
    prev_clip_from_clip: mat4x4<f32>,
    // xyz the eye, this frame's and last frame's; the first's w: 1 when
    // `motion_tex` is the prepass's, the second's: 1 when the tint is kept
    // (`prev_tint`, `out_tint`, `tint_tex`: one pixel each otherwise).
    camera: vec4<f32>,
    prev_camera: vec4<f32>,
    // width, height, 1 / width, 1 / height
    screen: vec4<f32>,
    // x: the lights, y: 1 when the avatars' top level is traced, z: the
    // frame's number, w: 1 when last frame's history is valid.
    mode: vec4<f32>,
    // Where a lamp changed lately (rt_light_changes.rs): xyz a ball's
    // centre, w its radius.
    changed: array<vec4<f32>, 8>,
    // x: how many of them, y: 0 (the sun's and the sky's light are not
    // this history's), z: the frames the history averages at most where
    // one did, w: where the glass has a traversal of its own, 1 for the
    // lamps' rays (`lamp_trace`) plus 2 for these passes' rays to the sun
    // (rt_sun_ray.wgsl `sun_ray`).
    changes: vec4<f32>,
    // The lights by screen tile and depth (light_tiles.rs `LightSets`, the
    // main view's): xyz the camera's forward axis, w: 1 when the sets
    // below narrow the list; then the lights of each column, each row and
    // each slice of depth, two sets per element.
    sets: vec4<f32>,
    columns: array<vec4<u32>, 16>,
    rows: array<vec4<u32>, 16>,
    slices: array<vec4<u32>, 16>,
    // x: the lamps' softness, Preferences' (`light_size`: 0 sharp); z: the
    // ray tracing quality's neighbours (`neighbours`); y: the further rays
    // to the sun that the pixels of one of the view's `SUN_ASK_SLOTS` shares
    // may send a frame (`sun_more_count`), 0 for none; w: the further rays
    // to the sun from a pixel the view just uncovered (rt_shadows.rs
    // `uncovered_rays`), and 16 more for the history read at its old place
    // (rt_shadows.rs `ab_off`: the diagnosis `AURORA_RT_AB`), and 32 more
    // for a body's own shadows counted as ones that move (`body_asked`,
    // rt_shadows.rs `ab_body_off`).
    tuning: vec4<f32>,
    // x: the most frames the history averages, 0 for HISTORY's (1 under
    // DLSS Ray Reconstruction's raw passes, which average them itself)
    sun: vec4<f32>,
    history: vec4<f32>, // y: sun disc radius, z: ray reach
};

// Frames the share's history averages at most; on a surface that moved on
// its own, whose shadows sweep over it, fewer.
const HISTORY: f32 = 12.0;
const HISTORY_MOVING: f32 = 4.0;
// The least cosine between a pixel's normal and its history's
// (`history_taps`): a curve's turn over a frame of motion stays above it,
// the other wall of a corner does not.
const HISTORY_FACING: f32 = 0.7;
const MAX_LIGHTS: u32 = 64u;
// Rays a pixel traces on a frame with no history (cs_lights).
const RESET_RAYS: u32 = 8u;
// The further rays to the sun from a pixel the view just uncovered, at
// most (`cs_lights_reuse`; rt_shadows.rs `uncovered_rays` asks for fewer
// while the view turns fast, and the frame's rays may leave it fewer:
// `sun_uncovered_count`), and the frames its history then counts at most:
// rt_denoise.wgsl's `SHORT_HISTORY`, from which a history's own value tells
// its noise.
const UNCOVERED_RAYS: u32 = 7u;
const UNCOVERED_FRAMES: f32 = 4.0;
// (`params.tuning.w`, without the 16 of the history's old place)
fn uncovered_asked() -> u32 {
    return u32(params.tuning.w) & 15u;
}
// The neighbours whose samples a pixel reuses, at most, and how far they
// are at most (pixels); those the ray tracing quality asks for
// (`neighbours`), spread over the same radius.
const NEIGHBOURS: u32 = 4u;
const REUSE_RADIUS: f32 = 8.0;

fn neighbours() -> u32 {
    return min(u32(params.tuning.z), NEIGHBOURS);
}
// How far around a pixel (pixels each way) this frame's sun rays bound its
// history, and the lamps' rays the share's (`lamp_range`).
const SUN_RANGE: i32 = 2;
// A sun shadow whose penumbra is narrower than this on the screen (pixels,
// rt_sun_ray.wgsl `penumbra_pixels`) is sharp: one cast from close by, the
// parts of a vehicle on the ground under it. What its pixels hold between
// lit and dark is then how much of each the shadow covers, not the noise of
// a wide penumbra's rays: the denoiser leaves it as it is (rt_denoise.wgsl
// `variance_pair_at`), which smoothed the shadow of a part thinner than a
// pixel into the light around it, and the pixel sends `SHARP_RAYS` more
// rays from other points of its footprint (`sun_more`), so that a frame
// tells that share by itself. One ray from the pixel's centre met such a
// shadow on one frame and missed it on the next: dots that changed with
// every frame while the view moved, and no shadow at all once the history
// had averaged them (2026-12-03, grid report: the shadows of the thin parts
// under a parked vehicle, seen from within it).
const SHARP_PENUMBRA: f32 = 2.0;
const SHARP_RAYS: u32 = 3u;
// Frames a sharp shadow's history averages at most on a still surface in a
// still view. What a pixel holds of it is the share of its footprint in
// shadow, told by a few rays a frame that each say all or nothing: over
// `HISTORY` frames that share still wavered by a thirtieth from one frame
// to the next, a shimmer along every thin shadow. A shadow that leaves or
// comes does not wait for it (`SHARP_DOUBT`).
const HISTORY_SHARP: f32 = 48.0;
// Frames a sharp shadow's history averages at most while the view moves:
// each frame reads it between pixels (`sun_history_sharp`), which softens
// a line one pixel wide a little more every frame it is kept.
const HISTORY_SHARP_MOVING: f32 = 6.0;
// How far between pixels the history is read (what its nearest pixel does
// not count for) where the view counts as still, and as moving. A still
// view's place is a pixel's own centre to a few thousandths of a pixel
// only, the projection's rounding.
const APART_STILL: f32 = 0.02;
const APART_MOVING: f32 = 0.2;
// How unlikely the rays must be, were the sun's history still true, for it
// to be brought to them (`cs_lights_reuse`): this frame's, and those of the
// frames before it in a row that all disagreed with it as well (`RUN_MOST`
// of them at most, the count the history keeps).
const SHARP_DOUBT: f32 = 1e-6;
const RUN_MOST: f32 = 29.0;
// Frames for which the history remembers that a ray around the pixel was
// stopped by something that moves fast (`HASTE_MOVING`). Such a shadow is
// the old kind's: its history comes to the rays as soon as those around
// agree, and it is no sharp one (`cs_lights_reuse`).
const MOVING_KEPT: f32 = 2.0;
// How fast the shadow of what stopped a ray must go (rt_sun_ray.wgsl
// `shadow_haste`: the part of its own softness it crosses in a frame) to
// count as one that moves: it leaves its own softness within
// `HISTORY_MOVING` frames, so no history of it is worth more than the
// frame's rays (an avatar that walks, a door that swings). A slower one is
// kept as a still shadow is, sharp or soft, a sharp one over no more frames
// than it takes to cross that softness (`cs_lights_reuse`): what an avatar that
// stands casts on itself and around, whose pose an idle animation moves by
// a part of a pixel a frame, or not at all.
const HASTE_MOVING: f32 = 1.0 / HISTORY_MOVING;
// Frames a soft sun shadow's history averages at most on a still surface:
// more than the lamps' (`HISTORY`). One ray a frame to a point of the sun's
// disc leaves the average of twelve frames a speckle a tenth of the sun
// deep in the middle of a penumbra; thirty-two leave it under the eye's
// notice once filtered. A shadow that moves keeps `HISTORY_MOVING`.
const HISTORY_SUN: f32 = 32.0;
// How near lit or dark the sun's history is taken to be it: under what the
// dark end of a penumbra holds, which the mask's 16-bit floats keep.
const SUN_SNAP: f32 = 0.00001;
// The view's pixels are counted in this many shares, by the 8 x 8 tile each
// is in (`sun_more_count`): the pixels that ask for further rays to the sun
// add to their share's count, so that those of the whole view do not all
// wait on one word, and each share stands for the view (its tiles lie all
// over it). rt_shadows.rs `SUN_ASK_SLOTS` is the same number.
const SUN_ASK_SLOTS: u32 = 64u;
const SUN_ASK_WORDS: u32 = 128u;
// No ray around met anything: how sharp the shadow is, is not known.
const PENUMBRA_UNKNOWN: f32 = 1e9;
// A light's radius (m): its prim's, within these, but for a light with a size
// of its own, a softbox (`light_size`). The Legacy Viewer's point
// lights cast no shadow: the size is this pass's own, a lamp's bulb at
// least, and no wider than a large lamp however large the prim.
const LIGHT_SIZE_MIN: f32 = 0.04;
const LIGHT_SIZE_MAX: f32 = 0.3;
// `mid`'s first word: the light's index, then these.
const MID_SEEN: u32 = 0x100u;
const MID_DRAWN: u32 = 0x200u;
// (its ray was stopped by something whose shadow crosses more than
// `LAMP_BEHIND` of its own softness within the share's history, `HISTORY`
// frames: `lamp_frames`)
const MID_MOVING: u32 = 0x400u;
// (and then, in the four bits from this one, the frames the share may
// average of that shadow: `lamp_frames`, rounded up)
const MID_FRAMES: u32 = 11u;
// Under so many frames (`MID_FRAMES`) a lamp's shadow moves fast: the
// share's history is also brought to the rays around where they agree, and
// for `LAMP_MOVING_KEPT` frames after, which wipes what the shadow leaves
// behind it. A slower one keeps its history, held to its frames alone: the
// shadows of an avatar that stands and breathes near a lamp, which the
// rays around started again every few frames (a grain).
const LAMP_FAST: f32 = 4.0;
// Frames for which the share's history remembers that a lamp's ray around
// the pixel was stopped by something that moves (`MID_MOVING`), as
// `MOVING_KEPT` for the sun's. Longer: a ray goes to one lamp of those that
// reach the pixel, so under many lamps few of a frame's rays aim at the
// one whose shadow moves.
const LAMP_MOVING_KEPT: f32 = 6.0;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
// the frame's point lights (rt_light.wgsl `Light`)
@group(0) @binding(2) var<storage, read> lights: array<Light>;

// (cs_lights traces the lamps' rays, and cs_lights_reuse the sun's further
// rays at a sharp shadow's edge, `sun_more`; on a frame with no history
// cs_lights traces the lamps' at once, so that the reuse holds no query for
// them: a pass pays for each ray query its shader holds, run or not)
@group(0) @binding(5) var scene_tlas: acceleration_structure;
@group(0) @binding(6) var posed_tlas: acceleration_structure;
// The history: r the share and a the frames it averages, g the sun's light
// (1 lit) and b its frames as `sun_frames_kept` packs them (below zero
// where its shadow is sharp)
// (`SHARP_PENUMBRA`).
@group(0) @binding(7) var prev_share: texture_2d<f32>;
@group(0) @binding(8) var out_share: texture_storage_2d<rgba16float, write>;
// The guide (rt_history.wgsl `pack_normal`): z the distance, w the share's
// second moment.
@group(0) @binding(13) var prev_guide: texture_2d<f32>;
@group(0) @binding(14) var out_guide: texture_storage_2d<rgba16float, write>;
// the depth prepass's motion (rt_history.wgsl), or black without it
@group(0) @binding(12) var motion_tex: texture_2d<f32>;
// A pixel's sample, from cs_lights to cs_lights_reuse: x the light's index
// with `MID_SEEN` when its ray found it and `MID_DRAWN` when there is one,
// y its weight, z the width of the penumbra where its
// ray was stopped (m; y and it f32 bits), where it was not what the glass
// left of its light (pack4x8unorm, `lamp_trace`), or on a frame with no
// history what its rays found (`pack_reset`), w the normal
// (rt_history.wgsl `pack_normal`, pack2x16snorm).
@group(0) @binding(15) var out_mid: texture_storage_2d<rgba32uint, write>;
@group(0) @binding(16) var mid: texture_2d<u32>;

// This frame's sun ray (rt_shadows.wgsl): r the contact shadows, g 1 where
// the ray was stopped, b how wide the penumbra of what stopped it is
// (rt_sun_ray.wgsl `pack_penumbra`). cs_lights_reuse and cs_lights_filter.
@group(0) @binding(10) var sun_tex: texture_2d<f32>;
// cs_lights_filter (its own bind group: it reads what the denoiser wrote):
// r the share, g the sun's light
@group(0) @binding(9) var share_tex: texture_2d<f32>;
@group(0) @binding(11) var out_mask: texture_storage_2d<rgba16float, write>;
// The tint: rgb what arrives of the local lights' red, green and blue. Its
// history beside the share's (cs_lights_reuse), and denoised
// (cs_lights_filter).
@group(0) @binding(17) var prev_tint: texture_2d<f32>;
@group(0) @binding(18) var out_tint: texture_storage_2d<rgba16float, write>;
@group(0) @binding(19) var tint_tex: texture_2d<f32>;
// What the glass leaves of the sun: this frame's ray (rt_shadows.wgsl
// `out_glass`) and its history, rgb the colour times the light and a the
// light (cs_lights_reuse, `glass_history`), then what the frame binds
// (cs_lights_filter, the frame's binding 31: common.wgsl `sun_glass`).
@group(0) @binding(20) var sun_glass_now: texture_2d<f32>;
@group(0) @binding(21) var prev_glass: texture_2d<f32>;
@group(0) @binding(22) var out_glass_history: texture_storage_2d<rgba16float, write>;
@group(0) @binding(23) var glass_kept: texture_2d<f32>;
@group(0) @binding(24) var out_glass: texture_storage_2d<rgba16float, write>;
// cs_lights_filter: this frame's guide as cs_lights_reuse wrote it
// (`out_guide`): the surfaces (`glass_of`).
@group(0) @binding(26) var guide_now: texture_2d<f32>;

// `AURORA_RT_LIGHTS_DIAG` (rt_lights_debug.rs): what `cs_lights_reuse`
// did with each pixel's history, for the view drawn over the image. The
// note goes through `diag_note`, which rt_shadows.rs `lights_source` gives:
// it writes to binding 29 with the diagnosis, and nothing without it. `x`
// the sun's frames, `y` the bits below, `z` the sun's rays of this frame,
// `w` the share's frames.
// no history: the pixel's surface was not on last frame's screen
const NOTE_NEW: u32 = 1u;
// the surface moved on its own (`Taps::moving`): `HISTORY_MOVING` at most
const NOTE_SURFACE: u32 = 2u;
// the shadow of something that moves, now or just before (`MOVING_KEPT`)
const NOTE_SHADOW: u32 = 4u;
const NOTE_SHARP: u32 = 8u;
// the history kept against rays that all disagreed with it
const NOTE_HELD: u32 = 16u;
// the history brought to this frame's rays, its frames down by as much
const NOTE_BROUGHT: u32 = 32u;

// common.wgsl `ll_light_atten`.
fn light_atten(d: f32, falloff: f32) -> f32 {
    let f = max(falloff, 0.0);
    let x = 1.0 - clamp((d + f) / (1.0 + f), 0.0, 1.0);
    return x * x * 2.0;
}

// Where light `i`'s rays aim: a point light's centre, a projector's apex.
fn light_aim(i: u32) -> vec3<f32> {
    let lt = lights[i];
    return select(lt.pos_radius.xyz, lt.apex.xyz, lt.source.y > 0.5);
}

// The diffuse light light `i` gives `world` facing `n`, unshadowed (its
// luminance): what a light is drawn by. A projector's within its
// frustum only, from its apex, without its texture (common.wgsl
// `projector_at`: the reach from the light's centre, the direction from
// the apex).
fn light_target(i: u32, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let lt = lights[i];
    // a projector whose shadows are off (rt_shadows.rs `traced_lights`):
    // never drawn, its beam the maps' (common.wgsl `projector_at`)
    if (lt.source.y > 1.5) {
        return 0.0;
    }
    let to_l = lt.pos_radius.xyz - world;
    let dist = length(to_l);
    let radius = lt.pos_radius.w;
    if (dist >= radius) {
        return 0.0;
    }
    var l = to_l / max(dist, 1e-4);
    if (lt.source.y > 0.5) {
        let tc = lt.beam * vec4<f32>(world, 1.0);
        if (tc.z < 0.0 || tc.w <= 0.0) {
            return 0.0;
        }
        let uv = tc.xy / tc.w;
        if (any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) {
            return 0.0;
        }
        l = normalize(lt.apex.xyz - world);
    }
    // A light behind the surface still counts, by `BEHIND`: the rays' normal
    // is the mesh's, or the depth's where the prepass drew none (rt_history.wgsl
    // `smooth_normal`), and the shading's own normal map or an edge's real
    // normal may still face a light it turns from. A pixel no light reached
    // was not shadowed at all (`cs_lights_reuse`: nothing to shadow), so a
    // lamp behind a wall lit the rims of an avatar and the edges of the
    // room in its colour (2026-11-22, grid report). Its ray is traced now,
    // and the wall stops it.
    let nl = max(dot(n, l), BEHIND);
    let lum = dot(lt.color_falloff.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return lum * light_atten(dist / radius, lt.color_falloff.w) * nl;
}

// The weight of a light behind the surface (`light_target`), as if it
// came at 87°: small, so that its visibility weighs little in the share of
// the lights the surface faces.
const BEHIND: f32 = 0.05;

// Point light `i`'s colour over its luminance: `light_target` times it is
// the red, green and blue the light gives.
fn light_tint(i: u32) -> vec3<f32> {
    let c = lights[i].color_falloff.rgb;
    return c / max(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-6);
}

// What a frame with no history found (`mid`'s z): how many of its
// `RESET_RAYS` arrived, each by the luminance the glass left of it,
// rounded (4 bits), then the tint (9 bits a colour: the mask keeps 8).
fn pack_reset(arrived: f32, tint: vec3<f32>) -> u32 {
    let t = vec3<u32>(round(clamp(tint, vec3<f32>(0.0), vec3<f32>(1.0)) * 511.0));
    return u32(arrived) | (t.r << 4u) | (t.g << 13u) | (t.b << 22u);
}

// xyz the tint, w the share.
fn unpack_reset(z: u32) -> vec4<f32> {
    let t = vec3<u32>(z >> 4u, z >> 13u, z >> 22u) & vec3<u32>(0x1FFu);
    return vec4<f32>(vec3<f32>(t) / 511.0, f32(z & 0xFu) / f32(RESET_RAYS));
}

// Sets of lights, a bit each in the list's order, as common.wgsl walks
// them (`light_set`, `next_light`). A pixel walked the whole list, three
// times and more where many lights reach it, for the few whose sphere holds
// it: it walks the lights of its screen tile and its depth, which the frame
// has sorted for the shading. The same lights in the same order, so the
// same picture.

// The first `n` lights.
fn first_lights(n: u32) -> vec2<u32> {
    let part = (1u << (n & 31u)) - 1u;
    let lo = select(part, 0xffffffffu, n >= 32u);
    let hi = select(select(part, 0xffffffffu, n >= 64u), 0u, n <= 32u);
    return vec2<u32>(lo, hi);
}

fn set_of(pair: vec4<u32>, i: u32) -> vec2<u32> {
    return select(pair.xy, pair.zw, (i & 1u) == 1u);
}

// The lights that can reach `world`, seen at `pixel`, of the `listed`.
fn lights_near(pixel: vec2<i32>, world: vec3<f32>, listed: u32) -> vec2<u32> {
    var held = first_lights(listed);
    if (params.sets.w > 0.5) {
        let at = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw * 32.0;
        let column = min(u32(at.x), 31u);
        let row = min(u32(at.y), 31u);
        // common.wgsl `tile_cell`: LIGHT_SLICE_NEAR, LIGHT_SLICES_PER_OCTAVE
        let depth = dot(world - params.camera.xyz, params.sets.xyz);
        let slice = min(u32(log2(max(depth, 0.25) / 0.25) * 3.0), 31u);
        held &= set_of(params.columns[column >> 1u], column)
            & set_of(params.rows[row >> 1u], row)
            & set_of(params.slices[slice >> 1u], slice);
    }
    return held;
}

// The first light of `among`, taken out of it; `MAX_LIGHTS` when it is empty.
fn next_light(among: ptr<function, vec2<u32>>) -> u32 {
    let lo = (*among).x;
    if (lo != 0u) {
        (*among).x = lo & (lo - 1u);
        return firstTrailingBit(lo);
    }
    let hi = (*among).y;
    if (hi != 0u) {
        (*among).y = hi & (hi - 1u);
        return 32u + firstTrailingBit(hi);
    }
    return MAX_LIGHTS;
}

fn with_light(among: vec2<u32>, i: u32) -> vec2<u32> {
    let bit = 1u << (i & 31u);
    return among | select(vec2<u32>(bit, 0u), vec2<u32>(0u, bit), i >= 32u);
}

// The light ray `r` of a frame with no history goes to: the lights reaching
// the pixel (`reaching`, `total` their light in all) drawn in proportion to
// their light at even steps from `start` (systematic sampling).
fn weighted_light(fraction: f32, total: f32, reaching: vec2<u32>, world: vec3<f32>, n: vec3<f32>) -> u32 {
    let goal = fraction * total;
    var reached = 0.0;
    var to = 0u;
    var walk = reaching;
    for (var i = next_light(&walk); i < MAX_LIGHTS; i = next_light(&walk)) {
        reached += light_target(i, world, n);
        to = i;
        if (goal < reached) {
            break;
        }
    }
    return to;
}

// The radius of the disc light `i`'s rays aim at (m). A light with a size of
// its own (the photo mode's softbox, `apex.w`) keeps it, as its shadow map's
// filter does (softbox_shadow.wgsl). The others take their prim's, times
// Preferences' softness: 0 a point, whose shadows are sharp.
fn light_size(i: u32) -> f32 {
    if (lights[i].apex.w > 0.0) { return lights[i].apex.w; }
    return clamp(lights[i].source.x, LIGHT_SIZE_MIN, LIGHT_SIZE_MAX) * params.tuning.x;
}

// The share of a frame in light `i`'s history: one of `HISTORY` for a
// light that stands, more for one that moves. Its shadows move with it, by
// as much as its penumbras are wide for each diameter it goes, and the
// history is late by its length times the light's step: kept within a
// quarter of the light's diameter, an eighth of a penumbra. (Measured on
// the shadow a lamp carried at 3 m/s swept across a floor, 60 frames a
// second: 9 levels of 255 off at worst with the 12 frames, 6 within a
// diameter, 4 within a quarter; the shadow's grain the same.)
fn light_fresh(i: u32) -> f32 {
    return clamp(2.0 * lights[i].source.z / max(light_size(i), LIGHT_SIZE_MIN), 1.0 / HISTORY, 1.0);
}

// The least way behind where a pixel's rays start that its own surface is
// looked for in the posed level (m, `body_reach`): a centimetre is where a
// ray starts off a pose that waits (rt_view.wgsl `LIFT_LATE`), and a level
// stands as far from its pose at most (rt_shadows.rs `drift_allowed`).
const BODY_REACH: f32 = 0.03;

// How far behind where a pixel's rays start (`origin`) its own surface is
// looked for in the posed level (m): twice the rays' lift there (a level
// stands under the part of the lift that is along the normal, which grows
// with the distance: 3.8 cm at 25 m), and `BODY_REACH` at least.
fn body_reach(origin: vec3<f32>) -> f32 {
    return max(BODY_REACH, 2.0 * ray_lift(distance(origin, params.camera.xyz)));
}

// Whether the shadow that the posed level's instance `custom` casts, which
// moved by `by` (m, rt_common.wgsl `caster_shift`), is looked up for the
// body it falls on (`lamp_trace`): one that moves, cast by a part of a body
// (rt_common.wgsl `caster_body`), and not with `AURORA_RT_AB`'s `body`
// taken out.
//
// On the body that casts it, what casts and what receives move together:
// the shadow stays where it is on the surface however far the body went in
// the world, and its history is a still shadow's. `caster_shift` measures
// the caster alone, as on a surface that stands: by it, every shadow an
// avatar that sways in an idle animation casts on itself counted as one
// that moves, at the pace of its fastest joint, and kept a frame or two of
// history. Under one lamp the rays around a pixel agree and nothing shows;
// under several, each frame's ray goes to another lamp, and with nothing to
// average them over the lamps' share was a grain on the avatar's skin, hair
// and clothes, worse the softer the shadows, the room around it clean
// (2026-12-24, grid report: a room lit by 64 lamps, gone with one). A
// limb's shadow that does cross the body it belongs to is averaged as a
// still one's, over `HISTORY` frames at most.
//
// A shadow from another body, or on what stands, is told as before.
fn body_asked(custom: u32, by: f32) -> bool {
    return by > 0.0 && caster_body(custom) != 0u && (u32(params.tuning.w) & 32u) == 0u;
}

// The shadow ray of a lamp (`light_ray`) from `origin`, a pixel of the
// view, along `dir`: xyz what the glass on its way leaves of the light's
// red, green and blue (rt_common.wgsl `glass_passes`, the rule of PR
// #3821), w how far something stopped it (any of what does, not the
// nearest), or -1 when nothing did. Two stretches: up to `reach`, where it
// enters the sphere about the lamp's prim, then with `past` on to `last`
// past that prim, whose faces never stop it (`own`, rt_common.wgsl
// `shadows_but`): every face of that stretch is a candidate the shader
// tests, which costs more than the opaque traversal. `curved`: rt_common.wgsl
// `shadows`. A pane met within `lying` of the ray's way (m) lies on the
// surface (`lying_on`). The still faces' level and, with `posed`, the
// moving faces' (a pane being carried, with `strands_cast` the hair of an
// avatar, which stops the ray: rt_common.wgsl `strand_stops`).
//
// The panes ride along with what stops the ray (`lamp_meets`): candidates
// weighed and never committed, so what stops it is the same as with the
// opaque faces alone, and a ray nothing stops has met every pane of its
// way. One traversal of each level and stretch instead of two. Not for a
// curved pixel, whose ray meets the faces from both sides where the panes
// are met from their front (`SHADOW_CULL`): its glass keeps a ray of its
// own. Nor where the rays weigh many panes on their way
// (`glass_apart_lamps`, chosen from what the counted rays met:
// rt_shadows.rs `GlassRays`): a pane costs less to a ray that meets
// nothing else, so the glass's own ray is traced where nothing stopped
// the first, and meets the same panes. One query serves every trace: a pass pays for each ray query its
// shader holds, run or not. `shift`: raised to how far what stopped the ray
// moved since last frame where the ray met it (m, rt_common.wgsl
// `caster_shift`), where it is one of the posed level's (an avatar, what
// it wears, a part that moves) and the pixel, turned `flat`, is no part of
// the same body (`body_asked`), left as it is otherwise; never in xyz,
// which is light and nothing else.
// Whether the lamp's rays meet what an avatar wears blended (`STRANDS`):
// a projector's, as in the Second Life viewer's maps (pipeline.cpp
// `generateSunShadow`, the rigged pass of `renderAlphaObjects`). A point
// light casts no shadow there, and its rays do not look: all the lamps'
// took 1.7 ms of an RTX 5090's frame with 40 haired avatars and 20 lamps.
var<private> strands_cast: bool;

fn lamp_trace(
    origin: vec3<f32>,
    dir: vec3<f32>,
    flat: vec3<f32>,
    reach: f32,
    last: f32,
    past: bool,
    posed: bool,
    curved: bool,
    own: f32,
    lying: f32,
    shift: ptr<function, f32>,
) -> vec4<f32> {
    var through = vec3<f32>(1.0);
    // (the light's own panes let it through wherever the ray meets them)
    let own_pane = select(0.0, own, past);
    // (a counted pixel's glass rides along whatever the choice, to say
    // what it would cost there: the light is the same either way)
    let own_ray = curved || (glass_apart_lamps() && !glass_counts);
    let counted = glass_counts && !own_ray;
    glass_weighed = 0u;
    let mask = select(SOLID | GLASS, SOLID, own_ray) | select(0u, STRANDS, strands_cast);
    var rq: ray_query;
    // where the ray was stopped, and by which instance of the posed level
    // (its custom index, never 0), in either stretch
    var stopped = -1.0;
    var stopper = 0u;
    if (reach > 0.0) {
        // (the curved pixel's own mesh is sorted by `shadows`, so its ray
        // meets the faces from both sides)
        let flags = select(RAY_FLAG_TERMINATE_ON_FIRST_HIT | SHADOW_CULL, RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_NO_OPAQUE, curved);
        let ray = RayDesc(flags, mask, 0.0, reach, origin, dir);
        rayQueryInitialize(&rq, scene_tlas, ray);
        while (rayQueryProceed(&rq)) {
            if (lamp_meets(rayQueryGetCandidateIntersection(&rq), false, dir, curved, 0.0, own_pane, lying, &through)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        var hit = rayQueryGetCommittedIntersection(&rq);
        var moves = false;
        if (hit.kind == RAY_QUERY_INTERSECTION_NONE && posed) {
            // (what this level's traversal changes, should it be run again)
            let through_before = through;
            let weighed_before = glass_weighed;
            rayQueryInitialize(&rq, posed_tlas, ray);
            while (rayQueryProceed(&rq)) {
                if (lamp_meets(rayQueryGetCandidateIntersection(&rq), true, dir, curved, 0.0, own_pane, lying, &through)) {
                    rayQueryConfirmIntersection(&rq);
                }
            }
            hit = rayQueryGetCommittedIntersection(&rq);
            // The old pose of an avatar left waiting stopped the ray
            // near its start (rt_common.wgsl `late_lets_by`): where the
            // pixel is of that avatar, its skin or what it wears, the
            // level is traced again without that pose. No ray pays for it
            // but those.
            if (hit.kind != RAY_QUERY_INTERSECTION_NONE && late_lets_by(hit.instance_custom_data, hit.t)) {
                let body = caster_body(hit.instance_custom_data);
                // the pixel's own body: the nearest face of the posed
                // level under where its rays start, any kind, either side
                rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, LATE_UNDER, origin, -flat));
                while (rayQueryProceed(&rq)) {
                }
                let under = rayQueryGetCommittedIntersection(&rq);
                var mine = body != 0u && under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == body;
                if (mine) {
                    // and no face of what stands before it, as far as
                    // the ray's own lift past it (rt_sun_ray.wgsl `sun_ray`)
                    rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, under.t + ray_lift(distance(origin, params.camera.xyz)), origin, -flat));
                    while (rayQueryProceed(&rq)) {
                    }
                    mine = rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE;
                }
                if (mine) {
                    // every face a candidate, which `lamp_meets` lets by
                    // or not
                    through = through_before;
                    glass_weighed = weighed_before;
                    late_own = body;
                    rayQueryInitialize(&rq, posed_tlas, RayDesc(ray.flags | RAY_FLAG_FORCE_NO_OPAQUE, mask, ray.tmin, ray.tmax, origin, dir));
                    while (rayQueryProceed(&rq)) {
                        if (lamp_meets(rayQueryGetCandidateIntersection(&rq), true, dir, curved, 0.0, own_pane, lying, &through)) {
                            rayQueryConfirmIntersection(&rq);
                        }
                    }
                    late_own = 0u;
                    hit = rayQueryGetCommittedIntersection(&rq);
                }
            }
            moves = true;
        }
        if (hit.kind != RAY_QUERY_INTERSECTION_NONE) {
            if (moves) {
                stopper = hit.instance_custom_data;
            }
            if (counted) {
                glass_tally(false);
            }
            stopped = hit.t;
        }
    }
    let near = max(reach, 0.0);
    if (stopped < 0.0 && past) {
        let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_NO_OPAQUE | select(SHADOW_CULL, RAY_FLAG_NONE, curved);
        let ray = RayDesc(flags, mask, near, last, origin, dir);
        rayQueryInitialize(&rq, scene_tlas, ray);
        while (rayQueryProceed(&rq)) {
            if (lamp_meets(rayQueryGetCandidateIntersection(&rq), false, dir, curved, own, own_pane, lying, &through)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        var hit = rayQueryGetCommittedIntersection(&rq);
        var moves = false;
        if (hit.kind == RAY_QUERY_INTERSECTION_NONE && posed) {
            // (what this level's traversal changes, should it be run again)
            let through_before = through;
            let weighed_before = glass_weighed;
            rayQueryInitialize(&rq, posed_tlas, ray);
            while (rayQueryProceed(&rq)) {
                if (lamp_meets(rayQueryGetCandidateIntersection(&rq), true, dir, curved, own, own_pane, lying, &through)) {
                    rayQueryConfirmIntersection(&rq);
                }
            }
            hit = rayQueryGetCommittedIntersection(&rq);
            // The old pose of an avatar left waiting stopped the ray
            // near its start (rt_common.wgsl `late_lets_by`): where the
            // pixel is of that avatar, its skin or what it wears, the
            // level is traced again without that pose. No ray pays for it
            // but those.
            if (hit.kind != RAY_QUERY_INTERSECTION_NONE && late_lets_by(hit.instance_custom_data, hit.t)) {
                let body = caster_body(hit.instance_custom_data);
                // the pixel's own body: the nearest face of the posed
                // level under where its rays start, any kind, either side
                rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, LATE_UNDER, origin, -flat));
                while (rayQueryProceed(&rq)) {
                }
                let under = rayQueryGetCommittedIntersection(&rq);
                var mine = body != 0u && under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == body;
                if (mine) {
                    // and no face of what stands before it, as far as
                    // the ray's own lift past it (rt_sun_ray.wgsl `sun_ray`)
                    rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, under.t + ray_lift(distance(origin, params.camera.xyz)), origin, -flat));
                    while (rayQueryProceed(&rq)) {
                    }
                    mine = rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE;
                }
                if (mine) {
                    // every face a candidate, which `lamp_meets` lets by
                    // or not
                    through = through_before;
                    glass_weighed = weighed_before;
                    late_own = body;
                    rayQueryInitialize(&rq, posed_tlas, RayDesc(ray.flags | RAY_FLAG_FORCE_NO_OPAQUE, mask, ray.tmin, ray.tmax, origin, dir));
                    while (rayQueryProceed(&rq)) {
                        if (lamp_meets(rayQueryGetCandidateIntersection(&rq), true, dir, curved, own, own_pane, lying, &through)) {
                            rayQueryConfirmIntersection(&rq);
                        }
                    }
                    late_own = 0u;
                    hit = rayQueryGetCommittedIntersection(&rq);
                }
            }
            moves = true;
        }
        if (hit.kind != RAY_QUERY_INTERSECTION_NONE) {
            if (moves) {
                stopper = hit.instance_custom_data;
            }
            if (counted) {
                glass_tally(false);
            }
            stopped = hit.t;
        }
    }
    if (stopped >= 0.0) {
        if (stopper != 0u) {
            // how far the shadow moved on the pixel's surface: what casts
            // it, or nothing on its own body (`body_asked`)
            var by = caster_shift(stopper, origin + dir * stopped);
            if (body_asked(stopper, by)) {
                // the pixel's own surface: the nearest face of the posed
                // level behind where its rays start, any kind, either side
                // (nothing before the start counts)
                rayQueryInitialize(&rq, posed_tlas, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xFFu, 0.0, body_reach(origin), origin, -flat));
                while (rayQueryProceed(&rq)) {
                }
                let under = rayQueryGetCommittedIntersection(&rq);
                if (under.kind != RAY_QUERY_INTERSECTION_NONE && caster_body(under.instance_custom_data) == caster_body(stopper)) {
                    // and no face of what stands before it: a wall an
                    // avatar leans on from the other side, a cushion it
                    // sinks in, are no part of it
                    let before = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE;
                    rayQueryInitialize(&rq, scene_tlas, RayDesc(before, 0xFFu, 0.0, under.t, origin, -flat));
                    while (rayQueryProceed(&rq)) {
                    }
                    if (rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE) {
                        by = 0.0;
                    }
                }
            }
            *shift = max(*shift, by);
        }
        return vec4<f32>(0.0, 0.0, 0.0, stopped);
    }
    // the glass's own ray (a curved pixel, much glass), over the same way:
    // every pane is a candidate, none is committed
    let far = select(reach, last, past);
    if (own_ray && far > 0.0) {
        let ray = RayDesc(SHADOW_CULL, GLASS, 0.0, far, origin, dir);
        rayQueryInitialize(&rq, scene_tlas, ray);
        while (rayQueryProceed(&rq)) {
            through *= pane_passes(rayQueryGetCandidateIntersection(&rq), false, dir, own_pane, lying);
        }
        if (posed) {
            rayQueryInitialize(&rq, posed_tlas, ray);
            while (rayQueryProceed(&rq)) {
                through *= pane_passes(rayQueryGetCandidateIntersection(&rq), true, dir, own_pane, lying);
            }
        }
    }
    if (counted) {
        glass_tally(true);
    }
    return vec4<f32>(through, -1.0);
}

// Whether the glass has a traversal of its own on the lamps' rays, and on
// these passes' rays to the sun (`params.changes.w`; its third bit:
// `AURORA_RT_AB`'s `strands` taken out).
fn glass_apart_lamps() -> bool {
    return (u32(params.changes.w) & 1u) != 0u;
}

fn glass_apart_sun() -> bool {
    return (u32(params.changes.w) & 2u) != 0u;
}

// What the lamps' rays of the counted tiles met, after the sun's rays'
// own counts (rt_shadows.wgsl `glass_tally`, the same buffer): from
// `GLASS_LAMPS_AT`, `GLASS_SLOTS` times the rays whose glass rode along,
// those of them that nothing stopped, and the panes they weighed on
// their way (rt_sun_ray.wgsl `glass_weighed`). rt_shadows.rs
// `GlassRays` reads them back and chooses how the lamps' glass is traced.
@group(0) @binding(30) var<storage, read_write> glass_counts_of: array<atomic<u32>>;
const GLASS_LAMPS_AT: u32 = 24u;
const GLASS_MORE_AT: u32 = 48u;
const GLASS_SLOTS: u32 = 8u;

// Whether this thread's pixel counts what its rays meet (rt_sun_ray.wgsl
// `glass_tile_counts`), and the words its lamps' rays count in.
var<private> glass_counts: bool;
var<private> glass_slot: u32;

fn glass_counted(id: vec2<u32>) {
    glass_counts = glass_tile_counts(id, u32(params.mode.z));
    glass_slot = GLASS_LAMPS_AT + 3u * (((id.x / 8u) * 7u + (id.y / 8u) * 13u) % GLASS_SLOTS);
}

// The same of a counted pixel's ray to the sun, from `GLASS_MORE_AT`: the
// further rays at a sharp shadow's edge and a translucent surface's, which
// cross more panes than the view's (rt_shadows.wgsl `glass_tally`) and
// have a choice of their own.
fn glass_tally_sun(passed: bool) {
    if (glass_counts && glass_rode) {
        glass_slot += GLASS_MORE_AT - GLASS_LAMPS_AT;
        glass_tally(passed);
        glass_slot -= GLASS_MORE_AT - GLASS_LAMPS_AT;
    }
}

// A counted ray whose glass rode along; `passed`: nothing stopped it.
fn glass_tally(passed: bool) {
    atomicAdd(&glass_counts_of[glass_slot], 1u);
    if (passed) {
        atomicAdd(&glass_counts_of[glass_slot + 1u], 1u);
    }
    if (glass_weighed > 0u) {
        atomicAdd(&glass_counts_of[glass_slot + 2u], glass_weighed);
    }
}

// Whether a candidate of a lamp's ray stops it (rt_common.wgsl
// `shadows_but`, `own` the prim it passes on its last stretch). A pane of
// glass (a blended face: the `GLASS` instances, none of them posed or
// merged, rt_shadows.rs `look`) never does: what it leaves of the light
// multiplies `through` (`pane_passes`, `own_pane` the prim whose panes let
// it through).
fn lamp_meets(c: RayIntersection, posed: bool, dir: vec3<f32>, curved: bool, own: f32, own_pane: f32, lying: f32, through: ptr<function, vec3<f32>>) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    // (the old pose of the pixel's own body, near the ray's start)
    if (posed && late_passes(c.instance_custom_data, c.t)) {
        return false;
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    if ((record_vec(h.record, RECORD_FLAGS).x & FLAG_ALPHA_BLEND) != 0u) {
        if (strands_cast && is_strand(h)) {
            return strand_stops(c, h, lying);
        }
        *through *= pane_passes_at(c, h, own_pane, lying);
        glass_weighed += 1u;
        return false;
    }
    return shadows_at(c, h, dir, curved, own);
}

// `glass_passes_at`, 1 for a pane of the light's own prim (`own`) and for one
// nearer than `lying` (`lying_on`).
fn pane_passes_at(c: RayIntersection, h: Hit, own: f32, lying: f32) -> vec3<f32> {
    if (c.t < lying) {
        return vec3<f32>(1.0);
    }
    if (own > 0.5 && f32(cull_face(h.record).object + 1u) == own) {
        return vec3<f32>(1.0);
    }
    return glass_passes_at(c, h);
}

// `glass_passes`, 1 for a pane of the light's own prim (`own`) and for one
// nearer than `lying` (`lying_on`).
fn pane_passes(c: RayIntersection, posed: bool, dir: vec3<f32>, own: f32, lying: f32) -> vec3<f32> {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE || c.t < lying) {
        return vec3<f32>(1.0);
    }
    return pane_passes_at(c, hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index), own, lying);
}

// The place on a light's disc for the numbers `u` (0..1 each), in radii along
// its two sides, every place of the part used as likely as any other. `height`
// is how far the disc's centre stands over a plane through the point (m, over
// 0), `slope` how much higher the rim is on each of its sides: what is under
// the plane is left out.
//
// Seen from its centre, what is left is a triangle, whose far side is where
// the plane cuts the disc, and the rest of the turn. `u.y` picks a direction by
// the area up to it, from the middle of the cut each way, and `u.x` how far
// along it: the places move evenly with `u`, so its sequence fills this part
// from frame to frame and between neighbours as it fills a whole disc, which it
// becomes as the plane leaves it. (Another draw for a place under the plane
// would break the sequence; the place mirrored would count a part twice.)
fn disc_place(u: vec2<f32>, height: f32, slope: vec2<f32>) -> vec2<f32> {
    var way = 2.0 * PI * u.y;
    var out = 1.0;
    let steep = length(slope);
    if (height < steep) {
        // how far off the centre the cut is, the angle from there to its end,
        // and the area of that half of the triangle
        let cut = height / steep;
        let end = acos(cut);
        let corner = 0.5 * cut * sin(end);
        let down = atan2(-slope.y, -slope.x);
        let part = 2.0 * fract(u.y - down / (2.0 * PI) + 0.5) - 1.0;
        let area = abs(part) * (corner + 0.5 * (PI - end));
        var off = end + 2.0 * (area - corner);
        if (area < corner) {
            let along = 2.0 * area / (cut * cut);
            off = atan(along);
            out = cut * sqrt(1.0 + along * along);
        }
        way = down + sign(part) * off;
    }
    return out * sqrt(u.x) * vec2<f32>(cos(way), sin(way));
}

// How a softbox's disc stands over the plane of the surface it lights, as
// `disc_place` takes it: x how far its centre is over it (m), yz how much higher
// its rim is on each of its sides. `aim` goes from the point to the centre, `side`
// and `up` from there to the rim.
//
// The part of the disc below that plane gives the surface no light, shadow or
// not: no ray goes there, as its shadow map's filter does not count it
// (softbox_shadow.wgsl `faced`). Stopped by the surface itself, such rays
// darkened a bare wall beside the lamp. The plane is that of the triangle
// (`flat`). Where it is turned from the middle of the disc, only the smooth normal
// `n` still lights the pixel, along the terminator of a rounded mesh: that
// normal's plane, which the triangles about it do not cut (rt_common.wgsl
// `shadows`). Where both are, no plane: the whole disc.
fn disc_rise(aim: vec3<f32>, side: vec3<f32>, up: vec3<f32>, flat: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let face = select(n, flat, dot(flat, aim) > 0.0);
    let height = dot(face, aim);
    if (height <= 0.0) {
        return vec3<f32>(1.0, 0.0, 0.0);
    }
    return vec3<f32>(height, dot(face, side), dot(face, up));
}

// The ray from `origin` to the point `u` (two numbers in 0..1) of light
// `i`'s disc: w -1 when nothing stands in its way, xyz then what
// the glass on its way leaves of the light (`lamp_trace`); else w the
// width of the penumbra there (m): the light's width seen through what
// stopped the ray, from as far behind it as the pixel is, and xyz 0: a
// stopped ray brings no light, and `cs_layer_direct` adds xyz as the light
// that arrives, whatever w says. `flat` is the normal of the pixel's
// triangle, `n` its smooth one. `shift`: raised to how far the shadow of
// what stopped the ray moved here since last frame (m; `lamp_trace`'s is what
// casts it).
fn light_ray(i: u32, origin: vec3<f32>, flat: vec3<f32>, n: vec3<f32>, u: vec2<f32>, shift: ptr<function, f32>) -> vec4<f32> {
    let lt = lights[i];
    let size = light_size(i);
    // the sphere about the light's prim, and the disc the rays aim at (a
    // projector's about its apex), which faces the point
    let centre = lt.pos_radius.xyz - origin;
    let aim = light_aim(i) - origin;
    var axis = aim / max(length(aim), 1e-6);
    // but a light with a size of its own is flat across its beam, as a real
    // softbox and as its shadow map's filter have it: turned to each point,
    // it was too wide for those beside its axis, and so was their penumbra.
    // (`beam` gives the way it shines: its w is the depth along the beam.)
    if (lt.apex.w > 0.0) { axis = normalize(vec3<f32>(lt.beam[0].w, lt.beam[1].w, lt.beam[2].w)); }
    let side = normalize(cross(axis, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(axis.z) > 0.9)));
    let up = cross(axis, side);
    // (a disc of 30 cm at most loses little below the surface: the lamps
    // without a size of their own keep all of it)
    var over = vec3<f32>(1.0, 0.0, 0.0);
    if (lt.apex.w > 0.0) { over = disc_rise(aim, size * side, size * up, flat, n); }
    let at = size * disc_place(u, over.x, over.yz);
    let toward = aim + side * at.x + up * at.y;
    let span = length(toward);
    let dir = toward / max(span, 1e-6);
    // up to where the ray enters the sphere that holds the light's own
    // prim, then (`EMITTER_SPHERE` aside) on to the light past that prim
    // alone, short of the light's point by a centimetre. A light with a size
    // of its own is wider than its prim: the sphere is not widened to it, or
    // what stands nearer to it than that would cast nothing.
    let body = max(lt.source.x, select(max(size, 0.05), 0.05, lt.apex.w > 0.0));
    let along = dot(centre, dir);
    let beside = dot(centre, centre) - along * along;
    let inside = body * body - beside;
    // (a projector's ray may pass beside its prim's sphere)
    let reach = select(span, min(along - sqrt(max(inside, 0.0)), span), inside > 0.0);
    let posed = params.mode.y > 0.5;
    let curved = dot(flat, dir) <= 0.0;
    let last = span - 0.01;
    let own = lt.source.w;
    let past = !EMITTER_SPHERE && own > 0.5 && last > max(reach, 0.0);
    // (the glass but the layers lying on the surface, `lying_on`)
    let lying = lying_on(flat, dir, distance(origin, params.camera.xyz));
    var moved = 0.0;
    strands_cast = lt.source.y > 0.5;
    let traced = lamp_trace(origin, dir, flat, reach, last, past, posed, curved, own, lying, &moved);
    if (traced.w < 0.0) {
        return traced;
    }
    let t = traced.w;
    // (the shadow goes further than what casts it, by as much as the
    // pixel is further from the light)
    *shift = max(*shift, moved * span / max(span - t, 0.05));
    return vec4<f32>(vec3<f32>(0.0), min(2.0 * size * t / max(span - t, 0.05), 4.0));
}

// The part of its own softness a lamp's shadow may fall behind in the
// share's history. What the history averages trails the shadow by as much:
// half is a penumbra a little late, a whole softness doubles it on the
// side the shadow comes from. (A quarter cost an avatar that stands and
// breathes near lamps a third of its shadows' history, a still view's
// flicker up by a tenth: a skeleton's pace is its fastest joint's.) The
// rays around bring the history to them only where they all agree
// (`lamp_range`): within a wide penumbra they never do, and the shadow of
// an avatar walking past a large lamp kept twelve frames there, a hard and
// ragged outline in front and a pale band behind until it stood still
// (2026-12-04, grid report).
const LAMP_BEHIND: f32 = 0.5;
// The frames the share's history may average of the shadow a lamp's ray
// found: it moved by `shift` here since last frame (m), its penumbra is
// `penumbra` wide (m, `light_ray`) and a pixel `pixel` (m). As many as it
// takes the shadow to cross `LAMP_BEHIND` of its own softness; `HISTORY`
// or more: a still shadow's to the share (`MID_MOVING`).
fn lamp_frames(shift: f32, penumbra: f32, pixel: f32) -> f32 {
    return LAMP_BEHIND / max(shadow_haste(shift, penumbra, pixel), 1e-6);
}

// The radius (m) past which a light with a size of its own, a softbox, counts
// no wider for how far its shadow may fall behind. Half of its own penumbra is
// so much that the shadow of a walking avatar dragged: too pale, with a light
// patch behind it. A choice, made with the pictures side by side (2026-12-26):
// past this radius the history drags, and held this short it leaves single dark
// dots on the rear edge of the shadow, more of them the shorter it is. What
// stands and breathes is too slow to be held to it.
const LAG_RADIUS: f32 = 0.2;
// The penumbra `lamp_frames` takes, of a light whose own radius is `own` (m; 0
// for a lamp without a size, which keeps its penumbra as it is).
fn lag_penumbra(penumbra: f32, own: f32) -> f32 {
    if (own <= LAG_RADIUS) {
        return penumbra;
    }
    return penumbra * (LAG_RADIUS / own);
}

// The number that draws a pixel's light this frame: with rt_view.wgsl
// `disc_point`'s two, a sequence that fills its range evenly from frame to
// frame (R3, Roberts 2018, so the frames a light is drawn spread over its
// disc too), from a start that differs evenly from a pixel to its
// neighbours (R2).
fn turn(id: vec2<u32>, frame: u32) -> f32 {
    return f32((id.x * 3242174889u + id.y * 2447445414u + frame * 3518319154u) >> 8u) / 16777216.0;
}

fn rand(seed: ptr<function, u32>) -> f32 {
    *seed = pcg(*seed);
    return f32(*seed >> 8u) / 16777216.0;
}

fn unpack_normal(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// Last frame's pixels of the same surface about where `pixel`'s stood
// (rt_history.wgsl `back_of`), and what each counts for in its history.
struct Taps {
    // the first of the four pixels about that place: the others are one
    // to its right, one below it, and both
    at: vec2<i32>,
    // what each counts for, 1 in all; 0 for all where the surface has no
    // history
    weight: vec4<f32>,
    // the surface moved on its own
    moving: bool,
    // the share's second moment there (`prev_guide.w`)
    moment: f32,
};

// The four pixels about the place the surface had on last frame's screen,
// by their nearness to it (bilinear), of those that were the same surface:
// as far from last frame's eye as this point was, and turned the same way
// as `n`. On distance alone, the pixel by a room's corner took the other
// wall's history, which is as far: its light slid along the corner as the
// view moved (2026-11-22, grid report), and the anti-aliasing's history
// spread it further.
//
// The history was read at the nearest pixel alone. A view that turns moves
// a surface by a part of a pixel each frame, which the nearest pixel drops:
// the same part at each frame of a steady turn, so the history fell behind
// by that much a frame, up to the two or three pixels at which this frame's
// rays take it back (`SUN_RANGE`), and by another amount a few pixels
// further on, where the part rounds the other way. The edge of a shadow
// waved and stood in steps for as long as the view moved, and was straight
// again once it stopped (2026-12-02, grid report: the shadows of a pillar
// and of spheres over a floor, panning in mouselook; the shadow maps do not
// do it). Between the four pixels the history stays on its surface, to a
// little softening while the view moves. While it is still the place is the
// pixel's own centre (rt_shadows.rs `history_projection`), and the history
// is its own, to the bit.
fn history_taps(pixel: vec2<i32>, depth: f32, world: vec3<f32>, dist: f32, n: vec3<f32>) -> Taps {
    var t = Taps(vec2<i32>(0), vec4<f32>(0.0), false, 0.0);
    let still = prev_pixel_through(params.prev_clip_from_clip, pixel, depth);
    var came = back_from(pixel, still, world, dist);
    // (`AURORA_RT_AB`'s `height` taken out)
    if ((u32(params.tuning.w) & 16u) != 0u) {
        came = back_of(pixel, world, dist);
    }
    if (params.mode.w < 0.5 || came.at.x < 0.0) {
        return t;
    }
    let p = came.at - vec2<f32>(0.5);
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    var w0 = 0.0;
    var w1 = 0.0;
    var w2 = 0.0;
    var w3 = 0.0;
    var total = 0.0;
    var moment = 0.0;
    let screen_i = vec2<i32>(params.screen.xy);
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let q = base + o;
        if (any(q < vec2<i32>(0)) || any(q >= screen_i)) {
            continue;
        }
        let guide = textureLoad(prev_guide, q, 0);
        if (guide.z <= 0.0 || abs(guide.z - came.expected) >= came.tolerance
            || dot(unpack_normal(guide.xy), n) <= HISTORY_FACING) {
            continue;
        }
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        if (k == 0) {
            w0 = w;
        } else if (k == 1) {
            w1 = w;
        } else if (k == 2) {
            w2 = w;
        } else {
            w3 = w;
        }
        moment += guide.w * w;
        total += w;
    }
    if (total < 1e-3) {
        return t;
    }
    t.at = base;
    t.weight = vec4<f32>(w0, w1, w2, w3) / total;
    t.moving = came.moving;
    t.moment = moment / total;
    return t;
}

fn has_history(t: Taps) -> bool {
    return t.weight.x + t.weight.y + t.weight.z + t.weight.w > 0.0;
}

// Last frame's `history` where the surface stood: its four pixels by their
// weights (`history_taps`). Unrolled to avoid dynamic vector indexing on Apple GPUs.
fn history_at(history: texture_2d<f32>, t: Taps) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    if (t.weight.x > 0.0) {
        sum += textureLoad(history, t.at, 0) * t.weight.x;
    }
    if (t.weight.y > 0.0) {
        sum += textureLoad(history, t.at + vec2<i32>(1, 0), 0) * t.weight.y;
    }
    if (t.weight.z > 0.0) {
        sum += textureLoad(history, t.at + vec2<i32>(0, 1), 0) * t.weight.z;
    }
    if (t.weight.w > 0.0) {
        sum += textureLoad(history, t.at + vec2<i32>(1, 1), 0) * t.weight.w;
    }
    return sum;
}

// Last frame's share and sun where the surface stood (`history_at` of
// `prev_share`): the sun's frames alone (`sun_frames_kept`), `sharp`, how
// much of what is read was a sharp shadow's, `run`, for how many frames in
// a row it had been kept against rays that all disagreed with it, and
// `moving`, for how many more frames any of it counts as the shadow of
// something that moves (`MOVING_KEPT`).
struct ShareHistory {
    kept: vec4<f32>,
    sharp: f32,
    run: f32,
    moving: f32,
    // the same for the lamps' rays (`LAMP_MOVING_KEPT`)
    lamp_moving: f32,
};

// What the history keeps with the sun's frames (`out_share.b`): their whole
// number (63 at most), the frames in a row it was kept against rays that all
// disagreed with it as thirty-seconds more (`RUN_MOST` at most: 16-bit
// floats hold as much below 64), or above those the frames left to the
// shadow of something that moves (`MOVING_KEPT`, which keeps no run), and
// below zero for a sharp shadow.
fn sun_frames_kept(frames: f32, sharp: bool, run: f32, moving: f32) -> f32 {
    let more = select(clamp(round(run), 0.0, RUN_MOST), RUN_MOST + min(moving, MOVING_KEPT), moving > 0.5);
    let kept = clamp(floor(frames), 1.0, 63.0) + more / 32.0;
    return select(kept, -kept, sharp);
}

// What the history keeps with the share's frames (`out_share.a`): the
// frames by eighths (16 at most: 16-bit floats hold sixty-fourths below
// that), and as sixty-fourths more the frames left to the shadow of
// something that moves (`LAMP_MOVING_KEPT`). rt_denoise.wgsl reads the
// whole as the frames.
fn share_frames_kept(frames: f32, moving: f32) -> f32 {
    return floor(clamp(frames, 1.0, 15.0) * 8.0) / 8.0 + clamp(round(moving), 0.0, LAMP_MOVING_KEPT) / 64.0;
}

fn share_history(t: Taps) -> ShareHistory {
    var h = ShareHistory(vec4<f32>(0.0), 0.0, 0.0, 0.0, 0.0);
    for (var k = 0; k < 4; k++) {
        if (t.weight[k] > 0.0) {
            let was = textureLoad(prev_share, t.at + vec2<i32>(k & 1, k >> 1u), 0);
            // (`share_frames_kept`)
            let eighths = was.a * 8.0 + 1.0 / 64.0;
            h.lamp_moving = max(h.lamp_moving, round(fract(eighths) * 8.0 - 0.125));
            h.kept += vec4<f32>(was.rg, floor(abs(was.b)), floor(eighths) / 8.0) * t.weight[k];
            h.sharp += select(0.0, t.weight[k], was.b < 0.0);
            let more = round(fract(abs(was.b)) * 32.0);
            h.run += select(more, 0.0, more > RUN_MOST) * t.weight[k];
            h.moving = max(h.moving, more - RUN_MOST);
        }
    }
    return h;
}

// What the four pixels in a row count for at `f` of the way from the
// second to the third (Catmull-Rom's curve through them).
fn through_four(f: f32) -> vec4<f32> {
    let f2 = f * f;
    let f3 = f2 * f;
    return vec4<f32>(
        -0.5 * f3 + f2 - 0.5 * f,
        1.5 * f3 - 2.5 * f2 + 1.0,
        -1.5 * f3 + 2.0 * f2 + 0.5 * f,
        0.5 * f3 - 0.5 * f2,
    );
}

// Last frame's sun where the surface stood, for a sharp shadow: read
// through the sixteen pixels about the place (`through_four`), held within
// what its four hold. Between the four alone (`history_at`), each frame of
// a moving view spread a line a pixel wide over its neighbours, and a few
// frames left of it a grey band three pixels wide. The twelve further ones
// are not checked to be the same surface: they only shape the curve
// between the four, which bound what is read. `between` is returned where
// one of the four is missing (another surface's, or the place is on a
// pixel's own centre, where the four's reading is exact).
fn sun_history_sharp(t: Taps, between: f32) -> f32 {
    if (any(t.weight <= vec4<f32>(0.0))) {
        return between;
    }
    let wx = through_four(t.weight.y + t.weight.w);
    let wy = through_four(t.weight.z + t.weight.w);
    let top = vec2<i32>(params.screen.xy) - vec2<i32>(1);
    var sum = 0.0;
    var lo = 1.0;
    var hi = 0.0;
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let q = clamp(t.at + vec2<i32>(i - 1, j - 1), vec2<i32>(0), top);
            let v = textureLoad(prev_share, q, 0).g;
            sum += v * wx[i] * wy[j];
            if ((i == 1 || i == 2) && (j == 1 || j == 2)) {
                lo = min(lo, v);
                hi = max(hi, v);
            }
        }
    }
    return clamp(sum, lo, hi);
}

// The pixel of the four that counts most (`history_taps`): where the
// pixels around this one stood last frame, to about a pixel.
fn nearest_tap(t: Taps) -> vec2<i32> {
    var best = 0;
    for (var k = 1; k < 4; k++) {
        if (t.weight[k] > t.weight[best]) {
            best = k;
        }
    }
    return t.at + vec2<i32>(best & 1, best >> 1u);
}

// How many pixels asked for further rays to the sun, by share of the view
// (`SUN_ASK_SLOTS`): this frame's count in one half, last frame's in the
// other, by the frame's parity (rt_shadows.rs `encode_lights` empties this
// frame's half before the pass).
// After the counts (`SUN_ASK_WORDS`), the same buffer holds what the pass of
// their own needs of the further rays (`cs_lights_ask`,
// `cs_sun_more_trace`, `cs_lights_reuse_list`; rt_shadows.rs `SunList`
// sizes it): how many rays the frame's pixels listed (`MORE_COUNT`), how
// many the list holds (`MORE_ROOM`), the tally that chooses the pass
// (`TALLY_AT`), then from `MORE_LIST_AT` the list itself, one word a ray (x,
// y << 13, which << 26), what each ray found (six words: `MoreRay`), and
// for each pixel of the view where its first ray is (first << 3 | how
// many).
@group(0) @binding(25) var<storage, read_write> sun_asks: array<atomic<u32>>;
const MORE_COUNT: u32 = 128u;
const MORE_ROOM: u32 = 129u;
const TALLY_AT: u32 = 160u;
const TALLY_SLOTS: u32 = 32u;
const MORE_LIST_AT: u32 = 256u;

// Counts, for one pixel in sixteen, the further rays it sent to the sun and
// how many of them tested an alpha-masked candidate (`sun_met_mask`):
// foliage and lace, where a ray stays long in its traversal and the rays
// are faster traced gathered in a pass of their own than each in its
// pixel's thread of the reuse (rt_shadows.rs `SunMorePass`, which reads the
// counts back and chooses). Over `TALLY_SLOTS` words, so that the threads
// do not all wait on one.
fn sun_more_tally(id: vec2<u32>, traced: u32, masked: u32) {
    if (((id.x | id.y) & 3u) != 0u) {
        return;
    }
    let slot = ((id.x / 8u) * 7u + (id.y / 8u) * 13u) % TALLY_SLOTS;
    atomicAdd(&sun_asks[TALLY_AT + 2u * slot], traced);
    if (masked > 0u) {
        atomicAdd(&sun_asks[TALLY_AT + 2u * slot + 1u], masked);
    }
}

// How many further rays the pixel sends to the sun at a sharp shadow's edge
// (`sun_more`): `SHARP_RAYS`, as long as the view's pixels that ask leave
// the frame within its rays (`params.tuning.y`, a share of the view's
// pixels that the ray tracing quality sets: rt_shadows.rs
// `sun_more_budget`). Sent by every pixel that asks, they cost a fifth of
// the frame where thin shadows covered the view (2026-12-06, a grid
// measurement of 0.9.15's beta), and what they cost grew with the place.
// Where more ask than the frame has rays for, each takes its share of them:
// fewer rays, then one on some frames only, others for each pixel, as many
// as asked last frame say. Whatever asks this frame (a view that turned to
// a place full of thin shadows), no more than twice the frame's rays go.
fn sun_more_count(id: vec2<u32>) -> u32 {
    let rays = params.tuning.y;
    if (rays <= 0.0) {
        return 0u;
    }
    let tile = id / 8u;
    let slot = (tile.x * 7u + tile.y * 13u) % SUN_ASK_SLOTS;
    let frame = u32(params.mode.z);
    let half = (frame & 1u) * SUN_ASK_SLOTS;
    let asked = f32(atomicLoad(&sun_asks[SUN_ASK_SLOTS - half + slot]));
    let nth = f32(atomicAdd(&sun_asks[half + slot], 1u));
    if (nth >= 2.0 * max(asked, rays / f32(SHARP_RAYS))) {
        return 0u;
    }
    let each = min(rays / max(asked, 1.0), f32(SHARP_RAYS));
    // a part of a ray is one on that part of the frames, evenly apart
    let turn = fract(ign(vec2<f32>(id) + vec2<f32>(71.0, 3.0)) + f32(frame % 4096u) * 0.6180339887);
    return u32(each + turn);
}

// How many of the `most` further rays it asks for a pixel the view just
// uncovered sends to the sun: they come out of the frame's rays as the
// sharp edges' do (`sun_more_count`), where the pixel counts as the pixels
// its rays would be the `SHARP_RAYS` of. An arm that moves on, a crowd
// that dances: what the view uncovers follows the place as thin shadows do,
// and its rays keep to the same count.
fn sun_uncovered_count(id: vec2<u32>, most: u32) -> u32 {
    let rays = params.tuning.y;
    if (rays <= 0.0 || most == 0u) {
        return 0u;
    }
    let tile = id / 8u;
    let slot = (tile.x * 7u + tile.y * 13u) % SUN_ASK_SLOTS;
    let frame = u32(params.mode.z);
    let half = (frame & 1u) * SUN_ASK_SLOTS;
    let asks = (most + SHARP_RAYS - 1u) / SHARP_RAYS;
    let asked = f32(atomicLoad(&sun_asks[SUN_ASK_SLOTS - half + slot]));
    let nth = f32(atomicAdd(&sun_asks[half + slot], asks));
    if (nth >= 2.0 * max(asked, rays / f32(SHARP_RAYS))) {
        return 0u;
    }
    let share = min(rays / max(asked, 1.0), f32(SHARP_RAYS)) * f32(asks);
    let turn = fract(ign(vec2<f32>(id) + vec2<f32>(71.0, 3.0)) + f32(frame % 4096u) * 0.6180339887);
    return min(u32(share + turn), most);
}

// `count` more rays to the sun from the pixel (`SHARP_RAYS` at most), each
// from another point of its footprint (rt_view.wgsl `footprint`) and to
// another point of the sun's disc, others again at each frame (R2's
// sequence, Roberts 2018, from a start of the pixel's own): rgb what the
// glass left of them and w how many arrived, summed. `near` is brought down
// to the narrowest penumbra of what stopped them (pixels), and `haste`
// raised to how fast the fastest of their shadows moves (rt_sun_ray.wgsl
// `shadow_haste`).
fn sun_more(
    id: vec2<u32>,
    pixel: vec2<i32>,
    depth: f32,
    dist: f32,
    count: u32,
    near: ptr<function, f32>,
    haste: ptr<function, f32>,
) -> vec4<f32> {
    let flat = normal_at(pixel, depth);
    let around = footprint(pixel, depth);
    let frame = u32(params.mode.z);
    let wide = pixel_width(pixel, depth);
    let p = vec2<f32>(id);
    let start = vec2<f32>(ign(p + vec2<f32>(5.0, 23.0)), ign(p.yx + vec2<f32>(47.0, 11.0)));
    var sum = vec4<f32>(0.0);
    var masked = 0u;
    for (var k = 0u; k < count; k++) {
        let index = f32((frame * SHARP_RAYS + k) % 4096u);
        let at = fract(start + index * vec2<f32>(0.7548776662, 0.5698402910)) - vec2<f32>(0.5);
        let place = footprint_point(around, at);
        let origin = ray_origin(params.camera.xyz + place, flat, length(place));
        let disc = disc_point(id + vec2<u32>(13u, 7u) * (k + 1u), frame);
        let dir = sun_direction(params.sun.xyz, params.history.y, disc);
        var far = -1.0;
        var shift = 0.0;
        sun_met_mask = false;
        glass_weighed = 0u;
        let lit = sun_ray(origin, flat, dir, dist, params.history.z, params.mode.y > 0.5, glass_apart_sun() && !glass_counts, &far, &shift);
        glass_tally_sun(lit.w > 0.5);
        sum += lit;
        masked += select(0u, 1u, sun_met_mask);
        if (far >= 0.0) {
            let penumbra = penumbra_pixels(far, params.history.y, wide);
            *near = min(*near, penumbra);
            *haste = max(*haste, shadow_haste(shift, penumbra * wide, wide));
        }
    }
    sun_more_tally(id, count, masked);
    return sum;
}

// The `k`th of `sun_more`'s rays from the pixel `id`, alone, as `sun_more`
// sends it (the same point of the footprint, the same point of the disc):
// what `sun_more` adds to its sum for it, the penumbra of what stopped it
// (pixels, `PENUMBRA_UNKNOWN` for a ray that arrived) and how fast that
// shadow moves. `cs_sun_more_trace` sends the rays one a thread.
struct MoreRay {
    sum: vec4<f32>,
    near: f32,
    haste: f32,
};

fn sun_more_one(id: vec2<u32>, k: u32) -> MoreRay {
    let pixel = vec2<i32>(id);
    let depth = textureLoad(depth_tex, pixel, 0);
    let dist = distance(unproject(pixel, depth), params.camera.xyz);
    let flat = normal_at(pixel, depth);
    let around = footprint(pixel, depth);
    let frame = u32(params.mode.z);
    let wide = pixel_width(pixel, depth);
    let p = vec2<f32>(id);
    let start = vec2<f32>(ign(p + vec2<f32>(5.0, 23.0)), ign(p.yx + vec2<f32>(47.0, 11.0)));
    let index = f32((frame * SHARP_RAYS + k) % 4096u);
    let at = fract(start + index * vec2<f32>(0.7548776662, 0.5698402910)) - vec2<f32>(0.5);
    let place = footprint_point(around, at);
    let origin = ray_origin(params.camera.xyz + place, flat, length(place));
    let disc = disc_point(id + vec2<u32>(13u, 7u) * (k + 1u), frame);
    let dir = sun_direction(params.sun.xyz, params.history.y, disc);
    var far = -1.0;
    var shift = 0.0;
    sun_met_mask = false;
    var out = MoreRay(vec4<f32>(0.0), PENUMBRA_UNKNOWN, 0.0);
    glass_counted(id);
    glass_weighed = 0u;
    out.sum = sun_ray(origin, flat, dir, dist, params.history.z, params.mode.y > 0.5, glass_apart_sun() && !glass_counts, &far, &shift);
    glass_tally_sun(out.sum.w > 0.5);
    sun_more_tally(id, 1u, select(0u, 1u, sun_met_mask));
    if (far >= 0.0) {
        let penumbra = penumbra_pixels(far, params.history.y, wide);
        out.near = penumbra;
        out.haste = shadow_haste(shift, penumbra * wide, wide);
    }
    return out;
}

@group(0) @binding(27) var layer_surface: texture_2d<f32>;
@group(0) @binding(28) var layer_lighting: texture_storage_2d<rgba32uint, write>;
// What arrives of the lamps' light on the layers (`cs_layer_lamps`): rgb
// that share, a 1 where a lamp reaches. Then as `cs_layer_direct` reads it.
@group(0) @binding(31) var out_layer_lamps: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(32) var layer_lamps_tex: texture_2d<f32>;

// The layers' image holds two surfaces a pixel (object.wgsl `fs_sky_layer`):
// the nearest one in its upper half, and the furthest rigged one in its
// lower half. The size of each half.
fn layer_size() -> vec2<i32> {
    return vec2<i32>(textureDimensions(layer_surface)) / vec2<i32>(1, 2);
}

// The first row of the half pixel `at` of that image is in.
fn layer_row(at: vec2<i32>) -> i32 {
    return select(0, layer_size().y, at.y >= layer_size().y);
}

// The surface at pixel `at` of that image: none (z 0) in the lower half
// where it is the one the upper half holds, whose rays it would send again.
fn layer_at(at: vec2<i32>) -> vec4<f32> {
    let layer = textureLoad(layer_surface, at, 0);
    let top = layer_row(at);
    if (top > 0 && layer.z > 0.0) {
        let near = textureLoad(layer_surface, at - vec2<i32>(0, top), 0);
        if (near.z > 0.0 && direct_only_layer(near.w) && abs(near.z - layer.z) <= max(LAYER_REACH, 0.01 * layer.z)) {
            return vec4<f32>(0.0);
        }
    }
    return layer;
}

// Firestorm's SSAO kernel (ssao.wgsl), evaluated at the secondary
// receiver. Near-opaque fur in neighbouring pixels also occludes it.
fn layer_ambient(px: vec2<i32>, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let count = i32(params.history.w);
    if (count == 0) { return 1.0; }
    let view_z = dot(world - params.camera.xyz, params.sets.xyz);
    let scale = min(500.0 / max(view_z, 1e-3), 200.0);
    let phase = pixel_noise(px) * (2.0 * PI);
    let axis = vec2<f32>(cos(phase), sin(phase));
    let dims = layer_size();
    var hidden = 0.0;
    var valid = 0.0;
    for (var k = 0; k < count; k++) {
        let at = clamp(vec2<i32>(floor(vec2<f32>(px) + 0.5 + scale * reflect(ao_kernel(k), axis))),
            vec2<i32>(0), vec2<i32>(params.screen.xy)-1);
        let d = textureLoad(depth_tex, at, 0);
        let uv = (vec2<f32>(at) + 0.5) * params.screen.zw;
        let other = textureLoad(layer_surface, min(vec2<i32>(uv * vec2<f32>(dims)), dims-1), 0);
        var q = from_eye(at, max(d, 1e-7));
        if (other.w > 0.0 && !direct_only_layer(other.w) && other.z < length(q)) { q = normalize(q) * other.z; }
        let v = q - (world - params.camera.xyz);
        if (dot(v, n) > 0.05) { hidden += min(0.3 / max(dot(v,v), 1e-6), 1.0); }
        valid += select(0.0, 1.0, dot(q, params.sets.xyz) - view_z > -1.0);
    }
    return select(1.0, 1.0 - min(hidden/max(valid,1.0), 1.0), valid > 0.0);
}

// A layer's ray `r` of `count` to the lamps, at pixel `hp` of the layers'
// image: x where it falls in the lamps' shares (`weighted_light`), yz on
// the lamp's disc. An ordered pattern of four by four pixels: each pixel
// has one ray in each of the shares' `count` parts, and sixteen neighbours
// fill the parts evenly between them. With the same few picks everywhere,
// each lamp held whole areas, and left a hard band where the next took
// over, or where one of its shadows fell.
fn layer_pick(hp: vec2<i32>, r: u32, count: u32) -> vec3<f32> {
    let p = vec2<u32>(hp) & vec2<u32>(3u);
    let x = p.x ^ p.y;
    let k = f32(16u * r + (((x & 1u) << 3u) | ((p.y & 1u) << 2u) | (x & 2u) | (p.y >> 1u))) + 0.5;
    return vec3<f32>(k / f32(16u * count), fract(k * vec2<f32>(0.7548777, 0.5698403)));
}

// The lamps' light on the layer at `hp`, averaged over the pixels around
// that lie on the same surface, in its half of the image (from row `top`,
// `size` pixels, `layer_row`): the pattern of `layer_pick` repeats every
// four pixels, and these weights leave nothing of it.
fn layer_lamps_at(hp: vec2<i32>, top: i32, size: vec2<i32>, layer: vec4<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    // (`AURORA_RT_AB`'s `strands` taken out: the pixel's own)
    let reach = select(2, 0, (u32(params.changes.w) & 4u) != 0u);
    let near_by = max(LAYER_REACH, 0.01 * layer.z);
    for (var y = -reach; y <= reach; y++) {
        for (var x = -reach; x <= reach; x++) {
            let q = hp + vec2<i32>(x, y);
            if (any(q < vec2<i32>(0, top)) || any(q >= size + vec2<i32>(0, top))) { continue; }
            let lamps = textureLoad(layer_lamps_tex, q, 0);
            if (lamps.a < 0.5) { continue; }
            let other = textureLoad(layer_surface, q, 0);
            if (direct_only_layer(other.w) != direct_only_layer(layer.w)) { continue; }
            let w = (1.0 - smoothstep(near_by, 2.0 * near_by, abs(other.z - layer.z)))
                * select(1.0, 0.5, abs(x) == 2) * select(1.0, 0.5, abs(y) == 2);
            sum += lamps.rgb * w;
            weights += w;
        }
    }
    if (weights < 1e-3) { return vec3<f32>(1.0); }
    return sum / weights;
}

// Whether the layer at pixel `hp` of the layers' image is seen: the view's
// own pixel there may be a nearer solid surface.
fn layer_seen(layer: vec4<f32>, px: vec2<i32>) -> bool {
    if (layer.z <= 0.0) { return false; }
    let depth = textureLoad(depth_tex, px, 0);
    return depth <= 0.0 || length(from_eye(px, depth)) + max(0.03, 0.01 * layer.z) >= layer.z;
}

// The lamps' rays from the layers, for `cs_layer_direct`.
@compute @workgroup_size(8, 8)
fn cs_layer_lamps(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<i32>(id.xy);
    let size = layer_size();
    let hp = at - vec2<i32>(0, layer_row(at));
    if (any(hp >= size)) { return; }
    let layer = layer_at(at);
    let uv = (vec2<f32>(hp) + 0.5) / vec2<f32>(size);
    let px = min(vec2<i32>(uv * params.screen.xy), vec2<i32>(params.screen.xy) - 1);
    if (!layer_seen(layer, px)) {
        textureStore(out_layer_lamps, at, vec4<f32>(0.0));
        return;
    }
    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let world = params.camera.xyz + normalize(from_eye_ndc(ndc, 0.5)) * layer.z;
    let n = mesh_normal(layer.xy);
    var near = lights_near(px, world, min(u32(params.mode.x), MAX_LIGHTS));
    var reaching = vec2<u32>(0u);
    var total = 0.0;
    // one of them has a size of its own, whatever the lamps' softness
    var sized = false;
    for (var i = next_light(&near); i < MAX_LIGHTS; i = next_light(&near)) {
        let weight = light_target(i, world, n);
        if (weight > 0.0) {
            total += weight;
            reaching = with_light(reaching, i);
            sized = sized || lights[i].apex.w > 0.0;
        }
    }
    if (total <= 0.0) {
        textureStore(out_layer_lamps, at, vec4<f32>(0.0));
        return;
    }
    glass_counted(id.xy);
    let flat = layer_flat(layer);
    let origin = ray_origin(world, flat, layer.z);
    var sent = vec3<f32>(0.0);
    var arrived = vec3<f32>(0.0);
    let count = select(1u, 4u, sized || params.tuning.x > 0.0 || countOneBits(reaching.x) + countOneBits(reaching.y) > 1u);
    let spread = (u32(params.changes.w) & 4u) == 0u;
    for (var r = 0u; r < count; r++) {
        let t = (f32(r)+0.5)/f32(count);
        let pick = select(vec3<f32>(t, t, fract(f32(r)*0.618034)), layer_pick(hp, r, count), spread);
        let i = weighted_light(pick.x, total, reaching, world, n);
        let tint = light_tint(i);
        var shift = 0.0;
        let ray = light_ray(i, origin, flat, n, pick.yz, &shift);
        sent += tint;
        arrived += tint * ray.rgb;
    }
    let lamps = select(vec3<f32>(dot(arrived,LUMA)/max(dot(sent,LUMA),1e-6)), arrived/max(sent,vec3<f32>(1e-6)), sent > vec3<f32>(0.0));
    textureStore(out_layer_lamps, at, vec4<f32>(lamps, 1.0));
}

// Where ray `r` of four to the sun starts on a layer of face `flat`, met at
// `dist` from the eye at `ndc`, a pixel of an image of `size`: four points
// over that pixel, from the eye. All from its middle, a shadow's edge went
// from pixel to pixel of the half-size image in steps.
fn layer_point(ndc: vec2<f32>, size: vec2<i32>, dist: f32, flat: vec3<f32>, r: u32) -> vec3<f32> {
    let middle = normalize(from_eye_ndc(ndc, 0.5));
    // (`AURORA_RT_AB`'s `strands` taken out: its middle)
    if ((u32(params.changes.w) & 4u) == 0u) {
        // (a turned square, clear of the pixel's rows and columns; branchless
        // select avoids a dynamically indexed local array)
        let idx = r & 3u;
        let a = select(
            select(vec2<f32>(-0.75, -0.25), vec2<f32>(0.25, -0.75), idx == 1u),
            select(vec2<f32>(0.75, 0.25), vec2<f32>(-0.25, 0.75), idx == 3u),
            idx >= 2u,
        );
        let toward = normalize(from_eye_ndc(ndc + a / vec2<f32>(size), 0.5));
        let far = dist * dot(middle, flat) / dot(toward, flat);
        // (a face seen edge on leaves the pixel)
        if (abs(far - dist) < 0.01 * dist) { return toward * far; }
    }
    return middle * dist;
}

// The layer's own face, where its rays start (object.wgsl `fs_sky_layer`).
fn layer_flat(layer: vec4<f32>) -> vec3<f32> {
    let bits = u32(abs(layer.w)) - 1u;
    return mesh_normal(vec2<f32>(f32(bits & 31u), f32((bits >> 5u) & 31u)) / 31.0);
}

// A fading surface and the background both contribute to the pixel. The
// primary mask belongs to the background. Trace the same visibility at the
// layer's own position, only where the raster pass found such a receiver.
@compute @workgroup_size(8, 8)
fn cs_layer_direct(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<i32>(id.xy);
    let size = layer_size();
    let hp = at - vec2<i32>(0, layer_row(at));
    if (any(hp >= size)) { return; }
    let layer = layer_at(at);
    let uv = (vec2<f32>(hp) + 0.5) / vec2<f32>(size);
    let px = min(vec2<i32>(uv * params.screen.xy), vec2<i32>(params.screen.xy) - 1);
    if (!layer_seen(layer, px)) {
        textureStore(layer_lighting, at, vec4<u32>(0u));
        return;
    }
    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let world = params.camera.xyz + normalize(from_eye_ndc(ndc, 0.5)) * layer.z;
    glass_counted(id.xy);
    let flat = layer_flat(layer);
    var sun = vec4<f32>(1.0);
    if (params.sun.w > 0.5) {
        sun = vec4<f32>(0.0);
        // A stationary pattern on the disc keeps fractional shadows stable
        // without mixing this receiver into the background's temporal history.
        let samples = select(1u, 4u, params.history.y > 0.0);
        var far = 0.0;
        var shift = 0.0;
        // (`glass_tally_sun`: a counted pixel's glass rides along whatever
        // the choice)
        let apart = glass_apart_sun() && !glass_counts;
        // The first two go from opposite sides of the pixel; the others only
        // where those disagree, at a shadow's edge.
        var first = vec4<f32>(0.0);
        var sent = 0u;
        for (; sent < samples; sent++) {
            let r = ((sent & 1u) << 1u) | (sent >> 1u);
            let disk = vec2<f32>((f32(r)+0.5)/f32(samples), fract(f32(r)*0.618034));
            let dir = sun_direction(params.sun.xyz, params.history.y, disk);
            var start = world;
            if (samples > 1u) { start = params.camera.xyz + layer_point(ndc, size, layer.z, flat, r); }
            glass_weighed = 0u;
            let lit = sun_ray(ray_origin(start, flat, layer.z), flat, dir, layer.z, params.history.z, params.mode.y > 0.5, apart, &far, &shift);
            glass_tally_sun(lit.w > 0.5);
            sun += lit;
            if (sent == 0u) { first = lit; }
            if (sent == 1u && all(abs(lit - first) < vec4<f32>(0.01))) { sent = 2u; break; }
        }
        sun /= f32(sent);
    }
    var lamps = vec3<f32>(1.0);
    if (params.mode.x > 0.0) { lamps = layer_lamps_at(at, layer_row(at), size, layer); }
    var ao = 1.0;
    if (!direct_only_layer(layer.w)) { ao = layer_ambient(px,world,flat); }
    textureStore(layer_lighting, at, vec4<u32>(bitcast<u32>(layer.z), pack4x8unorm(sun), pack4x8unorm(vec4<f32>(lamps,ao)), select(0u,1u,direct_only_layer(layer.w)) | ((u32(params.changes.w) & 4u) >> 1u)));
}

@compute @workgroup_size(8, 8)
fn cs_lights(@builtin(global_invocation_id) id: vec3<u32>) {
    glass_counted(id.xy);
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    // reversed depth: 0 is the sky
    if (depth <= 0.0) {
        textureStore(out_mid, pixel, vec4<u32>(0u));
        return;
    }
    let world = unproject(pixel, depth);
    let flat = normal_at(pixel, depth);
    let n = smooth_normal(pixel, flat);
    let dist = distance(world, params.camera.xyz);

    // the lights reaching the pixel, and their unshadowed light in all
    var count = 0u;
    var total = 0.0;
    let listed = min(u32(params.mode.x), MAX_LIGHTS);
    var reaching = vec2<u32>(0u);
    var near = lights_near(pixel, world, listed);
    for (var i = next_light(&near); i < MAX_LIGHTS; i = next_light(&near)) {
        let p = light_target(i, world, n);
        if (p > 0.0) {
            count += 1u;
            total += p;
            reaching = with_light(reaching, i);
        }
    }

    // this frame's light, drawn in exact proportion to its light here by a
    // sequence that visits the lights evenly from frame to frame and from a
    // pixel to its neighbours (`turn`), however many reach it: the share
    // converges as a stratified estimate, and the neighbours a pixel reuses
    // bring other lights than its own. (Candidates drawn at random among
    // them, merged with the pixel's light last frame as ReSTIR's temporal
    // reuse, gave samples that hang together from frame to frame, which the
    // history cannot average out: blotches a hand wide crawled over a still,
    // mostly shadowed floor under many lamps.)
    var chosen = 0u;
    var chosen_target = 0.0;
    if (count > 0u) {
        let at = turn(id.xy, u32(params.mode.z)) * total;
        var reached = 0.0;
        var walk = reaching;
        for (var i = next_light(&walk); i < MAX_LIGHTS; i = next_light(&walk)) {
            let p = light_target(i, world, n);
            reached += p;
            chosen = i;
            chosen_target = p;
            if (at < reached) {
                break;
            }
        }
    }
    var word = 0u;
    var w = 0.0;
    // the penumbra's width, or on a frame with no history `pack_reset`
    var found = 0u;
    if (chosen_target > 0.0) {
        // the sample's weight (ReSTIR's W), the light here in all over the
        // drawn light's
        w = total / chosen_target;
        word = chosen | MID_DRAWN;
        let origin = ray_origin(world, flat, dist);
        let at = disc_point(id.xy, u32(params.mode.z));
        // with no history (a new size, a photo's first round), `RESET_RAYS` at once, to
        // lights drawn in proportion to their light at even steps
        // (systematic sampling): what arrives of them is the share itself
        let reset = params.mode.w < 0.5;
        let rays = select(1u, RESET_RAYS, reset);
        let start = turn(id.xy, u32(params.mode.z));
        let across = pixel_width(pixel, depth);
        // which of the rays arrived and what the glass left of their light
        // (accumulated inline instead of a dynamically indexed `through[RESET_RAYS]`
        // var array, which spills 128 B to thread-private memory on Apple GPUs
        // even on non-reset frames)
        var arrived = false;
        var first_through = vec3<f32>(0.0);
        var sent = vec3<f32>(0.0);
        var got = vec3<f32>(0.0);
        var lit = 0.0;
        var penumbra = 0.0;
        // the fewest frames the share may average of a shadow found
        // (`lamp_frames`)
        var most = HISTORY;
        for (var r = 0u; r < rays; r++) {
            var to = chosen;
            if (reset) {
                to = weighted_light((f32(r) + start) / f32(RESET_RAYS), total, reaching, world, n);
            }
            var shift = 0.0;
            let ray = light_ray(to, origin, flat, n, fract(at + f32(r) * vec2<f32>(0.7548777, 0.5698403)), &shift);
            if (reset) {
                let tint = light_tint(to);
                sent += tint;
                if (ray.w < 0.0) {
                    got += tint * ray.xyz;
                    lit += dot(ray.xyz, LUMA);
                }
            } else if (ray.w < 0.0) {
                arrived = true;
                first_through = ray.xyz;
            }
            if (ray.w >= 0.0) {
                penumbra = ray.w;
                most = min(most, lamp_frames(shift, lag_penumbra(ray.w, lights[to].apex.w), across));
            }
        }
        if (most < HISTORY) {
            word |= MID_MOVING | (u32(clamp(ceil(most), 1.0, 15.0)) << MID_FRAMES);
        }
        found = bitcast<u32>(penumbra);
        if (reset) {
            // (a colour none of the lights drawn has takes the share)
            let share = lit / f32(RESET_RAYS);
            found = pack_reset(round(lit), select(vec3<f32>(share), got / max(sent, vec3<f32>(1e-6)), sent > vec3<f32>(0.0)));
        } else if (arrived) {
            word |= MID_SEEN;
            found = pack4x8unorm(vec4<f32>(first_through, 0.0));
        }
    }
    textureStore(out_mid, pixel, vec4<u32>(word, bitcast<u32>(w), found, pack2x16snorm(pack_normal(n))));
}

// The reuse (`lights_reuse`) sends the sun's further rays itself
// (`PHASE_FULL`), each pixel its own in its thread. Where those rays test
// alpha-masked faces a thread stays long in its traversal while its
// neighbours, which asked for none, wait for it: the rays then go in a pass
// of their own (rt_shadows.rs `SunMorePass` chooses, from what
// `sun_more_tally` counts). `cs_lights_ask` runs the reuse up to the
// pixel's count of them and lists them (`PHASE_ASK`, which writes no
// image); `cs_sun_more_trace` traces the list, a ray a thread, all of them
// busy; `cs_lights_reuse_list` is the reuse again, which reads what its
// rays found (`PHASE_LIST`) and so holds no ray query. The same rays, added
// in the same order: the image is the same either way.
const PHASE_FULL: u32 = 0u;
const PHASE_ASK: u32 = 1u;
const PHASE_LIST: u32 = 2u;

@compute @workgroup_size(8, 8)
fn cs_lights_reuse(@builtin(global_invocation_id) id: vec3<u32>) {
    lights_reuse(id, PHASE_FULL);
}

@compute @workgroup_size(8, 8)
fn cs_lights_reuse_list(@builtin(global_invocation_id) id: vec3<u32>) {
    lights_reuse(id, PHASE_LIST);
}

// Sun-only reuse entry points (`with_points == false`): dispatched when local
// point-light ray tracing is off so the compiler eliminates the ReSTIR
// neighbour-reuse and tint state from the register footprint.
@compute @workgroup_size(8, 8)
fn cs_lights_reuse_sun(@builtin(global_invocation_id) id: vec3<u32>) {
    lights_reuse_body(id, PHASE_FULL, false);
}

@compute @workgroup_size(8, 8)
fn cs_lights_reuse_list_sun(@builtin(global_invocation_id) id: vec3<u32>) {
    lights_reuse_body(id, PHASE_LIST, false);
}

// `PHASE_ASK`: how many further rays the pixel asks for, and whether the
// reuse came to count them at all.
var<private> reuse_asked: u32;
var<private> reuse_reached: bool;
var<workgroup> ask_count: atomic<u32>;
var<workgroup> ask_base: u32;

fn finish_ask(id: vec3<u32>, li: u32) {
    // the group's rays one after the other in the list (one add to the
    // frame's count for the group), so that the threads of a group of
    // `cs_sun_more_trace` trace from the same tile
    let asked = select(0u, reuse_asked, reuse_reached);
    let local = atomicAdd(&ask_count, asked);
    workgroupBarrier();
    if (li == 0u) {
        let total = atomicLoad(&ask_count);
        ask_base = select(0u, atomicAdd(&sun_asks[MORE_COUNT], total), total > 0u);
    }
    workgroupBarrier();
    if (!reuse_reached) {
        return;
    }
    let room = atomicLoad(&sun_asks[MORE_ROOM]);
    var n = reuse_asked;
    var first = 0u;
    if (n > 0u) {
        first = ask_base + local;
        // (a list that is full: the pixel goes without, as one the frame's
        // rays left none; rt_shadows.rs `SunList::room` leaves room for
        // twice the frame's rays, the most `sun_more_count` lets go)
        n = select(0u, min(n, room - first), first < room);
        for (var k = 0u; k < n; k++) {
            atomicStore(&sun_asks[MORE_LIST_AT + first + k], id.x | (id.y << 13u) | (k << 26u));
        }
    }
    atomicStore(&sun_asks[MORE_LIST_AT + 7u * room + id.y * u32(params.screen.x) + id.x], (first << 3u) | n);
}

@compute @workgroup_size(8, 8)
fn cs_lights_ask(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) {
        atomicStore(&ask_count, 0u);
    }
    workgroupBarrier();
    reuse_asked = 0u;
    reuse_reached = false;
    lights_reuse(id, PHASE_ASK);
    finish_ask(id, li);
}

@compute @workgroup_size(8, 8)
fn cs_lights_ask_sun(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) {
        atomicStore(&ask_count, 0u);
    }
    workgroupBarrier();
    reuse_asked = 0u;
    reuse_reached = false;
    lights_reuse_body(id, PHASE_ASK, false);
    finish_ask(id, li);
}

var<workgroup> more_total: u32;
var<workgroup> more_room: u32;

@compute @workgroup_size(64)
fn cs_sun_more_trace(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    // (the count read once a group: all the threads on one word wait on
    // one another)
    if (li == 0u) {
        more_room = atomicLoad(&sun_asks[MORE_ROOM]);
        more_total = min(atomicLoad(&sun_asks[MORE_COUNT]), more_room);
    }
    let total = workgroupUniformLoad(&more_total);
    let room = workgroupUniformLoad(&more_room);
    let j = id.x;
    if (j >= total) {
        return;
    }
    let o = atomicLoad(&sun_asks[MORE_LIST_AT + j]);
    let r = sun_more_one(vec2<u32>(o & 0x1FFFu, (o >> 13u) & 0x1FFFu), o >> 26u);
    let at = MORE_LIST_AT + room + 6u * j;
    atomicStore(&sun_asks[at], bitcast<u32>(r.sum.x));
    atomicStore(&sun_asks[at + 1u], bitcast<u32>(r.sum.y));
    atomicStore(&sun_asks[at + 2u], bitcast<u32>(r.sum.z));
    atomicStore(&sun_asks[at + 3u], bitcast<u32>(r.sum.w));
    atomicStore(&sun_asks[at + 4u], bitcast<u32>(r.near));
    atomicStore(&sun_asks[at + 5u], bitcast<u32>(r.haste));
}

// The pixel's further rays, as `cs_lights_ask` listed them: x where the
// first one's results are in `sun_asks`, y how many.
fn listed_rays(id: vec2<u32>) -> vec2<u32> {
    let room = atomicLoad(&sun_asks[MORE_ROOM]);
    let word = atomicLoad(&sun_asks[MORE_LIST_AT + 7u * room + id.y * u32(params.screen.x) + id.x]);
    return vec2<u32>(MORE_LIST_AT + room + 6u * (word >> 3u), word & 7u);
}

// `sun_more` for the `rays.y` rays that `cs_sun_more_trace` traced, read
// where it left them (`rays.x`).
fn sun_more_listed(rays: vec2<u32>, near: ptr<function, f32>, haste: ptr<function, f32>) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    for (var k = 0u; k < rays.y; k++) {
        let at = rays.x + 6u * k;
        sum += vec4<f32>(
            bitcast<f32>(atomicLoad(&sun_asks[at])),
            bitcast<f32>(atomicLoad(&sun_asks[at + 1u])),
            bitcast<f32>(atomicLoad(&sun_asks[at + 2u])),
            bitcast<f32>(atomicLoad(&sun_asks[at + 3u])),
        );
        *near = min(*near, bitcast<f32>(atomicLoad(&sun_asks[at + 4u])));
        *haste = max(*haste, bitcast<f32>(atomicLoad(&sun_asks[at + 5u])));
    }
    return sum;
}

fn lights_reuse(id: vec3<u32>, phase: u32) {
    lights_reuse_body(id, phase, true);
}

fn lights_reuse_body(id: vec3<u32>, phase: u32, with_points: bool) {
    glass_counted(id.xy);
    let pixel = vec2<i32>(id.xy);
    let size = vec2<i32>(params.screen.xy);
    if (any(pixel >= size)) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    let tinted = with_points && params.prev_camera.w > 0.5;
    if (depth <= 0.0 && phase == PHASE_ASK) {
        return;
    }
    if (depth <= 0.0) {
        textureStore(out_share, pixel, vec4<f32>(1.0, 1.0, 0.0, 0.0));
        textureStore(out_guide, pixel, vec4<f32>(0.0));
        textureStore(out_glass_history, pixel, vec4<f32>(1.0, 1.0, 1.0, 0.0));
        if (tinted) {
            textureStore(out_tint, pixel, vec4<f32>(1.0, 1.0, 1.0, 0.0));
        }
        diag_note(pixel, vec4<u32>(0u));
        return;
    }
    let world = unproject(pixel, depth);
    let listed = select(0u, min(u32(params.mode.x), MAX_LIGHTS), with_points);
    // (with no light listed, cs_lights did not run: `mid` is not read)
    var own = vec4<u32>(0u);
    var n: vec3<f32>;
    if (with_points && listed > 0u) {
        own = textureLoad(mid, pixel, 0);
        n = unpack_normal(unpack2x16snorm(own.w));
    } else {
        n = smooth_normal(pixel, normal_at(pixel, depth));
    }
    let dist = distance(world, params.camera.xyz);

    var count = 0u;
    var total = 0.0;
    // a frame's share in the history: each light's, by its light here
    var fresh = 0.0;
    // with no light reaching it, nothing to shadow
    var sample = 1.0;
    var tint = vec3<f32>(1.0);
    // whether something that moves stopped a lamp's ray here or around
    // (`MID_MOVING`): the frames the share may average of its shadow
    // (`MID_FRAMES`), and for how many more frames the history says that
    // it moved fast (`LAMP_FAST`)
    var lamp_most = HISTORY;
    var lamp_kept = 0.0;
    if (with_points) {
        var seed = pcg(id.y + pcg(id.x + pcg(u32(params.mode.z) + 0x9e3779b9u)));
        // (the count of the sun's further rays takes nothing from the lamps)
        var near = lights_near(pixel, world, select(listed, 0u, phase == PHASE_ASK));
        for (var i = next_light(&near); i < MAX_LIGHTS; i = next_light(&near)) {
            let p = light_target(i, world, n);
            if (p > 0.0) {
                count += 1u;
                total += p;
                fresh += p * light_fresh(i);
            }
        }
        if (total > 0.0 && params.mode.w < 0.5) {
            // a frame with no history: cs_lights traced its share at once
            if ((own.x & MID_DRAWN) != 0u) {
                let found = unpack_reset(own.z);
                sample = found.w;
                tint = found.xyz;
            }
        } else if (total > 0.0) {
        // the pixel's sample and its neighbours' on the same surface: their
        // light, its weight here (ReSTIR's p̂ · W) and its visibility. Kept
        // as plain locals (at most 1 + NEIGHBOURS == 5 slots) instead of
        // dynamically indexed var arrays, which spill to thread-private memory
        // on Apple GPUs.
        const NO_LIGHT: u32 = 0xFFFFFFFFu;
        var l0 = NO_LIGHT; var l1 = NO_LIGHT; var l2 = NO_LIGHT; var l3 = NO_LIGHT; var l4 = NO_LIGHT;
        var w0 = 0.0; var w1 = 0.0; var w2 = 0.0; var w3 = 0.0; var w4 = 0.0;
        var s0 = vec3<f32>(0.0); var s1 = vec3<f32>(0.0); var s2 = vec3<f32>(0.0); var s3 = vec3<f32>(0.0); var s4 = vec3<f32>(0.0);
        var a1 = 0.0; var a2 = 0.0; var a3 = 0.0; var a4 = 0.0;
        var penumbra = 0.0;
        let angle = rand(&seed) * 2.0 * PI;
        // one light: its visibility from here is the share
        let spread = neighbours();
        let around = select(spread, 0u, count == 1u);
        for (var k = 0u; k <= around; k++) {
            var q = pixel;
            var m = own;
            var far = 0.0;
            if (k > 0u) {
                // a golden-angle spiral, turned anew for each pixel and frame
                let r = REUSE_RADIUS * sqrt((f32(k) - 0.5) / f32(spread));
                let a = angle + f32(k) * 2.39996;
                q = pixel + vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * r));
                far = length(vec2<f32>(q - pixel));
                if (any(q < vec2<i32>(0)) || any(q >= size)) {
                    continue;
                }
                let dq = textureLoad(depth_tex, q, 0);
                if (dq <= 0.0) {
                    continue;
                }
                m = textureLoad(mid, q, 0);
                if (dot(n, unpack_normal(unpack2x16snorm(m.w))) < 0.9
                    || abs(dot(n, unproject(q, dq) - world)) > 0.01 + 0.005 * dist) {
                    continue;
                }
            }
            if ((m.x & MID_DRAWN) == 0u) {
                continue;
            }
            let row = m.x & 0xFFu;
            // no sample stands for more than all the light here (one drawn
            // where its light hardly reaches would, where it reaches well)
            let wt = min(light_target(row, world, n) * bitcast<f32>(m.y), total);
            let arrived = (m.x & MID_SEEN) != 0u;
            let vis = select(vec3<f32>(0.0), unpack4x8unorm(m.z).xyz, arrived);
            if (k == 0u) {
                l0 = row; w0 = wt; s0 = vis;
            } else if (k == 1u) {
                l1 = row; w1 = wt; s1 = vis; a1 = far;
            } else if (k == 2u) {
                l2 = row; w2 = wt; s2 = vis; a2 = far;
            } else if (k == 3u) {
                l3 = row; w3 = wt; s3 = vis; a3 = far;
            } else {
                l4 = row; w4 = wt; s4 = vis; a4 = far;
            }
            penumbra = max(penumbra, select(bitcast<f32>(m.z), 0.0, arrived));
            if ((m.x & MID_MOVING) != 0u) {
                lamp_most = min(lamp_most, f32((m.x >> MID_FRAMES) & 15u));
            }
        }

        // the share: the visibilities weighed by their light here. A
        // neighbour's of the light the pixel traced is another point of
        // the same penumbra within half its width; further, across a
        // sharper edge than that, the pixel's own stands for it. (A second
        // ray from here to another of the lights showed no difference, for
        // a fifth of the pass.)
        let own_light = select(NO_LIGHT, own.x & 0xFFu, (own.x & MID_DRAWN) != 0u);
        let own_seen = select(vec3<f32>(0.0), unpack4x8unorm(own.z).xyz, (own.x & MID_SEEN) != 0u);
        let pixel_size = pixel_width(pixel, depth);
        let soft = 0.5 * penumbra / max(pixel_size, 1e-6);
        var arrived = 0.0;
        var reached = 0.0;
        // the same of each colour: a sample's weight is its light's
        // luminance here, which its light's colour over its luminance
        // turns into its red, green and blue
        var arrived_by = vec3<f32>(0.0);
        var reached_by = vec3<f32>(0.0);
        if (l0 != NO_LIGHT) {
            arrived += w0 * dot(s0, LUMA);
            reached += w0;
            let by = w0 * light_tint(l0);
            arrived_by += by * s0;
            reached_by += by;
        }
        if (l1 != NO_LIGHT) {
            let v = select(s1, own_seen, l1 == own_light && a1 > soft);
            arrived += w1 * dot(v, LUMA);
            reached += w1;
            let by = w1 * light_tint(l1);
            arrived_by += by * v;
            reached_by += by;
        }
        if (l2 != NO_LIGHT) {
            let v = select(s2, own_seen, l2 == own_light && a2 > soft);
            arrived += w2 * dot(v, LUMA);
            reached += w2;
            let by = w2 * light_tint(l2);
            arrived_by += by * v;
            reached_by += by;
        }
        if (l3 != NO_LIGHT) {
            let v = select(s3, own_seen, l3 == own_light && a3 > soft);
            arrived += w3 * dot(v, LUMA);
            reached += w3;
            let by = w3 * light_tint(l3);
            arrived_by += by * v;
            reached_by += by;
        }
        if (l4 != NO_LIGHT) {
            let v = select(s4, own_seen, l4 == own_light && a4 > soft);
            arrived += w4 * dot(v, LUMA);
            reached += w4;
            let by = w4 * light_tint(l4);
            arrived_by += by * v;
            reached_by += by;
        }
        if (reached > 0.0) {
            sample = arrived / reached;
            // (a colour none of the samples' lights has takes the share)
            let has = reached_by > vec3<f32>(1e-6 * reached);
            tint = select(vec3<f32>(sample), arrived_by / max(reached_by, vec3<f32>(1e-30)), has);
        }
        }
    }

    var share = sample;
    var moment = sample * sample;
    // (a frame with no history counts as one, though it traced more: its
    // variance then comes from its neighbours, rt_denoise.wgsl; with no
    // local lights traced, share is constant 1 so its history is full and
    // cs_variance_pair skips the 7x7 spatial pass on sharp/sunlit uncovered pixels)
    var frames = select(HISTORY, 1.0, with_points);
    // the sun's light: this frame's ray, then its history
    let ray = textureLoad(sun_tex, pixel, 0);
    var sun_now = 1.0 - ray.g;
    var sun = sun_now;
    var sun_frames = 1.0;
    // how fast the fastest shadow of what stopped a ray here or around
    // moves (rt_sun_ray.wgsl `shadow_haste`), and whether it counts as one
    // that moves (`HASTE_MOVING`, `MOVING_KEPT`)
    var haste = ray.a;
    var moving = haste > HASTE_MOVING;
    // whether its shadow here is a sharp one (`SHARP_PENUMBRA`)
    var sharp = ray.g > 0.5 && unpack_penumbra(ray.b) < SHARP_PENUMBRA && !moving;
    // and for how many frames in a row its history was kept against rays
    // that all disagreed with it, and whether it was at this one
    var run = 0.0;
    var held = false;
    // and for how many more frames the history says a shadow that moves
    var kept_moving = select(0.0, MOVING_KEPT, moving);
    // and the colour the glass gives it, the same way (`glass_history`)
    var glass = vec4<f32>(textureLoad(sun_glass_now, pixel, 0).rgb, sun_now);
    // (`diag_note`'s bits and the sun's rays of this frame)
    var note = NOTE_NEW;
    var note_rays = 1.0;
    let back = history_taps(pixel, depth, world, dist, n);
    if (has_history(back)) {
        note = select(0u, NOTE_SURFACE, back.moving);
        let past = share_history(back);
        let h = past.kept;
        let sun_longest = select(HISTORY_SUN, HISTORY_MOVING, back.moving);
        if (with_points) {
            let longest = select(HISTORY, HISTORY_MOVING, back.moving);
            var kept = longest;
            if (total > 0.0) {
                kept = min(kept, total / fresh);
            }
            if (light_changed(world)) {
                kept = min(kept, params.changes.z);
            }
            if (params.history.x > 0.0) {
                kept = min(kept, params.history.x);
            }
            frames = min(h.a + 1.0, kept);
            var was_share = h.r;
            var was_tint = vec3<f32>(0.0);
            if (tinted) {
                was_tint = history_at(prev_tint, back).rgb;
            }
            if (total > 0.0 && abs(was_share - sample) > 0.002) {
                // A history this frame's rays disagree with, where something
                // that moves fast casts a lamp's shadow or just did: rays that all
                // agree around the pixel (the shadow of an avatar going by on a
                // still wall, a still floor) bring it and its tint to them at
                // once, and its length down by as much (2026-11-22, grid report
                // of beta10: the own avatar's shadow from a street lamp trailed
                // across a wall); a penumbra's mixed rays, or those of lights
                // that differ there, leave it be.
                //
                // Not where what casts stands still. A ray goes to one lamp of
                // those that reach the pixel: where one of several is hidden,
                // the few rays around the pixel all arrive on the frames none
                // of them aims at that one, which is most frames once it gives
                // less than a tenth of the light. They do not say its shadow
                // left. Brought to them, the history started again from full
                // light on those frames: the shadows of the weaker lamps came
                // out a quarter too pale, with a grain that crawled over a
                // still floor (2026-12-03, grid report: noise on the ground
                // with the local lights' shadows on).
                let range = lamp_range(pixel, size);
                lamp_most = min(lamp_most, range.most);
                if (range.lo.w <= range.hi.w && (lamp_most < LAMP_FAST || past.lamp_moving > 0.5)) {
                    let within = clamp(was_share, range.lo.w, range.hi.w);
                    frames = max(frames * (1.0 - abs(within - was_share)), 1.0);
                    was_share = within;
                    was_tint = clamp(was_tint, range.lo.rgb, range.hi.rgb);
                }
            }
            lamp_kept = max(past.lamp_moving - 1.0, 0.0);
            // (no further behind a shadow that moves than `LAMP_BEHIND` of its
            // softness: rt_denoise.wgsl pools the rays the frames lack)
            frames = min(frames, lamp_most);
            share = mix(was_share, sample, 1.0 / frames);
            moment = mix(back.moment, moment, 1.0 / frames);
            if (tinted) {
                tint = mix(was_tint, tint, 1.0 / frames);
            }
        }

        var was = h.g;
        if (past.sharp > 0.0) {
            was = sun_history_sharp(back, was);
        }
        // (a sharp shadow's, as long as `HISTORY_SHARP`: below)
        sun_frames = min(h.b + 1.0, select(sun_longest, max(sun_longest, HISTORY_SHARP), past.sharp > 0.0 && !back.moving));
        // how many of the pixel's further rays arrived, of how many
        var arrived = 0.0;
        var sent = 0.0;
        sharp = false;
        if (abs(was - sun_now) > 0.002) {
            // A history this frame's ray disagrees with. Where the rays
            // around the pixel disagree with one another it is left be: a
            // penumbra's mixed rays, a shadow's edge. Where they all agree
            // against it, it comes to them, and its length down by as
            // much, once they are too unlikely under it (`SHARP_DOUBT`).
            var lo = sun_now;
            var hi = sun_now;
            // the narrowest penumbra of what stopped a ray around
            var near = PENUMBRA_UNKNOWN;
            var count = 0u;
            for (var y = -SUN_RANGE; y <= SUN_RANGE; y++) {
                for (var x = -SUN_RANGE; x <= SUN_RANGE; x++) {
                    // every other pixel of the square: 13 rays tell a
                    // penumbra from a shadow gone as well as its 25
                    if (((x + y) & 1) != 0) {
                        continue;
                    }
                    let q = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
                    let r = textureLoad(sun_tex, q, 0);
                    let v = 1.0 - r.g;
                    count += 1u;
                    lo = min(lo, v);
                    hi = max(hi, v);
                    if (r.g > 0.5) {
                        near = min(near, unpack_penumbra(r.b));
                    }
                    haste = max(haste, r.a);
                }
            }
            moving = haste > HASTE_MOVING;
            // sharp by what the rays met; where none met anything (a
            // shadow thinner than a pixel that this frame's rays all
            // missed), as any of the history's pixels held it last frame:
            // while the view moves the shadow's own are read beside ones
            // it never touched
            sharp = select(past.sharp > 0.0, near < SHARP_PENUMBRA, near < PENUMBRA_UNKNOWN);
            // The shadow of something that moves fast (`HASTE_MOVING`), now
            // or a frame or two ago (where it just left, no ray says so any
            // more), is no sharp one: it is not where the history holds it,
            // so there is
            // nothing of it to average over many frames, and what it
            // leaves behind is not the faint line of a thin part that the
            // rays missed. Kept as a still part's, the shadow of a walking
            // avatar trailed behind it and showed each frame's edge as a
            // streak (2026-12-03, grid report).
            let stays = !moving && past.moving < 0.5;
            sharp = sharp && stays;
            var more_rays = 0u;
            var listed_more = vec2<u32>(0u);
            if (sharp && params.sun.w > 0.5) {
                if (phase == PHASE_LIST) {
                    listed_more = listed_rays(id.xy);
                    more_rays = listed_more.y;
                } else {
                    more_rays = sun_more_count(id.xy);
                }
            }
            if (phase == PHASE_ASK) {
                reuse_asked = more_rays;
                reuse_reached = true;
                return;
            }
            if (more_rays > 0u) {
                var more = vec4<f32>(0.0);
                if (phase == PHASE_LIST) {
                    more = sun_more_listed(listed_more, &near, &haste);
                } else {
                    more = sun_more(id.xy, pixel, depth, dist, more_rays, &near, &haste);
                }
                moving = haste > HASTE_MOVING;
                arrived = more.w;
                sent = f32(more_rays);
                sun_now = (sun_now + arrived) / (1.0 + sent);
                glass = vec4<f32>((glass.rgb + more.rgb) / (1.0 + sent), sun_now);
                lo = min(lo, sun_now);
                hi = max(hi, sun_now);
                sharp = (near < SHARP_PENUMBRA || near >= PENUMBRA_UNKNOWN) && !moving;
            }
            var within = clamp(was, lo, hi);
            if (within != was && !moving && past.moving < 0.5) {
                // A history outside what this frame's rays found. Rays
                // that all agree against it do not show it wrong by
                // themselves: a shadow thinner than a pixel is met by a
                // part of the rays only, and on some frames by none, and so
                // is the faint end of a penumbra. Were the history brought
                // to them then, it would start again from nothing every few
                // frames, and show as dots. So the rays are weighed against
                // the history of where each started: had it been true, a
                // ray arrived with the chance of the light it holds, and
                // was stopped with that of its shadow. A shadow that left
                // or came makes this frame's rays all but impossible, and
                // the history comes to them at once; a thin one's stay
                // likely, and it is kept.
                var likely = pow(max(was, 1e-4), arrived) * pow(max(1.0 - was, 1e-4), sent - arrived);
                let shift = nearest_tap(back) - pixel;
                count = 0u;
                for (var y = -SUN_RANGE; y <= SUN_RANGE; y++) {
                    for (var x = -SUN_RANGE; x <= SUN_RANGE; x++) {
                        if (((x + y) & 1) != 0) {
                            continue;
                        }
                        // (this frame's ray read again: kept in an array
                        // over the further rays, it cost the pass more
                        // than the read)
                        let now = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
                        let v = 1.0 - textureLoad(sun_tex, now, 0).g;
                        let q = clamp(pixel + vec2<i32>(x, y) + shift, vec2<i32>(0), size - vec2<i32>(1));
                        likely *= 1.0 - abs(v - textureLoad(prev_share, q, 0).g);
                    }
                }
                // Kept on the frames before as well: the chance is that of
                // the whole run, each of its frames taken to be as likely
                // as this one (the rays start from other points and aim at
                // other points of the sun at every frame: rt_shadows.wgsl
                // `cs_trace`, `sun_more`). The faint line a thin part that
                // moved on leaves behind is likely enough at each frame by
                // itself, and never over a few in a row; a line of sunlight
                // (or of shadow) that covers a twentieth of its pixels is
                // missed by every ray on most frames, for several running,
                // and stays. (Counting two such frames as the sign of a
                // line left behind, and halving the history at each, took
                // such a line back to nothing between the rays that met it,
                // and so did bringing a soft shadow's history to its rays
                // whenever they agreed: bright dots along a hairline of
                // sunlight under a parked vehicle, half of it missing and
                // four fifths of its light, 2026-12-03, grid report.)
                let keep = smoothstep(0.5 * SHARP_DOUBT, SHARP_DOUBT, pow(likely, 1.0 + past.run));
                within = mix(within, was, keep);
                run = select(0.0, min(past.run + 1.0, RUN_MOST), keep > 0.5);
                held = keep > 0.0;
            }
            sun_frames = max(sun_frames * (1.0 - abs(within - was)), 1.0);
            if (abs(within - was) > 0.05) {
                note |= NOTE_BROUGHT;
            }
            was = within;
        }
        note_rays = 1.0 + sent;
        note |= select(0u, NOTE_HELD, held);
        kept_moving = select(max(past.moving - 1.0, 0.0), MOVING_KEPT, moving);
        // (between pixels: the view moved)
        let most = max(max(back.weight.x, back.weight.y), max(back.weight.z, back.weight.w));
        if (!sharp) {
            sun_frames = min(sun_frames, sun_longest);
        } else {
            let drift = smoothstep(APART_STILL, APART_MOVING, 1.0 - most);
            sun_frames = min(sun_frames, mix(max(sun_longest, HISTORY_SHARP), HISTORY_SHARP_MOVING, drift));
        }
        // The shadow of what moves slowly, kept as a still one's: where
        // it is sharp, or its history was kept against the rays, over no
        // more frames than it takes to cross its own softness, so what the
        // history holds of it is never further behind than that. Within a
        // wide penumbra the rays around bound the history as they do a
        // fast shadow's, and it keeps its frames as that one does: a slow
        // shadow is never given less history than a fast one would have
        // at the same place. (One that moves fast is brought to the rays
        // above.)
        if (haste > 0.0 && !moving && (sharp || held)) {
            sun_frames = min(sun_frames, max(1.0 / haste, 1.0));
        }
        sun = mix(was, sun_now, 1.0 / sun_frames);
        sun = select(sun, round(sun), abs(sun - round(sun)) < SUN_SNAP);
        glass = glass_history(pixel, size, history_at(prev_glass, back), glass, sun_frames);
    } else if (params.mode.w > 0.5 && params.sun.w > 0.5 && uncovered_asked() > 0u) {
        // A place with no history in a frame that has one: what the view
        // just uncovered, behind an arm that moved on or a body the camera
        // went round. Its one ray says lit or dark and nothing between, and
        // the frames that follow average it in for a while: the place showed
        // as specks that the arm left behind it on the skin and that took
        // half a second to go (2026-12-06, grid report). It sends the rays
        // those frames would have, and counts them as frames, up to
        // `UNCOVERED_FRAMES`: its next ray then weighs as one of several.
        // (as many as the frame's rays leave it, `sun_uncovered_count`:
        // none, and the place is as any with no history)
        var count = 0u;
        var listed_more = vec2<u32>(0u);
        if (phase == PHASE_LIST) {
            listed_more = listed_rays(id.xy);
            count = listed_more.y;
        } else {
            count = sun_uncovered_count(id.xy, min(uncovered_asked(), UNCOVERED_RAYS));
        }
        if (phase == PHASE_ASK) {
            reuse_asked = count;
            reuse_reached = true;
            return;
        }
        if (count > 0u) {
            var near = PENUMBRA_UNKNOWN;
            var more = vec4<f32>(0.0);
            if (phase == PHASE_LIST) {
                more = sun_more_listed(listed_more, &near, &haste);
            } else {
                more = sun_more(id.xy, pixel, depth, dist, count, &near, &haste);
            }
            moving = haste > HASTE_MOVING;
            kept_moving = select(0.0, MOVING_KEPT, moving);
            sun_now = (sun_now + more.w) / (1.0 + f32(count));
            sun = sun_now;
            sun_frames = min(1.0 + f32(count), UNCOVERED_FRAMES);
            glass = vec4<f32>((glass.rgb + more.rgb) / (1.0 + f32(count)), sun_now);
            sharp = sharp && !moving;
            note_rays = 1.0 + f32(count);
        }
    }
    if (phase == PHASE_ASK) {
        return;
    }
    lamp_kept = select(lamp_kept, LAMP_MOVING_KEPT, lamp_most < LAMP_FAST);
    textureStore(out_share, pixel, vec4<f32>(share, sun, sun_frames_kept(sun_frames, sharp, run, kept_moving), share_frames_kept(frames, lamp_kept)));
    note |= select(0u, NOTE_SHADOW, kept_moving > 0.5) | select(0u, NOTE_SHARP, sharp);
    diag_note(pixel, vec4<u32>(u32(clamp(sun_frames, 0.0, 255.0)), note, u32(note_rays), u32(clamp(frames, 0.0, 255.0))));
    textureStore(out_glass_history, pixel, glass);
    textureStore(out_guide, pixel, vec4<f32>(pack_normal(n), dist, moment));
    if (tinted) {
        textureStore(out_tint, pixel, vec4<f32>(tint, 0.0));
    }
}

// What this frame's lamp rays found around `pixel` (`SUN_RANGE` each way,
// every other pixel of the square, as the sun's): the least and the most of
// what arrived of their lights' red, green and blue (0 for a ray stopped,
// what the glass left of it otherwise), and of its luminance in `w`. A
// pixel no light was drawn at counts for nothing; `lo.w > hi.w` when none
// was. A pixel's share and tint weigh rays from as far as `REUSE_RADIUS`
// (`cs_lights_reuse`): these bounds pull its history only towards what the
// rays nearest it found.
struct LampRange {
    lo: vec4<f32>,
    hi: vec4<f32>,
    // the fewest frames the share may average of the shadow of something
    // that moves, where it stopped one of the rays (`MID_FRAMES`;
    // `HISTORY` with none)
    most: f32,
};

fn lamp_range(pixel: vec2<i32>, size: vec2<i32>) -> LampRange {
    var lo = vec4<f32>(1.0e9);
    var hi = vec4<f32>(-1.0e9);
    var most = HISTORY;
    for (var y = -SUN_RANGE; y <= SUN_RANGE; y++) {
        for (var x = -SUN_RANGE; x <= SUN_RANGE; x++) {
            if (((x + y) & 1) != 0) {
                continue;
            }
            let q = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let m = textureLoad(mid, q, 0);
            if ((m.x & MID_DRAWN) == 0u) {
                continue;
            }
            let rgb = select(vec3<f32>(0.0), unpack4x8unorm(m.z).xyz, (m.x & MID_SEEN) != 0u);
            let v = vec4<f32>(rgb, dot(rgb, LUMA));
            lo = min(lo, v);
            hi = max(hi, v);
            if ((m.x & MID_MOVING) != 0u) {
                most = min(most, f32((m.x >> MID_FRAMES) & 15u));
            }
        }
    }
    return LampRange(lo, hi, most);
}

// The colour the glass gives the sun at `pixel` times its light (a stopped
// ray's is 0, rt_shadows.wgsl), and that light (a), averaged over the
// frames as the sun's shadow is (cs_lights_reuse, `frames` its length):
// its ray goes to another point of the sun's disc each frame, so a pane's
// edge is a penumbra of colour. Both are averaged alike, so that their
// ratio is the colour of the rays that arrived (`glass_of`). A history
// this frame's rays around the pixel disagree with (a pane carried off)
// comes to them at once, its length down by as much. `back` is last
// frame's where the surface stood (`history_at`), `now` this frame's ray.
fn glass_history(pixel: vec2<i32>, size: vec2<i32>, back: vec4<f32>, now: vec4<f32>, frames_in: f32) -> vec4<f32> {
    var was = back;
    var frames = frames_in;
    let d = abs(was - now);
    if (max(max(d.r, d.g), max(d.b, d.a)) > 0.002) {
        var lo = now;
        var hi = now;
        for (var y = -SUN_RANGE; y <= SUN_RANGE; y++) {
            for (var x = -SUN_RANGE; x <= SUN_RANGE; x++) {
                // (every other pixel of the square, as the sun's)
                if (((x + y) & 1) != 0) {
                    continue;
                }
                let q = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
                let v = vec4<f32>(textureLoad(sun_glass_now, q, 0).rgb, 1.0 - textureLoad(sun_tex, q, 0).g);
                lo = min(lo, v);
                hi = max(hi, v);
            }
        }
        let within = clamp(was, lo, hi);
        let m = abs(within - was);
        frames = max(frames * (1.0 - max(max(m.r, m.g), max(m.b, m.a))), 1.0);
        was = within;
    }
    return mix(was, now, 1.0 / frames);
}

// The colour the glass gives the sunlight that arrives at `pixel`: the
// glass history's colour times the light over its light, over the pixels of its 3 × 3 on the same surface, which smooths what the
// history's reprojection leaves of the rays' grain where the view moves.
// A stopped ray counting white would pale a pane's colour within the
// penumbra of another shadow; over the light, it does not count. Where
// hardly any light arrives the colour fades to 1: it lights nothing there.
fn glass_of(pixel: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(params.screen.xy);
    let centre = textureLoad(guide_now, pixel, 0);
    if (centre.z <= 0.0) {
        return vec3<f32>(1.0);
    }
    let n = unpack_normal(centre.xy);
    var colour = vec3<f32>(0.0);
    var light = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let g = textureLoad(guide_now, q, 0);
            if (g.z <= 0.0 || abs(g.z - centre.z) > 0.01 + 0.02 * centre.z || dot(n, unpack_normal(g.xy)) < 0.9) {
                continue;
            }
            let kept = textureLoad(glass_kept, q, 0);
            colour += kept.rgb;
            light += kept.a;
        }
    }
    let through = clamp(colour / max(light, 1e-4), vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(vec3<f32>(1.0), through, clamp(light * 20.0, 0.0, 1.0));
}

@compute @workgroup_size(8, 8)
fn cs_lights_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let ray = textureLoad(sun_tex, pixel, 0);
    let light = clamp(textureLoad(share_tex, pixel, 0).rg, vec2<f32>(0.0), vec2<f32>(1.0));
    let shadow = 1.0 - light.y;
    var tint = vec3<f32>(light.x);
    if (params.prev_camera.w > 0.5) {
        tint = clamp(textureLoad(tint_tex, pixel, 0).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    textureStore(out_mask, pixel, vec4<f32>(max(shadow, ray.r), tint));
    textureStore(out_glass, pixel, vec4<f32>(glass_of(pixel), 1.0));
}
