// Screen-space contact shadows of the sun (or the moon), from the
// single-sample depth prepass: a WGSL port of Bend Studio's screen space
// shadows (bend_sss_gpu.h, as shipped in Days Gone), run in the dispatches
// that contact_shadows.rs lays out. The result is the shadow in `.r` (0 lit,
// 1 in contact shadow), how far on its caster is in `.g` (1 at the end of
// the march, for the filter), and in `.b` and `.a` how much the pixel may be
// in the shade of a caster the ray passed further behind (`caster_guess`).
// A surface turned from the light takes none (`TURNED`). The filter
// (contact_shadows_filter.wgsl) softens it, and the shading combines it with
// the sun's shadow map (`contact_light` in common.wgsl).
// Every pixel of the screen is written each frame without emptying the
// target first: a wavefront writes its sky pixels lit, and `clear_light`
// the one pixel no wavefront writes, under the light's point.
//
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
//
// How it works: each workgroup is one "wavefront" of WAVE_SIZE pixels lined
// up along a ray towards the light's point on screen. Its threads read the
// depth of their pixel and of the pixels up to SAMPLE_COUNT further towards
// the light, divide them by their distance to the light point (in that
// space every ray of light is parallel), share them in workgroup memory,
// and a pixel is in shadow when one of the depths before it along the ray
// comes within a surface thickness of its own. Changes from the original:
// integer texel loads instead of a clamp-to-border sampler (outside the
// screen reads the far depth), the two ends of a wavefront placed without
// going through the light's point when it is very far off screen
// (`FAR_LIGHT`), the early-out of a whole wavefront through
// workgroup memory (no wave intrinsics in WGSL), the shadow stored rather
// than the light, no debug outputs, casters guessed as deep as they are wide
// along the ray (up to `tuning.w`) beyond the shell (`caster_guess`), a
// march stretched for a pixel near the camera (`stretch_of`), a
// longer fade of the last samples by where the ray went behind the caster
// (`length_fade`), more
// samples in a photo larger than the viewfinder (the four constants below
// replaced in a pipeline of its own, `shader_source` in contact_shadows.rs:
// the shadow keeps its length in the image), no shadow on a surface turned
// from the light (`turned_from_light`) nor from the faces of its own
// rounding (`on_rounding`), Bend's defaults otherwise
// (BilinearSamplingOffsetMode and IgnoreEdgePixels off, no precision
// offset).

