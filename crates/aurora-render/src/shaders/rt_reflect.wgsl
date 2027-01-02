// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl
//     Copyright (C) 2007-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Ray-traced reflections of the main view (rt_shadows.rs `Reflect`): one
// mirror ray per pixel close to a mirror (`TRACED_ROUGH_MAX`), through
// the scene's and the posed faces' acceleration structures, nearest hit;
// and for the rougher ones, to a roughness of `GLOSS_ROUGH_MAX`, a ray
// spread as their roughness spreads the light, kept from frame to frame and
// filtered (`cs_gloss`, below).
// A hit the view sees takes its lit colour from the scene copy; one it does
// not see is shaded here (`hit_view`), and the two are mixed where the view
// half sees it: at the screen's edges and where the depth there leaves the
// hit, so that no line runs between them. ssr.wgsl's `fs_ssr_rt` blends the
// result with SSR's weights; a miss (alpha 0) leaves the probes' reflection.
// The hit shaded here takes the point lights too (rt_light.wgsl `hit_direct`:
// a shadow ray to each that counts, where the view traces their shadows),
// and where it is itself a mirror the ray goes on from it once (`hit_sent`,
// `BOUNCES`).
// Not yet: the projectors, and the materials' maps past the base colour
// and a PBR face's packed one (`pbr_orm`).

// After rt_common.wgsl, rt_view.wgsl, rt_light.wgsl, rt_probes.wgsl,
// rt_history.wgsl and wgpu_ray_query's enable (rt_shadows.rs `source`).