struct Params {
    // x, y: the light on screen (pixels, y down), z: its depth, w: 1 when
    // the light is in front of the camera, -1 behind (LightCoordinate)
    light: vec4<f32>,
    // xy: this dispatch's first wave, relative to the light (WaveOffset);
    // z: what the diagnosis `AURORA_RT_AB` takes out, 1 for the surfaces
    // turned from the light shadowed as they were (`turned`), 2 for the
    // faces of a pixel's own rounding casting on it as they did (`beside`),
    // 4 for a caster told lit from the march's own samples (`march`)
    wave_offset: vec4<i32>,
    // x surface thickness, y bilinear threshold, z shadow contrast, w the
    // most a caster is deep, in units of surface thickness per unit of
    // reversed depth (0: Bend's shell of one unit)
    tuning: vec4<f32>,
    // The lens: xy what a pixel is of the view's width and height a metre
    // away (2 over the image's size times the projection's scale), zw the
    // pixel the camera looks along (`plane_normal`)
    lens: vec4<f32>,
    // x how deep a caster is taken to be for each pixel of its width along
    // the ray, in units of surface thickness (`sample_shadow`)
    caster: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var out_tex: texture_storage_2d<rgba8unorm, write>;

// Must match WAVE_SIZE in contact_shadows.rs.
const WAVE_SIZE: i32 = 64;
// Shadow samples per pixel: the length of the shadow in pixels. This line
// and the next three are rewritten for a photo (`shader_source`): keep them
// as they are.
const SAMPLE_COUNT: i32 = 60;
// The first samples: one of them alone can shadow the pixel.
const HARD_SHADOW_SAMPLES: i32 = 4;
// The last samples fade out, softening the end of the shadow (`length_fade`;
// Bend's are 8).
const FADE_OUT_SAMPLES: i32 = 12;
// Depth reads per thread: SAMPLE_COUNT / WAVE_SIZE + 2.
const READ_COUNT: i32 = 2;
// How many times its samples the march is long at most, in pixels, for a
// pixel near the camera (`stretch_of`), and the depth reads per thread that
// takes: STRETCH_MOST * SAMPLE_COUNT / WAVE_SIZE + 2.
const STRETCH_MOST: i32 = 5;
const READ_MOST: i32 = 6;
// A light's point further off screen than this many pixels (2^20) has its
// wavefronts placed without Bend's lerp through that point; a nearer one
// keeps Bend's arithmetic as it is. With the sun overhead and a level view
// the point is some 1e7 pixels away in a window 2048 high: f32 no longer
// holds half a pixel there, and that lerp left rows unwritten. Must match
// FAR_LIGHT in the tests of contact_shadows.rs.
const FAR_LIGHT: f32 = 1048576.0;
// Reversed depth: the far plane at 0, the near plane at 1.
const FAR_DEPTH: f32 = 0.0;
const NEAR_DEPTH: f32 = 1.0;

// What the mask holds on a surface turned from the light: no shadow nor
// guess, whose caster would be at the march's end. Must match the filter's
// `is_turned`.
const TURNED: vec4<f32> = vec4<f32>(0.0, 1.0, 0.0, 0.0);

var<workgroup> depth_data: array<f32, READ_MOST * WAVE_SIZE>;
// Bit 0: a pixel of the wavefront is not sky. Bit 1: one of them is near and
// marches in longer steps (`stretch_of`).
// Several live invocations set this concurrently. Atomic writes avoid a
// workgroup data race before the uniform load's barrier (zero at the start).
var<workgroup> any_live: atomic<u32>;

// The depths of the ray's sample at `pixel_xy`: that of its pixel (x), and
// the one it casts from (y), the further of two reads, blended on the minor
// axis of the ray unless they straddle an edge; the major axis stays on
// pixel centres.
fn read_depth(pixel_xy: vec2<f32>, x_axis_major: bool, z_sign: f32) -> vec2<f32> {
    let read_xy = vec2<i32>(floor(pixel_xy));
    let minor_axis = select(pixel_xy.x, pixel_xy.y, x_axis_major);
    let bilinear = fract(minor_axis) - 0.5;
    let bias = select(-1, 1, bilinear > 0.0);
    let offset_xy = select(vec2<i32>(bias, 0), vec2<i32>(0, bias), x_axis_major);
    let d0 = load_depth(read_xy);
    let d1 = load_depth(read_xy + offset_xy);
    // thresholds are fractions of what is left to the far plane
    let use_point_filter = abs(d0 - d1) > abs(FAR_DEPTH - d0) * params.tuning.y;
    return vec2<f32>(d0, select(d0 + abs(d0 - d1) * z_sign, d0, use_point_filter));
}

// A pixel lit, when it is on the target.
fn store_lit(p: vec2<i32>) {
    let size = vec2<i32>(textureDimensions(out_tex));
    if (all(p >= vec2<i32>(0)) && all(p < size)) {
        textureStore(out_tex, p, vec4<f32>(0.0));
    }
}

fn load_depth(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth_tex));
    if (any(p < vec2<i32>(0)) || any(p >= size)) {
        return FAR_DEPTH;
    }
    return textureLoad(depth_tex, p, 0);
}

// The pixel's side of the comparison: its own depth along the ray, made
// perspective-correct and scaled to units of surface thickness.
struct ShadowWindow {
    start: f32,
    scale: f32,
    z_sign: f32,
    // how deep a caster is taken to be, in units: `width` for each pixel of
    // its width along the ray, from 1 (Bend's shell) to `depth`
    width: f32,
    depth: f32,
    // `depth` along the march, in pixels: how far on a caster as far from
    // the pixel as that is
    far: f32,
    // how much longer the march is than its samples (`stretch_of`), and how
    // much wider each gap between two of them is than the last (`Step`)
    stretch: f32,
    wider: f32,
};

// How far the march goes at least, as a share of the greatest depth of a
// caster: 15 cm.
const REACH_LEAST: f32 = 1.25;

// How many times longer than its samples, in pixels, the march is for a pixel
// where the greatest depth of a caster is `far` pixels long: 1, more for a
// pixel near the camera.
//
// The march was as long in pixels at any distance: 9 cm at 1.2 m, and 3 cm at
// the 40 cm from which residents look at their own feet. The march then ended
// inside the toe or the claw it had met. It found it as deep as the part it
// had crossed, and the shadow came out in pieces, a dark spot for each claw
// away from it (grid report of 2026-12-27). It goes on past the few
// centimetres of a contact for what stands behind: under a low sun the shade
// between two toes is the foot's.
fn stretch_of(far: f32) -> f32 {
    return clamp(REACH_LEAST * far / f32(SAMPLE_COUNT), 1.0, f32(STRETCH_MOST));
}

// Where the march is: its sample is `at` pixels on from the first one, the
// next one `gap` further. The gap grows from sample to sample where the march
// is stretched: the first ones, which draw the contact, stay a pixel or so
// apart, and the last one is where `stretch_of` says. Kept from one to the
// next: worked out for each, it was a tenth of the pass.
struct Step {
    at: f32,
    gap: f32,
};

const FIRST_STEP: Step = Step(0.0, 1.0);

fn next_step(w: ShadowWindow, s: Step) -> Step {
    return Step(s.at + s.gap, s.gap + w.wider);
}

// How far the surface of a sample lies in front of the ray, in units: under
// 0 the ray passes in front of it.
fn before_ray(w: ShadowWindow, sample_depth: f32) -> f32 {
    return (sample_depth * w.scale - w.start) * -w.z_sign;
}

// A caster on the march's way: the samples in a row whose surface hides the
// ray from the camera.
struct Caster {
    // how many so far: its width along the ray, in pixels
    run: f32,
    // where the ray went behind it, in pixels (0 the first sample)
    entry: i32,
    // how far behind its visible face the ray went, and how close to it once
    // surely behind (a quarter of a unit, the shadow contrast), in units
    most: f32,
    least: f32,
};

// No caster on the way.
const NO_ENTRY: i32 = 1 << 20;
const NO_CASTER: Caster = Caster(0.0, 0, 0.0, 1e10);

// The caster `c` with the sample at `s`, whose surface lies `v` units in front
// of the ray (over 0).
fn with_sample(c: Caster, v: f32, s: Step) -> Caster {
    return Caster(
        c.run + s.gap,
        select(i32(s.at), c.entry, c.run > 0.0),
        max(c.most, v),
        min(c.least, max(v, 1.0 / params.tuning.z)),
    );
}

// How surely the ray went behind the caster, by how far and for how long:
// one of the first samples alone tells it, four in a row further on (Bend's
// four groups of samples, averaged).
fn caster_sure(c: Caster) -> f32 {
    let long = select(saturate(c.run * 0.25), 1.0, c.entry < HARD_SHADOW_SAMPLES);
    return saturate(c.most * params.tuning.z) * long;
}

// The shadow (0 to 1) a caster `depth` units deep lays on the pixel, by what
// the march has crossed of it. As the ray crosses a caster its shadow only
// grows: it is worked out once, where the ray comes out (or the march
// ends). Worked out at each sample it was most of the time of the pass.
//
// The far end of the depth is a slope and not a step: from full shadow at
// half the depth to none at its end. A step there is an outline of the
// caster drawn on the ground. At a depth of 1 the slope is Bend's.
fn caster_shadow(w: ShadowWindow, c: Caster, depth: f32) -> f32 {
    let inside = (depth + 1.0 - c.least) / (1.0 / params.tuning.z + 0.5 * (depth - 1.0));
    return caster_sure(c) * saturate(inside) * length_fade(f32(c.entry) / w.stretch);
}

// How deep the march takes a caster to be, in units: as deep as it is wide
// along the ray.
//
// Bend takes a shell from 0.25 to 1.75 units behind the visible face (half a
// percent of the distance to a unit: 8 mm at 1.5 m). What is seen of a
// caster is its near side alone, and a ray that goes under a toe, a hoof or
// a shoe is further behind that side than the shell as soon as it enters:
// the ground took a band in the shape of the toes' outline, with a lit gap
// between the toes and the band (issue 988, and the grid report of
// 2026-12-27). One depth a pixel does not say how deep a thing is, but the
// march sees how wide: a foot is about as deep as it is wide, a post or a
// strap is not (the rule of the thick casters of pull request 3336, by
// anne-skydancer). The closest the ray came is held against the width crossed
// since: the ray that enters deep is told once the march has seen the caster
// whole.
fn caster_depth(w: ShadowWindow, c: Caster) -> f32 {
    return clamp(c.run * w.width, 1.0, w.depth);
}

// How much of a contact the caster is (0 to 1), by how far on it is, from
// `near` to `away` times the greatest depth of a caster (12 cm). What the
// shadow map misses is the last few centimetres before a contact, which its
// texels and its margins take away. A shadow from further off it has, soft,
// and the march reaches a part of it only: darkened, that part stood out, an
// oval on a hip cut out of the wide faint shadow of the arm beside it (the
// same report, and the demo's avatar).
fn contact(w: ShadowWindow, c: Caster, near: f32, away: f32) -> f32 {
    return 1.0 - smoothstep(near, away, f32(c.entry + 1) / w.far);
}