struct Params {
    // This frame's projection, with the jitter the depth prepass was drawn
    // with, and its inverse.
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    // xyz the eye, w 1 when `motion_tex` is the prepass's and not a black
    // stand-in, 2 when its motion is not read (a photo).
    camera: vec4<f32>,
    lit: HitLight,
    // width, height, 1 / width, 1 / height
    screen: vec4<f32>,
    // x: the rays' reach (m), y: 1 when the avatars' top level is traced,
    // z: the point lights (`lights`), w: 1 when their shadows are traced.
    mode: vec4<f32>,
    // `cs_gloss`: last frame's projection and eye; w: 0 when no hit takes
    // the scene copy's colour (AURORA_RT_REFLECT_OWN: `seen`), 1 otherwise.
    prev_clip_from_world: mat4x4<f32>,
    // This frame's clip space to last frame's, each with its jitter
    // (rt_shadows.rs `prev_clip_from_clip`): where the glossy history is
    // read (rt_history.wgsl `prev_pixel_through`).
    prev_clip_from_clip: mat4x4<f32>,
    // The same without either frame's jitter (as rt_gi.wgsl's): where the
    // mirror rays' memory is read (`mirror_kept`). A still view reads its
    // own pixel there, whose frames then add up to the mean over the
    // pixel's width; read as last frame was drawn, a fraction of a pixel
    // aside at each frame, it would spread over its neighbours.
    still_clip_from_clip: mat4x4<f32>,
    // x: 1 for the history read at its old place (rt_shadows.rs `ab_off`:
    // the diagnosis `AURORA_RT_AB`), y: 1 for the mirror rays without their
    // memory (`ab_steady_off`), zw: the steps of the G-buffer's fourth channel
    // (`metal_of`)
    ab: vec4<f32>,
    prev_camera: vec4<f32>,
    // half resolution: width, height; z: the frame's number, w: the frames
    // the glossy history averages at most.
    half: vec4<f32>,
    // x: 1 when last frame's glossy history is valid, y: the rays of a
    // glossy pixel this frame, z: 1 when a PBR face's occlusion counts
    // (AURORA_PBR_OCCLUSION, as the frame's `sky_ll.z`), w: the most frames
    // the history may average whatever else says, 0 for no such cap
    // (AURORA_RT_RAW, rt_shadows.rs `history_cap`).
    gloss: vec4<f32>,
    // (rt_history.wgsl `light_changed`, which the glossy history does not
    // ask: a reflection shows the light of what it meets, not the pixel's)
    changed: array<vec4<f32>, 8>,
    changes: vec4<f32>,
    // x: the indirect light's strength, as the view's pixels take it
    // (Indirect light intensity: rt_gi.wgsl `half.z`), y: 1 where they take
    // the larger of that light and the probes' (RtTuning::larger_bounce),
    // z: 1 when `shown_ao` holds the view's occlusion, w: 1 when
    // `shown_light` holds its traced indirect light.
    indirect: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
// oct normal xy, roughness, metallic (`metal_of`; the G-buffer ssr.wgsl reads)
@group(0) @binding(2) var gbuf_tex: texture_2d<f32>;
// the lit scene before its blended faces (the scene copy)
@group(0) @binding(3) var scene_tex: texture_2d<f32>;
@group(0) @binding(4) var scene_tlas: acceleration_structure;
@group(0) @binding(5) var posed_tlas: acceleration_structure;
@group(0) @binding(6) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<storage, read> lights: array<Light>;
// the depth prepass's normals and motion (rt_history.wgsl): xy the mesh's
// smooth normal (rt_view.wgsl `mesh_normal`)
@group(0) @binding(8) var motion_tex: texture_2d<f32>;
// `cs_reflect`: the base colour of a metal pixel (`base_under`)
@group(0) @binding(9) var out_base: texture_storage_2d<rgba8unorm, write>;
// `cs_gloss`, at half resolution: last frame's glossy history (a its
// frames; rgb its mean, which `prev_fed` has once filtered), its guide
// (rt_denoise.wgsl) and the share of its rays that met something, and this
// frame's
@group(0) @binding(10) var prev_color: texture_2d<f32>;
@group(0) @binding(11) var prev_guide: texture_2d<f32>;
@group(0) @binding(12) var out_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var out_guide: texture_storage_2d<rgba16float, write>;
@group(0) @binding(14) var prev_fed: texture_2d<f32>;
@group(0) @binding(15) var prev_cover: texture_2d<f32>;
@group(0) @binding(16) var out_cover: texture_storage_2d<r32float, write>;
// `cs_gloss_filter`: the history filtered (rt_denoise.wgsl), its guide and
// its cover, and the full resolution result (rgb, and the cover in a)
@group(0) @binding(17) var gloss_color: texture_2d<f32>;
@group(0) @binding(18) var gloss_guide: texture_2d<f32>;
@group(0) @binding(19) var gloss_cover: texture_2d<f32>;
@group(0) @binding(20) var out_gloss: texture_storage_2d<rgba16float, write>;
// the reflection probes, for the hits the view does not show (rt_probes.wgsl)
@group(0) @binding(21) var<storage, read> probe_set: ProbeSet;
@group(0) @binding(22) var probe_tex: texture_cube_array<f32>;
@group(0) @binding(23) var probe_sampler: sampler;
@group(0) @binding(24) var probe_irr_tex: texture_cube_array<f32>;
// the weather's memory, for the snow lying where a ray lands (rt_snow.wgsl)
@group(0) @binding(25) var snow_memory: texture_2d<f32>;
// `cs_reflect`: last frame's mirror reflection (`out_tex` then), rgb, and in
// a its surface's distance from that frame's eye plus 1, 0 without a hit
@group(0) @binding(26) var kept_tex: texture_2d<f32>;
// what the view's pixels take this frame, for the hits beside them
// (`beside`): the traced indirect light (common.wgsl `il_tex`: rgb the
// bounced light at the user's strength, a the sky's share) and the ambient
// occlusion in r (`ao_tex`)
@group(0) @binding(27) var shown_light: texture_2d<f32>;
@group(0) @binding(28) var shown_ao: texture_2d<f32>;
// What the view shows beside each mirror hit, at half resolution
// (`beside_packed`): what `cs_beside` and each pass of its smoothing write,
// and what the next one, then the mirror rays, read.
@group(0) @binding(29) var out_beside: texture_storage_2d<rgba32uint, write>;
@group(0) @binding(30) var beside_tex: texture_2d<u32>;

fn oct_decode(e_in: vec2<f32>) -> vec3<f32> {
    let e = e_in * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// The scene copy's colour where the view sees `p`, a point of a surface
// facing `n` (rgb), and how surely it sees it (a): 0 off screen or behind
// something else, 1 on it, between the two over the screen's last twentieth
// and where the depth leaves `p`. The four pixels around `p` are weighed as
// a texture filter would, each by whether it shows `p`'s own face: the eye's
// distance to within 1 cm and 0.2 %, more on a face seen at a slant, where
// a pixel's step along the face is as much deeper, and no farther than 5 mm
// and 0.1 % off the face's plane. Looser, the far side of a leg or an arm
// passed for the near one, and a mirror drew skin over a stocking. The nearest of them
// alone makes the view sure of `p`: beside an outline, the pixels of the
// face in front leave the colour and take nothing from the sureness (the
// rim of a glossy face mirrors what is right behind it, and came in specks
// of the hit's own shading).
fn seen(p: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    if (params.prev_camera.w < 0.5) {
        return vec4<f32>(0.0);
    }
    let clip = params.clip_from_world * vec4<f32>(p, 1.0);
    if (clip.w <= 0.0) {
        return vec4<f32>(0.0);
    }
    let ndc = clip.xyz / clip.w;
    let edge = 1.0 - max(abs(ndc.x), abs(ndc.y));
    if (edge <= 0.0) {
        return vec4<f32>(0.0);
    }
    let size = vec2<i32>(params.screen.xy);
    let at = (ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * params.screen.xy - vec2<f32>(0.5);
    let corner = vec2<i32>(floor(at));
    let f = at - floor(at);
    let to_p = p - params.camera.xyz;
    let dist = length(to_p);
    // the side the ray met turned from the eye: the view shows the other
    // one, however near it is through an arm or a leg
    let facing = -dot(n, to_p / dist);
    if (facing <= 0.0) {
        return vec4<f32>(0.0);
    }
    // a pixel's width at `p`, and how much farther the face is a pixel on
    let across = pixel_width(corner, ndc.z);
    let slope = across * sqrt(max(1.0 - facing * facing, 0.0)) / max(facing, 0.05);
    let near = 0.01 + 0.002 * dist + 3.0 * slope;
    let flat = 0.005 + 0.001 * dist;
    var sum = vec4<f32>(0.0);
    var sure = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let px = corner + o;
        if (any(px < vec2<i32>(0)) || any(px >= size)) {
            continue;
        }
        let d = textureLoad(depth_tex, px, 0);
        if (d <= 0.0) {
            continue;
        }
        let shown = unproject(px, d);
        let off = abs(distance(shown, params.camera.xyz) - dist);
        let aside = abs(dot(shown - p, n));
        let share = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        let same = (1.0 - smoothstep(near, 1.5 * near, off)) * (1.0 - smoothstep(flat, 2.0 * flat, aside));
        sum += vec4<f32>(textureLoad(scene_tex, px, 0).rgb, 1.0) * (share * same);
        // the nearest pixel has a quarter of the filter at least
        sure = max(sure, same * min(4.0 * share, 1.0));
    }
    if (sum.a <= 1e-4) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(sum.rgb / sum.a, sure * smoothstep(0.0, 0.1, edge) * smoothstep(0.0, 0.3, facing));
}

// What a hit the view does not show sends back along the ray that met it
// (`dir`): its own light, and the share of what it mirrors, which the ray
// goes on to find along `reflect(dir, normal)`.
struct Sent {
    body: vec3<f32>,
    mirror: vec3<f32>,
};

// The hits of a ray: a mirror met off the screen sends it on once.
const BOUNCES: u32 = 2u;
// The share of a pixel's reflection under which what a hit mirrors is the
// sky's own colour (rt_light.wgsl `sky_along`), no ray.
const MIRROR_MIN: f32 = 0.02;
// The roughness from which a surface takes no traced reflection, and the one
// from which its share fades (ssr.wgsl `traced_share`): a rougher surface
// keeps the probes' blurred image, which one mirror ray cannot give.
const TRACED_ROUGH_MAX: f32 = 0.15;
const TRACED_ROUGH_FADE: f32 = 0.1;
// The roughness to which a surface takes a traced reflection at all: the
// mirror's, then the glossy one, which ssr.wgsl `gloss_share` fades into
// the probes' towards it.
const GLOSS_ROUGH_MAX: f32 = 0.6;
// The brightest a glossy ray's light counts (`gloss_capped`): one ray in
// many that meets a lamp would stay a bright spot for as long as its
// history.
const GLOSS_SAMPLE_MAX: f32 = 8.0;
// Frames the glossy history averages at most on a surface that moved on its
// own, and at least on any.
const GLOSS_HISTORY_MOVING: f32 = 6.0;
const GLOSS_HISTORY_MIN: f32 = 2.0;
// The frames it averages at most for the narrowest spread, and the GGX
// roughness (the roughness squared) from which it is as long as it may: a
// narrow spread has less noise to average, and shows what moves in it
// sharply enough for a long history to trail it.
const GLOSS_HISTORY_NARROW: f32 = 8.0;
const GLOSS_HISTORY_ALPHA: f32 = 0.25;
// How many spreads' worth the reflection may turn over a history: what a
// glossy face shows moves across it as the eye does, and a history longer
// than that trails it.
const GLOSS_DRIFT: f32 = 2.0;

// A PBR face's occlusion, roughness and metallic at `uv` (x, y, z):
// rt_common.wgsl `pbr_packed`, its occlusion where the pass takes it.
fn pbr_orm(record: u32, uv: vec2<f32>, lod: f32) -> vec3<f32> {
    let packed = pbr_packed(record, uv, lod);
    return vec3<f32>(select(1.0, packed.x, params.gloss.z > 0.5), packed.yz);
}

// What the view shows of a hit's own face right beside it: its indirect
// light and its occlusion there, as the screen's pixels take them, and how
// near it is (`sure`, 0 where the view shows none of that face).
struct Beside {
    light: vec4<f32>,
    open: f32,
    sure: f32,
}

// The pixels the search takes for a mirror's hit and for a glossy ray's, and
// the radii they are spread between, as shares of the screen's height.
const BESIDE_TAPS: u32 = 48u;
const BESIDE_GLOSS_TAPS: u32 = 16u;
const BESIDE_NEAR: f32 = 0.004;
const BESIDE_FAR: f32 = 0.35;

fn beside_none() -> Beside {
    return Beside(vec4<f32>(0.0), 1.0, 0.0);
}

// (interleaved gradient noise: next pixels far apart, so that the smoothing
// of a few of them evens it out)
fn beside_noise(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

// A mirror shows what stands between the camera and a wall, and the wall
// behind it, which the camera does not see: lit by the volume alone, with no
// occlusion, that part was paler in the corners and dimmer elsewhere than the
// wall around it, in the outline of what hides it. That light changes slowly
// along a face, and the part of it in view has it already: a spiral of pixels
// around the hit's place on the screen, those that show the same plane,
// weighed by how near they are, so that the two agree at the outline. Far
// from any of them the volume's own takes over. `noise` turns the spiral and
// slides it along its radii: the same pixels for every hit would cross an
// outline together, a step across the face at each.
fn beside(p: vec3<f32>, n: vec3<f32>, noise: vec2<f32>, taps: u32) -> Beside {
    let clip = params.clip_from_world * vec4<f32>(p, 1.0);
    if (clip.w <= 0.0) {
        return beside_none();
    }
    let centre = (clip.xy / clip.w * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * params.screen.xy;
    let to_light = vec2<f32>(textureDimensions(shown_light)) * params.screen.zw;
    let to_ao = vec2<f32>(textureDimensions(shown_ao)) * params.screen.zw;
    var light = vec4<f32>(0.0);
    var open = 0.0;
    var sum = 0.0;
    for (var i = 0u; i < taps; i++) {
        let along = (f32(i) + noise.y) / f32(taps);
        let radius = BESIDE_NEAR * pow(BESIDE_FAR / BESIDE_NEAR, along) * params.screen.y;
        // (the golden angle)
        let turn = f32(i) * 2.3999632 + noise.x * 2.0 * PI;
        let at = centre + vec2<f32>(cos(turn), sin(turn)) * radius;
        if (any(at < vec2<f32>(0.0)) || any(at >= params.screen.xy)) {
            continue;
        }
        let px = vec2<i32>(at);
        let d = textureLoad(depth_tex, px, 0);
        if (d <= 0.0) {
            continue;
        }
        let shown = unproject(px, d);
        let off = shown - p;
        if (abs(dot(off, n)) > 0.02 + 0.002 * distance(shown, params.camera.xyz)
            || dot(oct_decode(textureLoad(gbuf_tex, px, 0).xy), n) < 0.9) {
            continue;
        }
        let w = 1.0 / (dot(off, off) + 0.02);
        light += textureLoad(shown_light, vec2<i32>(at * to_light), 0) * w;
        open += textureLoad(shown_ao, vec2<i32>(at * to_ao), 0).r * w;
        sum += w;
    }
    if (sum <= 0.0) {
        return beside_none();
    }
    // (half where the spiral's pixels come to one in a hundred 2 m away)
    let found = sum * 100.0 / f32(taps);
    return Beside(light / sum, open / sum, found / (found + 0.25));
}

// `beside` of a mirror's hits, at half resolution (`cs_beside`), and the
// plane each hit lies on, by which the smoothing (`beside_smoothed`) and the
// mirror's own pixels (`beside_at`) tell one face from the next: its normal
// and its distance from the eye.
struct BesideAt {
    at: Beside,
    normal: vec3<f32>,
    plane: f32,
    hit: bool,
}

// (object.wgsl's, `oct_decode`'s way back)
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let folded = (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return select(folded, p, n.z >= 0.0) * 0.5 + vec2<f32>(0.5);
}

fn beside_packed(b: BesideAt) -> vec4<u32> {
    let plane = pack2x16float(vec2<f32>(b.plane, 0.0)) & 0xffffu;
    let normal = pack4x8unorm(vec4<f32>(oct_encode(b.normal), 0.0, 0.0)) & 0xffffu;
    return vec4<u32>(pack2x16float(b.at.light.rg), pack2x16float(b.at.light.ba),
                     pack2x16unorm(vec2<f32>(b.at.open, b.at.sure)), select(0u, plane | (normal << 16u), b.hit));
}

fn beside_unpacked(v: vec4<u32>) -> BesideAt {
    let light = vec4<f32>(unpack2x16float(v.x), unpack2x16float(v.y));
    let k = unpack2x16unorm(v.z);
    return BesideAt(Beside(light, k.x, k.y), oct_decode(unpack4x8unorm(v.w >> 16u).xy), unpack2x16float(v.w & 0xffffu).x, v.w != 0u);
}

// A normal as `beside_packed` holds it: its plane is measured along that one.
fn beside_normal(n: vec3<f32>) -> vec3<f32> {
    return oct_decode(unpack4x8unorm(pack4x8unorm(vec4<f32>(oct_encode(n), 0.0, 0.0))).xy);
}

// Whether `b`'s hit lies on the face of `from_eye`, a hit's place from the
// eye: how far that place is off `b`'s plane. The two planes' distances from
// the eye would not tell on a round face: a degree between their normals
// moves one by 7 cm at 4 m, and a body's hits then found their neighbours at
// one pixel in two, a grid of light and dark.
fn beside_same(b: BesideAt, n: vec3<f32>, from_eye: vec3<f32>) -> bool {
    return b.hit && dot(b.normal, n) > 0.95 && abs(dot(from_eye, b.normal) - b.plane) < 0.02 + 0.004 * abs(b.plane);
}

// The smoothed image at `pixel`, a mirror's, whose hit is `p`: its four
// pixels there, those of the same face.
fn beside_at(pixel: vec2<i32>, p: vec3<f32>, n: vec3<f32>) -> Beside {
    let from_eye = p - params.camera.xyz;
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    // (a half pixel is the first of its 2x2: `cs_beside`)
    let corner = pixel / 2;
    let f = vec2<f32>(pixel - corner * 2) * 0.5;
    var light = vec4<f32>(0.0);
    var open = 0.0;
    var sure = 0.0;
    var sum = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let b = beside_unpacked(textureLoad(beside_tex, min(corner + o, last), 0));
        if (!beside_same(b, n, from_eye)) {
            continue;
        }
        // (a pixel of the face counts, however far: an outline has few)
        let w = max(mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y)), 0.01);
        light += b.at.light * (w * b.at.sure);
        open += b.at.open * (w * b.at.sure);
        sure += w * b.at.sure;
        sum += w;
    }
    if (sure <= 1e-5) {
        return beside_none();
    }
    return Beside(light / sure, open / sure, sure / sum);
}

// The diffuse colour a hit sends back, lit as the view's pixels are
// (rt_light.wgsl `hit_diffuse`): a reflected face the view does not show
// must look as the same face does once it shows, or its reflection changes
// as it leaves the screen (a band on a glossy floor before a pillar, moving
// as the view turns). Its sky ambient is the probes' or the sky's
// (rt_probes.wgsl `ambient_at`), darkened as the screen's where the traced
// global illumination's probes do not see the sky (gi_sample.wgsl
// `gi_sky_share`; common.wgsl `screen_sky`): a reflected room is as dark as
// the room. The light the faces around bounce onto it is the volume's
// (gi_hit.wgsl `gi_bounced`), which the screen's pixels take from the
// traced indirect light (common.wgsl `screen_indirect`), at the strength
// the user gives that light: what it has over the probes' own bounce of the
// same lamps, as the screen's pixels take it (common.wgsl
// `ambient_with_bounce`). A classic sky's ambient is no probe's, so all of
// it there. Where the view shows the same face beside the hit, its light
// and its occlusion there stand for the volume's (`beside`). `material`: the
// material's occlusion, on its ambient (`shade_pbr`'s `mat_ao`).
// `ray`: from where the reflected ray left to the hit.
fn hit_color(s: Surface, base: vec3<f32>, metallic: f32, pbr: bool, material: f32, hit: vec3<f32>, ray: vec3<f32>, offset: f32, lamps: Lamps, shown: Beside) -> vec3<f32> {
    let r = gi_read(hit, s.normal, -ray, 0.0);
    var sky = gi_sky_share(r);
    var bounce = gi_bounced(r) * params.indirect.x;
    var occlusion = material;
    if (shown.sure > 0.0) {
        let lit_there = shown.sure * params.indirect.w;
        sky = mix(sky, shown.light.a, lit_there);
        bounce = mix(bounce, shown.light.rgb, lit_there);
        occlusion *= mix(1.0, shown.open, shown.sure * params.indirect.z);
    }
    let open = sky_reach(params.lit, sky) * occlusion;
    let direct = hit_direct(params.lit, s, hit, offset, params.mode.x, params.mode.y > 0.5, lamps);
    let ambient = ambient_at(params.lit, hit, s.normal);
    var around = bounce * (occlusion * bounced_share(params.lit));
    if (params.indirect.y > 0.5 && params.lit.sunlit.w < 0.5) {
        let lit = ambient.lit * open;
        around = larger_of(lit, around, base) - lit;
    }
    return hit_diffuse(params.lit, base, metallic, pbr, s.normal, -normalize(ray), direct,
                       ambient.rgb * open, open, around);
}

// How much the lights below zero leave of a hit that sends `body` and mirrors
// what stands along `along` by the share `mirror` (rt_light.wgsl `hit_left`).
// The next ray says what that is; the probes' image of it is near enough to
// weigh, and is looked up where something is taken only.
fn mirroring_left(body: vec3<f32>, mirror: vec3<f32>, hit: vec3<f32>, along: vec3<f32>) -> f32 {
    if (!(hit_taken > 0.0)) {
        return 1.0;
    }
    return hit_left(body + mirror * mirrored_at(params.lit, hit, along, 0.0));
}

// A fullbright face sends its colour, unlit (object.wgsl `fs_main`); the
// others rt_light.wgsl's diffuse and what they mirror. A PBR face, by its
// packed map (`pbr_orm`): less a metal's diffuse, which has none, and the
// Fresnel share of common.wgsl `shade_pbr`, a mirror's as far as ssr.wgsl
// `traced_share` makes it one, the rest of it the
// probes' reflection there; the material's occlusion dims its ambient and
// what it mirrors, as `shade_pbr`'s `mat_ao`. The ambient is the probes'
// too (rt_probes.wgsl), as the shading's: inside a room neither is the open
// sky's. A legacy material, by its factors without its maps: object.wgsl
// `legacy_light`'s glossy environment and its environment (applyGlossEnv,
// applyLegacyEnv), which dims the face as it covers it; a face with neither
// mirrors nothing, as it is drawn.
// `t`: how far the ray went from where it left to the hit.
// The snow lying on the hit (rt_snow.wgsl) is drawn over it as the view
// draws it over its pixels: its colour, no mirror, no metal, no glow, and
// lit where the surface is fullbright.
// `snow`: how much of it the snow covers (rt_snow.wgsl `snow_on_hit`).
// What the lights below zero take dims what it mirrors with the rest
// (`mirroring_left`), but for its glow.
fn hit_sent(s: Surface, hit: vec3<f32>, dir: vec3<f32>, t: f32, lod: f32, offset: f32, snow: f32, shown_there: Beside) -> Sent {
    let flags = record_vec(s.record, RECORD_FLAGS).x;
    let bare = base_color(s.record, s.uv, lod).rgb;
    let base = mix(bare, snow_hit_albedo(params.lit), snow);
    let glow = emissive_color(s.record, s.uv, lod, params.lit.ground_color.w > 0.5) * (1.0 - snow);
    let lamps = Lamps(u32(params.mode.z), params.mode.w > 0.5, -1.0);
    if ((flags & FLAG_FULLBRIGHT) != 0u) {
        var shown = (bare + glow) * (1.0 - snow);
        if (snow > 0.0) {
            let lying = hit_color(s, snow_hit_albedo(params.lit), 0.0, false, 1.0, hit, dir * t, offset, lamps, shown_there);
            shown += snow * lying * hit_left(lying);
        }
        return Sent(shown, vec3<f32>(0.0));
    }
    // (softenLightF's final scale, on a classic sky: common.wgsl
    // `ll_final_scale`)
    let glow_lit = glow * select(1.0, 1.1, params.lit.sunlit.w > 0.5 && params.lit.sunlit.w < 1.5);
    let grazing = 1.0 - max(dot(s.normal, -dir), 0.0);
    if (hit_uses_pbr(s.record, flags)) {
        let orm = pbr_orm(s.record, s.uv, lod);
        let occlusion = orm.x;
        let roughness = mix(orm.y, SNOW_HIT_ROUGHNESS, snow);
        let metallic = orm.z * (1.0 - snow);
        // (a metal has no diffuse: no light to find for it)
        var diffuse = vec3<f32>(0.0);
        hit_taken = 0.0;
        if (metallic < 0.999) {
            diffuse = hit_color(s, base, metallic, true, occlusion, hit, dir * t, offset, lamps, shown_there);
        }
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let fresnel = (f0 + (vec3<f32>(1.0) - f0) * pow(grazing, 5.0)) * occlusion;
        let sharp = 1.0 - smoothstep(TRACED_ROUGH_FADE, TRACED_ROUGH_MAX, roughness);
        // Light balance's reflection gain on what the hit mirrors itself
        let gain = params.lit.clouds.z;
        let blurred = fresnel * (1.0 - sharp) * gain * mirrored_at(params.lit, hit, reflect(dir, s.normal), roughness);
        let body = diffuse + blurred;
        let mirror = fresnel * sharp * gain;
        let left = mirroring_left(body, mirror, hit, reflect(dir, s.normal));
        return Sent(body * left + glow_lit, mirror * left);
    }
    var lit = hit_color(s, base, 0.0, false, 1.0, hit, dir * t, offset, lamps, shown_there);
    var mirror = vec3<f32>(0.0);
    if ((flags & FLAG_LEGACY_MAT) != 0u && snow < 1.0) {
        let m = legacy_mirror(s.record, grazing, lit);
        // (the reflection gain; below 1 it lessens the share taken from
        // the face too, as ssr.wgsl's does)
        let gain = params.lit.clouds.z;
        // (the environment covers the gloss as it does the face's colour)
        let gloss = m.gloss * mix(1.0, m.kept, min(gain, 1.0));
        // (where the gloss takes light from the face, a high gain takes no
        // more of it, as object.wgsl `legacy_light`; nothing up to a gain of 1)
        let spared = min(gloss, vec3<f32>(0.0)) * (min(gain, 1.0) - gain);
        mirror = ((gloss + m.env) * gain + spared) * (1.0 - snow);
        let kept = mix(mix(1.0, m.kept, min(gain, 1.0)), 1.0, snow);
        lit *= kept;
        // (by the share that a lamp gives it)
        hit_taken *= kept;
    }
    let left = mirroring_left(lit, mirror, hit, reflect(dir, s.normal));
    return Sent(lit * left + glow_lit, mirror * left);
}

// The smooth normal of the surface at `pixel` for this pass, or `flat`, the
// triangle's from depth, where the prepass's is more than 45° from it
// (rt_history.wgsl `drawn_normal`). The pass reads the opaque surfaces'
// depth, and the normals target after the blended faces before them drew
// their own normals into it (renderer.rs: the receivers of the occlusion's
// depth, then every blended face for FSR and TAA): behind a pane of glass
// the stored normal is the pane's, not the one the floor's rays start off
// and are kept above. The test takes such a normal for another face's. It
// takes a fold's own for one too, where a mesh's vertex normals lean that
// far from their triangles', and the triangle's stands for it there.
fn face_normal(pixel: vec2<i32>, flat: vec3<f32>) -> vec3<f32> {
    if (params.camera.w < 0.5) {
        return flat;
    }
    return drawn_normal(textureLoad(motion_tex, pixel, 0).xy, flat, true);
}

// The least a mirror's normal faces the eye. On a rim a smooth normal
// turns away from it: the faces of a rounded edge still show where the
// normal they share with the next ones has gone past the outline. Its
// mirror ray left into the surface, `kept_above` sent it back out, and it
// showed the sky in specks along the rim (the moulding of a vehicle where
// it meets the body: a bright line a pixel high that sparkled). Such a
// normal is brought round to face the eye by this much, and the ray goes
// on past the rim to what stands behind it, as a mirror seen edge on shows.
const FACING_MIN: f32 = 0.02;

// The mirror ray `r` of the pixel, kept on its own side of its surface.
// The G-buffer's normal has the normal map in it: seen at a slant, the far
// slope of a bump sends the ray into the face it leaves. It went through
// the object and showed what stands behind it, in patches the shape of the
// relief (AURORA_DEMO_GLOSSY_BUMPS: the holed panel behind the polished one).
// Such a ray is sent on as the face around the bump would send it: mirrored
// about the surface without its map, the mesh's smooth normal where the
// prepass drew it, read first since a ray above it is left as it is (every
// ray of a face with no normal map), and the triangle's from depth where
// the prepass's is not this face's (`face_normal`) or was not drawn.
fn kept_above(pixel: vec2<i32>, depth: f32, r: vec3<f32>) -> vec3<f32> {
    var face: vec3<f32>;
    if (params.camera.w > 0.5) {
        face = mesh_normal(textureLoad(motion_tex, pixel, 0).xy);
        if (dot(r, face) >= 0.0) {
            return r;
        }
        let flat = normal_at(pixel, depth);
        if (dot(face, flat) <= 0.7) {
            face = flat;
        }
    } else {
        face = normal_at(pixel, depth);
    }
    return mirrored_above(r, face);
}

// `r` on the side of the surface `face` faces: mirrored about it when it
// points into it.
fn mirrored_above(r: vec3<f32>, face: vec3<f32>) -> vec3<f32> {
    let into = dot(r, face);
    if (into >= 0.0) {
        return r;
    }
    return r - 2.0 * into * face;
}

// The nearest hit of the ray from `origin` along `dir`, between `least` and
// `reach` along it, of the two top levels: the scene's, then the posed
// faces' up to it. `t` is negative without one.
struct Near {
    t: f32,
    record: u32,
    primitive: u32,
    bary: vec2<f32>,
};

fn nearest(origin: vec3<f32>, dir: vec3<f32>, least: f32, reach: f32) -> Near {
    var near = Near(-1.0, 0u, 0u, vec2<f32>(0.0));
    var rq: ray_query;
    rayQueryInitialize(&rq, scene_tlas, RayDesc(0u, SOLID, least, reach, origin, dir));
    while (rayQueryProceed(&rq)) {
        if (stops(rayQueryGetCandidateIntersection(&rq), false, dir)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let hs = rayQueryGetCommittedIntersection(&rq);
    if (hs.kind != RAY_QUERY_INTERSECTION_NONE) {
        let h = hit_of(false, hs.instance_custom_data, hs.geometry_index, hs.primitive_index);
        near = Near(hs.t, h.record, h.primitive, hs.barycentrics);
    }
    if (params.mode.y > 0.5) {
        var rp: ray_query;
        rayQueryInitialize(&rp, posed_tlas, RayDesc(0u, SOLID, least, select(reach, near.t, near.t >= 0.0), origin, dir));
        while (rayQueryProceed(&rp)) {
            if (stops(rayQueryGetCandidateIntersection(&rp), true, dir)) {
                rayQueryConfirmIntersection(&rp);
            }
        }
        let hp = rayQueryGetCommittedIntersection(&rp);
        if (hp.kind != RAY_QUERY_INTERSECTION_NONE) {
            let h = hit_of(true, hp.instance_custom_data, hp.geometry_index, hp.primitive_index);
            near = Near(hp.t, h.record, h.primitive, hp.barycentrics);
        }
    }
    return near;
}

// The metallic in the G-buffer's fourth channel, which holds what the lights
// below zero leave of the surface too while `steps` are not 0 (common.wgsl
// `metal_and_left`, `metal_left_of`).
fn metal_of(held: f32, steps: vec2<u32>) -> f32 {
    if (steps.x == 0u) { return held; }
    let half = steps.x * steps.y;
    let code = u32(clamp(held, 0.0, 1.0) * f32(2u * half - 1u) + 0.5);
    if (code >= half) { return f32(code - half) / f32(half - 1u); }
    return f32((half - 1u - code) / steps.y) / f32(steps.x - 1u);
}

// The base colour of the metal under a pixel (rgb, its square root: 8 bits
// hold the dark ones) and 1, or 0 in a where none is found. A metal mirrors
// in its own colour (common.wgsl `shade_pbr`: its reflection starts from
// it), which the G-buffer does not hold: ssr.wgsl `fs_ssr_rt` weighs the
// reflection by it, where a dark metal mirrored as chrome does. The face
// is found again along the eye's ray, at the pixel's distance. What is no
// metal needs none.
fn base_under(world: vec3<f32>, v: vec3<f32>, dist: f32, metallic: f32) -> vec4<f32> {
    if (metallic < 0.01) {
        return vec4<f32>(0.0);
    }
    let slack = 0.02 + 0.01 * dist;
    let near = nearest(params.camera.xyz, -v, max(dist - slack, 0.0), dist + slack);
    if (near.t < 0.0) {
        return vec4<f32>(0.0);
    }
    let s = surface_at(near.record, near.primitive, near.bary, -v);
    let base = base_color(s.record, s.uv, log2(1.0 + dist)).rgb;
    return vec4<f32>(sqrt(clamp(base, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}

// What the ray from `start` along `toward` brings back (rgb), from a pixel
// `dist` from the eye, and 1 in a, or nothing where it meets nothing. Its
// light is worth all of it at first, then what each hit mirrors of it. A
// hit the view sees ends it with the scene copy's colour; one it does not
// is shaded here and, where it is a mirror, sends the ray on, `bounces`
// hits in all: a chrome ball behind the camera shows the room in a mirror,
// where it showed the sky's hemisphere. A ray that meets nothing after a
// mirror shows the sky as the view's mirrors do (rt_light.wgsl `sky_along`).
fn traced(start: vec3<f32>, toward: vec3<f32>, dist: f32, bounces: u32, pixel: vec2<i32>, noise: vec2<f32>) -> vec4<f32> {
    var origin = start;
    var dir = toward;
    var along = 0.0;
    var worth = vec3<f32>(1.0);
    var color = vec3<f32>(0.0);
    for (var bounce = 0u; bounce < bounces; bounce++) {
        let near = nearest(origin, dir, 0.0, params.mode.x);
        let t = near.t;
        if (t < 0.0) {
            // the first ray's miss is the caller's to answer; a later one's
            // is the sky
            if (bounce == 0u) {
                return vec4<f32>(0.0);
            }
            color += worth * sky_along(params.lit, dir);
            break;
        }
        let hit = origin + dir * t;
        let s = surface_at(near.record, near.primitive, near.bary, dir);
        var on_screen = seen(hit, s.normal);
        // the snow lying there (rt_snow.wgsl): lit here, on the screen or
        // not. The screen's colour lacks the flat snow (drawn after the
        // copy) and holds deep snow; brightening it by the snow's share
        // over the hit's texture went up to 12 times on a dark texture.
        let snow = snow_on_hit(params.lit, hit, s.normal);
        if (snow > 0.0) {
            on_screen = vec4<f32>(0.0);
        }
        color += worth * on_screen.rgb * on_screen.a;
        if (on_screen.a >= 0.999) {
            break;
        }
        along += t;
        // a coarser mip further along the ray, where a texel covers more
        let offset = 0.01 + 0.002 * (dist + along);
        var shown_there = beside_none();
        if (bounce == 0u && params.indirect.z + params.indirect.w > 0.0) {
            if (pixel.x >= 0) {
                shown_there = beside_at(pixel, hit, s.normal);
            } else {
                shown_there = beside(hit, s.normal, noise, BESIDE_GLOSS_TAPS);
            }
        }
        let sent = hit_sent(s, hit, dir, t, log2(1.0 + along), offset, snow, shown_there);
        worth *= 1.0 - on_screen.a;
        // behind the haze between the eye and the hit, as the scene copy's
        // colour is: what the hit sends and what it mirrors (an opaque
        // fullbright face is not hazed on a classic sky, object.wgsl
        // `fs_main`)
        let fullbright = (record_vec(s.record, RECORD_FLAGS).x & FLAG_FULLBRIGHT) != 0u;
        if (fullbright && params.lit.sunlit.w > 0.5) {
            color += worth * sent.body;
        } else {
            let clear = hit_hazed(params.lit, vec3<f32>(1.0), hit - params.camera.xyz) - hit_hazed(params.lit, vec3<f32>(0.0), hit - params.camera.xyz);
            color += worth * hit_hazed(params.lit, sent.body, hit - params.camera.xyz);
            worth *= clear;
        }
        worth *= sent.mirror;
        let onward = reflect(dir, s.normal);
        if (bounce + 1u == bounces || max(max(abs(worth.r), abs(worth.g)), abs(worth.b)) < MIRROR_MIN) {
            color += worth * mirrored_at(params.lit, hit, onward, 0.0);
            break;
        }
        origin = hit + s.normal * offset;
        dir = onward;
    }
    return vec4<f32>(color, 1.0);
}

// ---- The mirror ray's memory. A frame draws each pixel a little off its
// centre (the anti-aliasing's offset, another at each frame). Where the
// normal turns fast from one pixel to the next (the facets of a hammered or
// glittering relief seen close, a thin polished rod, a rim) that offset
// sends the mirror ray another way at each frame: a lamp is met at one
// frame and missed at the next, and the pixel sparkles in a still view,
// under any anti-aliasing (it is off without one). What such a pixel shows
// is the mean of what its width mirrors, which no single ray gives: it
// keeps last frame's reflection of its surface and takes a share of this
// frame's, as the glossy rays do, at the full resolution and with no
// filter across the relief, which the glossy ones cannot keep
// (`cs_gloss_filter`). A mirror whose normal holds still keeps nothing and
// shows each frame's ray as it is.

// The turn of the normal from a pixel to its neighbours (the length of
// their difference, radians for a small one) from which a mirror ray takes
// a memory, and the one from which the memory is as long as it may.
const MIRROR_TURN_FROM: f32 = 0.01;
const MIRROR_TURN_ALL: f32 = 0.05;
// The frames it averages at most.
const MIRROR_HISTORY: f32 = 16.0;
// How much deeper a neighbour is for it to be another surface behind this
// one's outline (the reversed depth's ratio).
const MIRROR_OUTLINE: f32 = 0.03;

// How far the normal `n` of `pixel` turns to its four neighbours' on its
// own surface; `MIRROR_TURN_ALL` for a thing a pixel wide, which has no
// neighbour of its own across it and whose normal turns all the way within
// the pixel. A flat mirror's edge, with the background on one side alone,
// turns no more than its face: it shows what moves in it at once.
fn mirror_turn(pixel: vec2<i32>, depth: f32, n: vec3<f32>) -> f32 {
    let last = vec2<i32>(params.screen.xy) - vec2<i32>(1);
    var turn = 0.0;
    // the neighbours behind the outline: left, right, up, down
    var behind = 0u;
    for (var i = 0u; i < 4u; i++) {
        let step = vec2<i32>(i32(i & 1u) * 2 - 1, 0);
        let q = clamp(pixel + select(step, step.yx, i >= 2u), vec2<i32>(0), last);
        let there = textureLoad(depth_tex, q, 0);
        // (reversed depth: a smaller one is further)
        if (there < depth * (1.0 - MIRROR_OUTLINE)) {
            behind |= 1u << i;
        } else if (there <= depth * (1.0 + MIRROR_OUTLINE)) {
            turn = max(turn, length(oct_decode(textureLoad(gbuf_tex, q, 0).xy) - n));
        }
    }
    if ((behind & 3u) == 3u || (behind & 12u) == 12u) {
        turn = max(turn, MIRROR_TURN_ALL);
    }
    return turn;
}

// The frames a mirror ray's memory averages on a surface whose normal turns
// by `turn` a pixel: none (1) under `MIRROR_TURN_FROM`, and no more than
// the eye's move lets the reflection stand still within what the pixel
// mirrors (`GLOSS_DRIFT`, as `cs_gloss` has it for a roughness's spread).
fn mirror_frames(turn: f32, v: vec3<f32>, world: vec3<f32>, moving: bool) -> f32 {
    var most = mix(1.0, MIRROR_HISTORY, smoothstep(MIRROR_TURN_FROM, MIRROR_TURN_ALL, turn));
    let turned = length(v - normalize(params.prev_camera.xyz - world));
    most = min(most, GLOSS_DRIFT * turn / max(turned, 1e-6));
    if (moving) {
        most = min(most, GLOSS_HISTORY_MOVING);
    }
    // (AURORA_RT_RAW: each frame's rays alone)
    if (params.gloss.w > 0.0) {
        most = min(most, params.gloss.w);
    }
    return max(most, 1.0);
}

// Whether last frame's pixel `q` held a mirror reflection of the surface
// `back` describes: what it kept in `was`.
fn mirror_held(q: vec2<i32>, back: Back, was: ptr<function, vec4<f32>>) -> bool {
    if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.screen.xy))) {
        return false;
    }
    let held = textureLoad(kept_tex, q, 0);
    *was = held;
    return held.a >= 1.0 && abs(held.a - 1.0 - back.expected) < back.tolerance;
}

// Last frame's mirror reflection of the surface at `back` (rgb, and 1 in a
// where there is one): between the four pixels around where it was, those
// that held it, or the nine nearest where none of them did (a rod a pixel
// wide, which the frame's offset shows in one pixel then in the next), as
// `gloss_kept`.
fn mirror_kept(back: Back) -> vec4<f32> {
    if (params.gloss.x < 0.5 || back.at.x < 0.0) {
        return vec4<f32>(0.0);
    }
    let c = back.at - vec2<f32>(0.5);
    let corner = vec2<i32>(floor(c));
    let f = c - floor(c);
    var sum = vec4<f32>(0.0);
    var was = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if (w < 1e-3 || !mirror_held(corner + o, back, &was)) {
            continue;
        }
        sum += vec4<f32>(was.rgb, 1.0) * w;
    }
    if (sum.a < 1e-3) {
        sum = vec4<f32>(0.0);
        let near = vec2<i32>(round(c));
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                if (mirror_held(near + vec2<i32>(x, y), back, &was)) {
                    sum += vec4<f32>(was.rgb, 1.0);
                }
            }
        }
    }
    if (sum.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(sum.rgb / sum.a, 1.0);
}

// What the view shows beside each mirror hit (`beside`), a pixel in four: the
// first of each 2x2, as `cs_gloss`. A mirror's image is filtered by nothing
// that would take the grain of a few pixels' search out of it, so the search
// has a pass of its own, smoothed along each face before the mirror reads it.
@compute @workgroup_size(8, 8)
fn cs_beside(@builtin(global_invocation_id) id: vec3<u32>) {
    let hp = vec2<i32>(id.xy);
    if (any(hp >= vec2<i32>(params.half.xy))) {
        return;
    }
    let pixel = hp * 2;
    let depth = textureLoad(depth_tex, pixel, 0);
    let g = textureLoad(gbuf_tex, pixel, 0);
    var found = BesideAt(beside_none(), vec3<f32>(0.0, 0.0, 1.0), 0.0, false);
    if (depth > 0.0 && g.z < TRACED_ROUGH_MAX) {
        let ray = mirror_ray(pixel, depth, g);
        let near = nearest(ray.origin, ray.dir, 0.0, params.mode.x);
        if (near.t >= 0.0) {
            let hit = ray.origin + ray.dir * near.t;
            let n = surface_at(near.record, near.primitive, near.bary, ray.dir).normal;
            let noise = vec2<f32>(beside_noise(vec2<f32>(hp)), beside_noise(vec2<f32>(hp.yx) + vec2<f32>(47.0, 17.0)));
            let held = beside_normal(n);
            found = BesideAt(beside(hit, n, noise, BESIDE_TAPS), held, dot(hit - params.camera.xyz, held), true);
        }
    }
    textureStore(out_beside, hp, beside_packed(found));
}

// One à-trous pass over `cs_beside`'s image, `apart` pixels between its taps, among the
// pixels whose hits lie on the same face.
fn beside_smoothed(hp: vec2<i32>, apart: i32) {
    let size = vec2<i32>(textureDimensions(beside_tex));
    if (any(hp >= size)) {
        return;
    }
    let own = beside_unpacked(textureLoad(beside_tex, hp, 0));
    var out = own;
    let pixel = hp * 2;
    let depth = textureLoad(depth_tex, pixel, 0);
    if (own.hit && depth > 0.0) {
        // where this pixel's ray met its plane
        let ray = mirror_ray(pixel, depth, textureLoad(gbuf_tex, pixel, 0));
        let from_eye = ray.origin - params.camera.xyz;
        let met = from_eye + ray.dir * ((own.plane - dot(from_eye, own.normal)) / min(dot(ray.dir, own.normal), -0.02));
        // (a ray along the plane meets it too far to tell where: held short,
        // the point is brought back onto the plane)
        let at = met - own.normal * (dot(met, own.normal) - own.plane);
        let taps = array<f32, 3>(0.375, 0.25, 0.0625);
        var light = vec4<f32>(0.0);
        var open = 0.0;
        var sure = 0.0;
        var sum = 0.0;
        for (var y = -2; y <= 2; y++) {
            for (var x = -2; x <= 2; x++) {
                let q = hp + vec2<i32>(x, y) * apart;
                if (any(q < vec2<i32>(0)) || any(q >= size)) {
                    continue;
                }
                let b = beside_unpacked(textureLoad(beside_tex, q, 0));
                if (!beside_same(b, own.normal, at)) {
                    continue;
                }
                let w = taps[abs(x)] * taps[abs(y)];
                light += b.at.light * (w * b.at.sure);
                open += b.at.open * (w * b.at.sure);
                sure += w * b.at.sure;
                sum += w;
            }
        }
        if (sure > 1e-5) {
            out.at = Beside(light / sure, open / sure, sure / sum);
        }
    }
    textureStore(out_beside, hp, beside_packed(out));
}

@compute @workgroup_size(8, 8)
fn cs_beside_near(@builtin(global_invocation_id) id: vec3<u32>) {
    beside_smoothed(vec2<i32>(id.xy), 1);
}

@compute @workgroup_size(8, 8)
fn cs_beside_mid(@builtin(global_invocation_id) id: vec3<u32>) {
    beside_smoothed(vec2<i32>(id.xy), 2);
}

@compute @workgroup_size(8, 8)
fn cs_beside_far(@builtin(global_invocation_id) id: vec3<u32>) {
    beside_smoothed(vec2<i32>(id.xy), 4);
}

struct MirrorRay {
    origin: vec3<f32>,
    dir: vec3<f32>,
}

fn mirror_ray(pixel: vec2<i32>, depth: f32, g: vec4<f32>) -> MirrorRay {
    let world = unproject(pixel, depth);
    let n = oct_decode(g.xy);
    let v = normalize(params.camera.xyz - world);
    let dist = distance(world, params.camera.xyz);
    let facing = normalize(n + v * max(FACING_MIN - dot(n, v), 0.0));
    return MirrorRay(world + n * (0.01 + 0.002 * dist), kept_above(pixel, depth, reflect(-v, facing)));
}

@compute @workgroup_size(8, 8)
fn cs_reflect(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    let g = textureLoad(gbuf_tex, pixel, 0);
    // reversed depth: 0 is the sky; rough surfaces keep the probes'
    if (depth <= 0.0 || g.z > GLOSS_ROUGH_MAX) {
        textureStore(out_tex, pixel, vec4<f32>(0.0));
        textureStore(out_base, pixel, vec4<f32>(0.0));
        return;
    }
    let world = unproject(pixel, depth);
    let n = oct_decode(g.xy);
    let v = normalize(params.camera.xyz - world);
    let dist = distance(world, params.camera.xyz);
    textureStore(out_base, pixel, base_under(world, v, dist, metal_of(g.w, vec2<u32>(params.ab.zw))));
    // (`cs_gloss` has the others)
    if (g.z >= TRACED_ROUGH_MAX) {
        textureStore(out_tex, pixel, vec4<f32>(0.0));
        return;
    }
    let ray = mirror_ray(pixel, depth, g);
    let r = ray.dir;
    var now = traced(ray.origin, r, dist, BOUNCES, pixel, vec2<f32>(0.0));
    let turn = select(mirror_turn(pixel, depth, n), 0.0, params.ab.y > 0.5);
    if (turn > MIRROR_TURN_FROM) {
        let back = back_from(pixel, prev_pixel_through(params.still_clip_from_clip, pixel, depth), world, dist);
        let frames = mirror_frames(turn, v, world, back.moving);
        // A ray that meets nothing leaves the pixel to the probes' image
        // (ssr.wgsl `fs_ssr_rt`): one frame's ray would, and the next one's
        // not. Here it brings that image itself, to be averaged with the
        // hits of the frames before.
        if (now.a <= 0.0 && frames > 1.0) {
            now = vec4<f32>(mirrored_at(params.lit, world, r, 0.0), 1.0);
        }
        let kept = mirror_kept(back);
        if (now.a > 0.0 && kept.a > 0.0) {
            // (one ray in many that meets a lamp would stay a bright spot
            // for as long as the memory: `gloss_capped`, as far as it
            // counts for less than a whole frame)
            let share = 1.0 / frames;
            now = vec4<f32>(mix(kept.rgb, mix(gloss_capped(now.rgb), now.rgb, share), share), 1.0);
        }
    }
    // (the distance from the eye beside the colour, for next frame's
    // `mirror_held`: 0 stays a ray that met nothing)
    textureStore(out_tex, pixel, vec4<f32>(now.rgb, select(0.0, 1.0 + dist, now.a > 0.0)));
}

// ---- The glossy reflections: the surfaces between a mirror and a matte
// one (a roughness of `TRACED_ROUGH_FADE` to `GLOSS_ROUGH_MAX`). A mirror
// ray gives them a sharp picture, cut up by their normal map, where their
// roughness spreads the light. Each half resolution pixel sends one ray a
// frame along a direction drawn as its roughness spreads them (`ggx_facet`),
// keeps the mean of the frames before (`gloss_kept`: the surface is found
// again as rt_history.wgsl `back_of` says) and its luminance's second
// moment, and rt_denoise.wgsl filters what noise is left; `cs_gloss_filter`
// brings the result to the full resolution. A frame with no history sends
// `params.gloss.y` rays instead of one. A ray that meets nothing brings
// nothing, and the share of those that met something is kept beside (the
// cover): the probes' reflection keeps the rest, the sky's as they have it.

fn unpack_normal(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// `c` no brighter than `GLOSS_SAMPLE_MAX`, its colour kept (rt_gi.wgsl
// `capped`).
fn gloss_capped(c: vec3<f32>) -> vec3<f32> {
    let bounded = min(c, vec3<f32>(1.0e4));
    return bounded * min(1.0, GLOSS_SAMPLE_MAX / max(luma(bounded), 1e-6));
}

// A surface's glossy reflection of last frame: rgb, the frames it averages
// (0 without any), the second moment of its luminance and its cover.
struct GlossKept {
    color: vec3<f32>,
    count: f32,
    moment: f32,
    cover: f32,
};

// Whether last frame's half resolution pixel `q` held the surface `back`
// describes, facing `n`, with a glossy reflection: its guide in `g`.
fn gloss_held(q: vec2<i32>, back: Back, n: vec3<f32>, g: ptr<function, vec4<f32>>) -> bool {
    if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.half.xy))) {
        return false;
    }
    let was = textureLoad(prev_guide, q, 0);
    *g = was;
    return was.z > 0.0 && abs(was.z - back.expected) < back.tolerance && dot(unpack_normal(was.xy), n) > 0.9;
}

// Last frame's glossy reflection of the surface at `back`, facing `n`:
// filtered between the four half resolution pixels around where it was,
// those that held it, or the nine nearest where none of them did (beside an
// outline once the view moves), as rt_gi.wgsl `kept`.
fn gloss_kept(back: Back, n: vec3<f32>) -> GlossKept {
    var k = GlossKept(vec3<f32>(0.0), 0.0, 0.0, 0.0);
    if (params.gloss.x < 0.5 || back.at.x < 0.0) {
        return k;
    }
    // a half resolution pixel is the first of its 2×2
    let c = (back.at - vec2<f32>(0.5)) * 0.5;
    let corner = vec2<i32>(floor(c));
    let f = c - floor(c);
    var weight = 0.0;
    var g = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if (w < 1e-3 || !gloss_held(corner + o, back, n, &g)) {
            continue;
        }
        k.color += textureLoad(prev_fed, corner + o, 0).rgb * w;
        k.count += textureLoad(prev_color, corner + o, 0).a * w;
        k.moment += g.w * w;
        k.cover += textureLoad(prev_cover, corner + o, 0).r * w;
        weight += w;
    }
    if (weight < 1e-3) {
        weight = 0.0;
        let near = vec2<i32>(round(c));
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let q = near + vec2<i32>(x, y);
                if (!gloss_held(q, back, n, &g)) {
                    continue;
                }
                k.color += textureLoad(prev_fed, q, 0).rgb;
                k.count += textureLoad(prev_color, q, 0).a;
                k.moment += g.w;
                k.cover += textureLoad(prev_cover, q, 0).r;
                weight += 1.0;
            }
        }
    }
    if (weight > 0.0) {
        k.color /= weight;
        k.count /= weight;
        k.moment /= weight;
        k.cover /= weight;
    }
    return k;
}