// The shadow (0 to 1) the march is sure of, whatever the map says: the ray
// went into the caster's shell, near the pixel (3 to 6 cm), or into its body,
// nearer still (1.2 to 3 cm). Further off, a ray that misses a caster by less
// than the shell, behind its edge, is told by the map alone.
//
// A shell is thinner the nearer the camera: 8 mm at 1.5 m, 2 mm at 40 cm,
// where the ground between a claw or a tip of fur and its shadow stayed lit;
// it is SHELL_LEAST deep at least. And a map that is lit right under a small
// toe, which its texels miss, left holes in the shadow there: so near, a
// caster is taken for as deep as it is wide without asking the map. A little
// less than for the guess (SURE_DEPTH): nothing takes back what is too much.
fn caster_contact(w: ShadowWindow, c: Caster) -> f32 {
    let least = max(1.0, SHELL_LEAST * w.depth);
    let shell = caster_shadow(w, c, least) * contact(w, c, 0.25, 0.5);
    let body = caster_shadow(w, c, max(SURE_DEPTH * caster_depth(w, c), least)) * contact(w, c, 0.1, 0.25);
    return max(shell, body);
}

// The least the shell is deep, as a share of the greatest depth of a caster:
// 1.8 cm, full over half of it.
const SHELL_LEAST: f32 = 0.15;
// How much of its guessed depth a caster near the pixel surely has: about its
// width (1.2 times: contact_shadows.rs `DEPTH_FOR_WIDTH`).
const SURE_DEPTH: f32 = 0.75;

// How much the pixel may be in the shade of a caster the march is not sure
// of (0 to 1): x if the ray went through it, were it as deep as it is wide,
// y if it went by further behind. The shadow map settles both (common.wgsl
// `contact_light`): its texels are coarse, but it knows the ground under a
// paw from the ground behind a thin panel. From twice `depth` on it is
// another place, and the further along the march (and past 4 to 8 cm), the
// less they say: no corner where the march ends.
fn caster_guess(w: ShadowWindow, c: Caster) -> vec2<f32> {
    let along = f32(c.entry + 1) / (f32(SAMPLE_COUNT) * w.stretch);
    let beyond = caster_sure(c) * saturate(c.run * 0.25) * saturate(2.0 - c.least / w.depth) * (1.0 - along * along * along * along);
    return vec2<f32>(caster_shadow(w, c, caster_depth(w, c)), beyond) * contact(w, c, 0.35, 0.7);
}

// What is left of the shadow of a caster met at sample `i`: all until the
// last FADE_OUT_SAMPLES, then less and less, so that a shadow longer than the
// march melts into the shadow map's, which carries it on, instead of ending
// on a line.
fn length_fade(i: f32) -> f32 {
    let t = max(i + 1.0 - f32(SAMPLE_COUNT - FADE_OUT_SAMPLES), 0.0) / f32(FADE_OUT_SAMPLES + 1);
    return 1.0 - t * t * (3.0 - 2.0 * t);
}

// How far off the pixel's plane a side's two neighbours may lie and still
// be that plane, as a share of the depth left to the far plane: 0.1 %, 3 mm
// at 3 m. Across the pixels of one plane the depth is affine and they lie
// on it to the last bits; a strand or another object beside the pixel is
// further off than this.
const OWN_PLANE: f32 = 0.001;

// The slope of the depth at a pixel along one axis, per pixel (x), and
// whether it is its own surface's (y: 1). `b1` and `b2` are the depths one
// and two pixels before it, `a1` and `a2` after it: the side whose two
// neighbours lie on a plane with the pixel carries that plane on to it,
// 2 x d1 - d2 = depth, where a side across an edge or a crease does not
// (rt_view.wgsl `normal_at`, the test of atyuwen's "Accurate normal
// reconstruction from depth buffer", 2021). A neighbour in the sky or off
// the image follows no surface.
fn own_slope(depth: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> vec2<f32> {
    let before = select(abs(2.0 * b1 - b2 - depth), 1e10, b1 == FAR_DEPTH || b2 == FAR_DEPTH);
    let after = select(abs(2.0 * a1 - a2 - depth), 1e10, a1 == FAR_DEPTH || a2 == FAR_DEPTH);
    let slope = select(a1 - depth, depth - b1, before < after);
    let own = min(before, after) <= OWN_PLANE * abs(FAR_DEPTH - depth);
    return vec2<f32>(slope, select(0.0, 1.0, own));
}

// Which side of the light the surface under a sample of the march is on,
// told from the march's own samples, as it was until 2026-12-13: 1 facing
// it, 2 turned from it, 0 unknown. `depth` is the sample's depth, `d1` and
// `d2` those of the next two samples towards the light, `to_light` how many
// samples on the light's point is (negative: behind the march). Wrong
// where the surface slopes across the march: the samples sit on pixel
// centres, up to half a pixel off the march's line, so their slope is the
// surface's along the image's major axis alone, and what is left of the
// plane's depth at the light's point is the small difference of two large
// terms. A facet of a far dome's wall, turned from the light, came out
// lit, and cast a hatched band on the next one (`on_rounding`). Kept for
// `AURORA_RT_AB`'s `march` alone, which takes the fix out.
const SIDE_LIT: i32 = 1;
const SIDE_TURNED: i32 = 2;

fn march_side(depth: f32, d1: f32, d2: f32, to_light: f32) -> i32 {
    if (abs(2.0 * d1 - d2 - depth) > OWN_PLANE * abs(FAR_DEPTH - depth)) {
        return 0;
    }
    let apart = (params.light.z - depth) + (d1 - depth) * to_light;
    let z_sign = select(1.0, -1.0, NEAR_DEPTH > FAR_DEPTH);
    return select(SIDE_LIT, SIDE_TURNED, apart * params.light.w * z_sign > 0.0);
}

// The plane of the surface under pixel `p`, of depth `depth`: the slopes
// of its depth per pixel (xy), and whether it has one of its own to follow
// (z: 1; 0 for a strand, a corner). Eight reads.
fn own_plane(p: vec2<i32>, depth: f32) -> vec3<f32> {
    let x = own_slope(
        depth,
        load_depth(p - vec2<i32>(1, 0)),
        load_depth(p - vec2<i32>(2, 0)),
        load_depth(p + vec2<i32>(1, 0)),
        load_depth(p + vec2<i32>(2, 0)),
    );
    let y = own_slope(
        depth,
        load_depth(p - vec2<i32>(0, 1)),
        load_depth(p - vec2<i32>(0, 2)),
        load_depth(p + vec2<i32>(0, 1)),
        load_depth(p + vec2<i32>(0, 2)),
    );
    return vec3<f32>(x.x, y.x, x.y * y.y);
}

// Whether the surface under pixel `p`, of depth `depth` and plane `plane`
// (`own_plane`, one of its own), is turned from the light: the ray from it
// to the light goes behind its own plane. Bend's
// march then finds that surface itself in front of the ray, a few pixels
// on, and calls it a caster. On a flat-shaded mesh nothing shows, the
// shading gives such a face no light to lose; on a rounded one the smooth
// normal still lights the faces just past the edge of shade, and each came
// out dark as a whole: a stepped edge along the triangles of an avatar's
// chest, of a dress, of a column (2026-12-07, demo `AURORA_DEMO_SHEER`).
// The shading's own N.L is what darkens a surface turned from the light,
// as under the shadow maps, whose biases leave it out, and under the traced
// sun (rt_common.wgsl `shadows`); what stands between such a pixel and the
// light casts on it there.
//
// In the image, depth included, a ray of light is a straight line to the
// light's point and a plane is a plane: the ray's depth one step towards
// that point, less the plane's there, says which side of the plane the ray
// leaves on. A pixel with no plane of its own keeps its shadow as Bend
// found it. The plane is read only for a pixel found in shadow: most of
// the screen has none.
fn turned_from_light(p: vec2<i32>, depth: f32, plane: vec3<f32>) -> bool {
    let to_light = params.light.xy - (vec2<f32>(p) + 0.5);
    let apart = (params.light.z - depth) - dot(plane.xy, to_light);
    // (towards the light is away from its point when it is behind the
    // camera; nearer is the greater depth when it is reversed)
    let z_sign = select(1.0, -1.0, NEAR_DEPTH > FAR_DEPTH);
    return apart * params.light.w * z_sign > 0.0;
}

// How far two faces may be turned from each other and still be one rounded
// surface: 30 degrees, the usual limit under which a mesh's faces are
// shaded smooth. Its cosine, and its sine: a face the light reaches at less
// than that is the only one whose neighbours on the rounding can be turned
// from the light.
const ROUNDING_COS: f32 = 0.8660254;
const ROUNDING_SIN: f32 = 0.5;

// The normal of the surface under pixel `p`, of depth `depth` and plane
// `plane`, in the camera's space mirrored (the same for every pixel and
// for `light_way`, so their dot products are the true ones), pointing away
// from the camera, not normalised. A point `z` metres away along the ray of
// a pixel `u` from the axis is z x (u x lens.xy, 1) and its reversed depth
// near / z: a plane N.X = near has the depth N.(u x lens.xy, 1), affine in
// the pixel, so the slopes over the lens are N's first two parts and the
// plane's depth on the axis its third (an infinite reversed projection:
// contact_shadows.rs `occluder_units`).
fn plane_normal(p: vec2<i32>, depth: f32, plane: vec3<f32>) -> vec3<f32> {
    let from_axis = vec2<f32>(p) + 0.5 - params.lens.zw;
    return vec3<f32>(plane.xy / params.lens.xy, depth - dot(plane.xy, from_axis));
}

// The direction of the light's point from the camera, in the space of
// `plane_normal`: the light's way, or its opposite.
fn light_way() -> vec3<f32> {
    return normalize(vec3<f32>((params.light.xy - params.lens.zw) * params.lens.xy, 1.0));
}

// Whether the sample at `at` (pixels) lies on the rounding of a pixel
// whose normal is `n` (`plane_normal`, normalised): a face turned from the
// light, within `ROUNDING_COS` of the pixel's own. A rounded surface seen
// from its hollow side (a dome from inside, a fold, a dip of the ground)
// is drawn as flat faces: where the light grazes it, the face next to the
// pixel's, a few degrees further round, is already turned from the light,
// and the pixel's ray goes behind it at once. Bend's march called it a
// caster: a dark line a few pixels wide along each such face, dashes and
// saw teeth along the edge of shade (2026-12-08, a sculpted dome seen from
// inside, demo `AURORA_DEMO_DOME`). The surface that is rounded there lets
// the ray leave it; and a one-sided face casts only from its side turned
// to the light, as in the shadow maps and under the traced sun
// (object.wgsl `fs_shadow`, rt_common.wgsl `SHADOW_CULL`), which the face
// the camera sees, turned from the light, is not. A steeper wall turned
// from the light, a shoe's side on the ground, stands for the body behind
// it and keeps its shadow; so does every face the light reaches, however
// near the pixel's own plane (a book's cover on a table). The most this
// leaves lit is a pixel the light reaches at less than 30 degrees, at the
// foot of a ramp of less than that turned from it. Nine reads, for the
// first sample that shadows such a pixel only.
fn on_rounding(at: vec2<f32>, n: vec3<f32>) -> bool {
    let q = vec2<i32>(floor(at));
    let depth = load_depth(q);
    let plane = own_plane(q, depth);
    if (plane.z < 0.5 || !turned_from_light(q, depth, plane)) {
        return false;
    }
    return dot(normalize(plane_normal(q, depth, plane)), n) >= ROUNDING_COS;
}

fn isign(v: vec2<i32>) -> vec2<i32> {
    return vec2<i32>(select(select(0, -1, v.x < 0), 1, v.x > 0), select(select(0, -1, v.y < 0), 1, v.y > 0));
}

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) tid: u32) {
    // ---- ComputeWavefrontExtents
    var xy = vec2<i32>(group.yz) * WAVE_SIZE + params.wave_offset.xy;
    let light_xy = floor(params.light.xy) + 0.5;
    let light_xy_fraction = params.light.xy - light_xy;
    let reverse_direction = params.light.w > 0.0;
    let sign_xy = isign(xy);
    let horizontal = abs(xy.x + sign_xy.y) < abs(xy.y - sign_xy.x);
    let axis = vec2<i32>(select(0, sign_xy.y, horizontal), select(-sign_xy.x, 0, horizontal));
    xy = axis * i32(group.x) + xy;
    let xy_f = vec2<f32>(xy);
    let x_axis_major = abs(xy_f.x) > abs(xy_f.y);
    let major_axis = select(xy_f.y, xy_f.x, x_axis_major);
    let major_axis_start = abs(major_axis);
    let major_axis_end = abs(major_axis) - f32(WAVE_SIZE);
    var ma_light_frac = select(light_xy_fraction.y, light_xy_fraction.x, x_axis_major);
    ma_light_frac = select(ma_light_frac, -ma_light_frac, major_axis > 0.0);
    var start_xy = xy_f + light_xy;
    var end_xy = mix(params.light.xy, start_xy, (major_axis_end + ma_light_frac) / (major_axis_start + ma_light_frac));
    if (any(abs(params.light.xy) > vec2<f32>(FAR_LIGHT))) {
        // the wave's first pixel, its centre found in integers, and its
        // last one a wave's step from it, taken from the offset to the light
        start_xy = vec2<f32>(xy + vec2<i32>(floor(params.light.xy))) + 0.5;
        end_xy = start_xy - (xy_f - light_xy_fraction) * (f32(WAVE_SIZE) / (major_axis_start + ma_light_frac));
    }
    let xy_delta = start_xy - end_xy;
    let thread_step = f32(tid ^ select(u32(WAVE_SIZE - 1), 0u, reverse_direction));
    var pixel_xy = mix(start_xy, end_xy, thread_step / f32(WAVE_SIZE));
    let first_xy = pixel_xy;
    let pixel_distance = major_axis_start - thread_step + ma_light_frac;

    // ---- the depths along the ray
    let direction = -params.light.w;
    let z_sign = select(1.0, -1.0, NEAR_DEPTH > FAR_DEPTH);
    var sampling_depth: array<f32, READ_COUNT>;
    var shadowing_depth: array<f32, READ_COUNT>;
    var sample_distance: array<f32, READ_COUNT>;
    let write_xy = vec2<i32>(floor(pixel_xy));
    for (var i = 0; i < READ_COUNT; i++) {
        let read = read_depth(pixel_xy, x_axis_major, z_sign);
        // the pixel starts at its own depth and casts from the further of
        // its two reads (BilinearSamplingOffsetMode off)
        sampling_depth[i] = read.x;
        shadowing_depth[i] = read.y;
        sample_distance[i] = pixel_distance + f32(WAVE_SIZE * i) * direction;
        pixel_xy += xy_delta * direction;
    }
    let depth_thickness_scale = abs(FAR_DEPTH - sampling_depth[0]);
    // the greatest depth of a caster along the image, in pixels (a surface
    // thickness is as many pixels at any distance), and how much longer than
    // its samples the march is (no guess: no limit and Bend's march)
    let guessed = params.tuning.w > 0.0;
    let far = select(1e10, params.tuning.w * sampling_depth[0] * params.tuning.x / params.lens.y, guessed);
    let stretch = select(1.0, stretch_of(far), guessed);

    // ---- early out of a wavefront with nothing but sky (DepthBounds 0, 1),
    // its pixels lit
    let skip_pixel = sampling_depth[0] >= NEAR_DEPTH || sampling_depth[0] <= FAR_DEPTH;
    if (!skip_pixel) {
        atomicOr(&any_live, select(1u, 3u, stretch > 1.0));
    }
    let live = workgroupUniformLoad(&any_live);
    if (live == 0u) {
        store_lit(write_xy);
        return;
    }

    // ---- share the depths, made perspective-correct towards the light
    for (var i = 0; i < READ_COUNT; i++) {
        var stored_depth = (shadowing_depth[i] - params.light.z) / sample_distance[i];
        if (i != 0) {
            // reads that overshoot the light point are ignored
            stored_depth = select(1e10, stored_depth, sample_distance[i] > 0.0);
        }
        depth_data[i * WAVE_SIZE + i32(tid)] = stored_depth;
    }
    if ((live & 2u) != 0u) {
        // a pixel of the wavefront looks further on than these
        for (var i = READ_COUNT; i < READ_MOST; i++) {
            let at = pixel_distance + f32(WAVE_SIZE * i) * direction;
            let stored_depth = (read_depth(pixel_xy, x_axis_major, z_sign).y - params.light.z) / at;
            depth_data[i * WAVE_SIZE + i32(tid)] = select(1e10, stored_depth, at > 0.0);
            pixel_xy += xy_delta * direction;
        }
    }
    workgroupBarrier();
    if (skip_pixel) {
        store_lit(write_xy);
        return;
    }

    let start_depth = (sampling_depth[0] - params.light.z) / sample_distance[0];
    let sample_index = i32(tid) + 1;
    // the shadowing window, in units of SurfaceThickness of the depth left
    // to the far plane (at least one pixel near the light point)
    let depth_scale = min(sample_distance[0] + direction, 1.0 / params.tuning.x) * sample_distance[0] / depth_thickness_scale;
    let window = ShadowWindow(
        start_depth * depth_scale,
        depth_scale,
        z_sign,
        params.caster.x,
        max(1.0, params.tuning.w * sampling_depth[0]),
        far,
        stretch,
        2.0 * (stretch - 1.0) / f32(SAMPLE_COUNT),
    );
    // the darkest of the casters on the way, and the first that shadows the
    // pixel at all: its ray went behind it entry + 1 pixels on towards the
    // light (every thread walks the whole ray: one that stopped early would
    // hold up its neighbours)
    var result = 0.0;
    var guess = vec2<f32>(0.0);
    var turned = false;
    var entry = NO_ENTRY;
    var caster = NO_CASTER;
    var s = FIRST_STEP;
    for (var i = 0; i < SAMPLE_COUNT; i++) {
        let v = before_ray(window, depth_data[sample_index + i32(s.at)]);
        if (v > 0.0) {
            caster = with_sample(caster, v, s);
        }
        s = next_step(window, s);
        if (caster.run > 0.0 && (v <= 0.0 || i == SAMPLE_COUNT - 1)) {
            let g = caster_guess(window, caster);
            result = max(result, caster_contact(window, caster));
            guess = max(guess, g);
            entry = select(entry, min(entry, caster.entry), max(g.x, g.y) > 0.0);
            caster = NO_CASTER;
        }
    }
    if (entry < NO_ENTRY && (params.wave_offset.z & 1) == 0) {
        let plane = own_plane(write_xy, sampling_depth[0]);
        if (plane.z > 0.5) {
            if (turned_from_light(write_xy, sampling_depth[0], plane)) {
                result = 0.0;
                guess = vec2<f32>(0.0);
                turned = true;
            } else if ((params.wave_offset.z & 2) == 0) {
                let n = normalize(plane_normal(write_xy, sampling_depth[0], plane));
                if (abs(dot(n, light_way())) <= ROUNDING_SIN) {
                    // a face the light reaches casts whatever its place:
                    // told by the plane read round the sample
                    // (`on_rounding`), not from the march's own samples
                    // (`march_side`, the diagnosis's `march`)
                    var side = 0;
                    if ((params.wave_offset.z & 4) != 0) {
                        let ahead = sample_distance[0] + f32(entry + 1) * direction;
                        side = march_side(
                            depth_data[sample_index + entry] * ahead + params.light.z,
                            depth_data[sample_index + entry + 1] * (ahead + direction) + params.light.z,
                            depth_data[sample_index + entry + 2] * (ahead + 2.0 * direction) + params.light.z,
                            ahead * direction,
                        );
                    }
                    let step = xy_delta * (direction / f32(WAVE_SIZE));
                    if (side != SIDE_LIT && on_rounding(first_xy + step * f32(entry + 1), n)) {
                        // the march again, without the faces of the pixel's
                        // own rounding. Samples that hide the ray one after
                        // the other are one face, or faces that follow each
                        // other round: the first is read for them all
                        let skipped = entry;
                        result = 0.0;
                        guess = vec2<f32>(0.0);
                        entry = NO_ENTRY;
                        s = FIRST_STEP;
                        for (var i = 0; i < SAMPLE_COUNT; i++) {
                            let v = before_ray(window, depth_data[sample_index + i32(s.at)]);
                            if (v > 0.0) {
                                caster = with_sample(caster, v, s);
                            }
                            s = next_step(window, s);
                            if (caster.run > 0.0 && (v <= 0.0 || i == SAMPLE_COUNT - 1)) {
                                let g = caster_guess(window, caster);
                                let own = caster.entry == skipped || (max(g.x, g.y) > 0.0 && on_rounding(first_xy + step * f32(caster.entry + 1), n));
                                if (!own) {
                                    result = max(result, caster_contact(window, caster));
                                    guess = max(guess, g);
                                    entry = select(entry, min(entry, caster.entry), max(g.x, g.y) > 0.0);
                                }
                                caster = NO_CASTER;
                            }
                        }
                    }
                }
            }
        }
    }
    let size = vec2<i32>(textureDimensions(out_tex));
    if (all(write_xy >= vec2<i32>(0)) && all(write_xy < size)) {
        // how far on the caster is, for the filter's softness (in pixels,
        // whose edges are at their widest well before its end)
        let gap = select(0.0, min(f32(entry + 1) / f32(SAMPLE_COUNT), 0.98), entry < NO_ENTRY);
        textureStore(out_tex, write_xy, select(vec4<f32>(result, gap, guess), TURNED, turned));
    }
}

// The pixel under the light's point, which no wavefront writes, lit (one
// invocation). Emptying the whole target first instead took 0.02 ms of the
// pass's 0.25 at 1920 x 1080 (demo plaza, RTX 4090).
@compute @workgroup_size(1, 1, 1)
fn clear_light() {
    let p = floor(params.light.xy);
    if (all(p >= vec2<f32>(0.0)) && all(p < vec2<f32>(textureDimensions(out_tex)))) {
        store_lit(vec2<i32>(p));
    }
}

// Every pixel lit, for `AURORA_CONTACT_VARIANT=skip`, which dispatches no
// wavefront (wgpu's clear_texture needs a device feature).
@compute @workgroup_size(8, 8, 1)
fn clear(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_tex);
    if (id.x < size.x && id.y < size.y) {
        textureStore(out_tex, vec2<i32>(id.xy), vec4<f32>(0.0));
    }
}