// Whether a pixel of this roughness takes a glossy reflection.
fn glossy(roughness: f32) -> bool {
    return roughness >= TRACED_ROUGH_FADE && roughness <= GLOSS_ROUGH_MAX;
}

@compute @workgroup_size(8, 8)
fn cs_gloss(@builtin(global_invocation_id) id: vec3<u32>) {
    let hp = vec2<i32>(id.xy);
    if (any(hp >= vec2<i32>(params.half.xy))) {
        return;
    }
    // the same pixel of each 2×2 at every frame (rt_gi.wgsl `cs_gi`)
    let pixel = hp * 2;
    let depth = textureLoad(depth_tex, pixel, 0);
    let g = textureLoad(gbuf_tex, pixel, 0);
    if (depth <= 0.0 || !glossy(g.z)) {
        textureStore(out_color, hp, vec4<f32>(0.0));
        textureStore(out_guide, hp, vec4<f32>(0.0));
        textureStore(out_cover, hp, vec4<f32>(0.0));
        return;
    }
    let world = unproject(pixel, depth);
    let n = oct_decode(g.xy);
    let v = normalize(params.camera.xyz - world);
    let dist = distance(world, params.camera.xyz);
    // The surface without its normal map: the rays stay on its side
    // (`kept_above`), start off it, and the history and the filter tell it
    // from the next by it, so that a normal map's grain does not part the
    // pixels of one face.
    let face = face_normal(pixel, normal_at(pixel, depth));
    let origin = ray_origin(world, face, dist);
    let alpha = g.z * g.z;
    let frame = u32(params.half.z);
    let rays = max(u32(params.gloss.y), 1u);
    var sum = vec3<f32>(0.0);
    var moment = 0.0;
    var met = 0.0;
    for (var i = 0u; i < rays; i++) {
        let facet = ggx_facet(n, v, alpha, disc_point(id.xy, frame + i));
        let dir = mirrored_above(reflect(-v, facet), face);
        // one hit: what it mirrors is the probes' or the sky's, blurred as this is
        let back = traced(origin, dir, dist, 1u, vec2<i32>(-1),
                          vec2<f32>(beside_noise(vec2<f32>(id.xy) + 5.588238 * f32((frame + i) % 64u)),
                                    beside_noise(vec2<f32>(id.yx) + 5.588238 * f32((frame + i + 32u) % 64u))));
        let light = gloss_capped(back.rgb);
        sum += light;
        met += back.a;
        let l = luma(light);
        moment += l * l;
    }
    var back = back_from(pixel, prev_pixel_through(params.prev_clip_from_clip, pixel, depth), world, dist);
    // (`AURORA_RT_AB`'s `height` taken out)
    if (params.ab.x > 0.5) {
        back = back_of(pixel, world, dist);
    }
    let k = gloss_kept(back, face);
    // The frames the history averages: as many as it may for a wide spread,
    // fewer for a narrow one, and no more than the eye's move lets the
    // reflection stand still within its own spread (the angle the eye
    // turned about the surface is the one its reflection turned by).
    let turned = length(v - normalize(params.prev_camera.xyz - world));
    var most = mix(GLOSS_HISTORY_NARROW, params.half.w, smoothstep(0.0, GLOSS_HISTORY_ALPHA, alpha));
    most = min(most, GLOSS_DRIFT * alpha / max(turned, 1e-6));
    if (back.moving) {
        most = min(most, GLOSS_HISTORY_MOVING);
    }
    most = max(most, GLOSS_HISTORY_MIN);
    // (the cap last: a raw test wants each frame's rays alone, not the
    // floor above)
    if (params.gloss.w > 0.0) {
        most = min(most, params.gloss.w);
    }
    let count = min(k.count + f32(rays), max(most, f32(rays)));
    let share = f32(rays) / count;
    let mean = mix(k.color, sum / f32(rays), share);
    textureStore(out_color, hp, vec4<f32>(mean, count));
    textureStore(out_guide, hp, vec4<f32>(pack_normal(face), dist, mix(k.moment, moment / f32(rays), share)));
    textureStore(out_cover, hp, vec4<f32>(mix(k.cover, met / f32(rays), share), 0.0, 0.0, 0.0));
}

// The glossy reflection at the full resolution: each pixel's from the half
// resolution ones around it that hold its surface (the same depth, the
// same way round), nearer ones first, as rt_gi.wgsl `cs_gi_filter`. The
// cover takes them from further around: the filter evened the light out,
// and the cover's own noise would show against it.
@compute @workgroup_size(8, 8)
fn cs_gloss_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    if (depth <= 0.0 || !glossy(textureLoad(gbuf_tex, pixel, 0).z)) {
        textureStore(out_gloss, pixel, vec4<f32>(0.0));
        return;
    }
    let dist = distance(unproject(pixel, depth), params.camera.xyz);
    let face = face_normal(pixel, normal_at(pixel, depth));
    // a half resolution pixel is the first of its 2×2
    let centre = vec2<f32>(pixel) * 0.5;
    let base = vec2<i32>(floor(centre));
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    var cover = 0.0;
    var cover_weight = 0.0;
    for (var y = -2; y <= 3; y++) {
        for (var x = -2; x <= 3; x++) {
            let q = base + vec2<i32>(x, y);
            if (any(q < vec2<i32>(0)) || any(q > last)) {
                continue;
            }
            let guide = textureLoad(gloss_guide, q, 0);
            if (guide.z <= 0.0) {
                continue;
            }
            let off = vec2<f32>(q) - centre;
            let far = dot(off, off);
            let same = exp(-abs(guide.z - dist) / (0.01 + 0.02 * dist))
                * pow(max(dot(unpack_normal(guide.xy), face), 0.0), 8.0);
            let w = exp(-far) * same;
            sum += textureLoad(gloss_color, q, 0).rgb * w;
            weight += w;
            let wide = exp(-far / 4.0) * same;
            cover += textureLoad(gloss_cover, q, 0).r * wide;
            cover_weight += wide;
        }
    }
    if (weight <= 1e-4) {
        textureStore(out_gloss, pixel, vec4<f32>(0.0));
        return;
    }
    textureStore(out_gloss, pixel, vec4<f32>(sum / weight, cover / cover_weight));
}
