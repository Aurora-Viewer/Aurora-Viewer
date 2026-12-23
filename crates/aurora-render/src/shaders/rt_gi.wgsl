// Ray-traced indirect light of the main view (rt_shadows.rs `Gi`): one
// bounce off the surfaces around, in place of GTAO's screen-space indirect
// light (frame binding 14, common.wgsl `screen_indirect`), in its units:
// irradiance over pi, which the shading multiplies by the diffuse colour.
// The sky's own light stays the hemisphere's and the probes'.
//
// `cs_gi`, at half resolution (the High ray tracing quality; Medium and Low
// trace one pixel of each 3×3 or 4×4, `params.grid`, and every pass below
// runs at that size; "half resolution" below says the traced pixels): one
// cosine-weighted ray per pixel and frame
// from the receiver depth, including the solid texels of blended faces
// (the first pixel of each 2×2, always: see `cs_gi`),
// nearest hit. The light is gathered about the mesh's smooth normal where
// the prepass drew it (rt_history.wgsl `smooth_normal`), as the shading
// takes it: about the triangle's, a mesh drawn smooth over few triangles
// showed each one as a block of its own light (#993, as GTAO's). The rays
// start off the triangle's. A hit the view sees takes last frame's lit colour from the
// scene copy (so the local lights and the light already bounced come back
// too); one it does not see is shaded here (gi_hit.wgsl `gi_hit_radiance`,
// by the sky's lighting model as the view's pixels are: the sun, the sky's
// ambient by what the traced probes see of the sky, the probes' bounced
// light at the indirect light's strength (gi.rs; the light bounced more
// than once), what a mirroring face mirrors, and the point lights, a ray to the sun and one to a
// lamp drawn among them where the view traces their shadows; measured in a
// room its lamps light, such hits gave half the light of the same seen on
// screen before the lamps were counted, and 85 % with them, the rest being
// the light bounced once already);
// a miss brings nothing. The ray is not the pixel's light as it is: a face
// lit by a few bright places (a patch of sun on the ground beside it) finds
// them with a ray in many, and its pixels disagree for as long. ReSTIR GI
// (Ouyang et al. 2021, "ReSTIR GI: Path Resampling for Real-Time Path
// Tracing") keeps for each pixel the hit worth the most to it, its `Pick`:
// the ray's hit is weighed against the pixel's pick of last frame by the
// light each brings (resampled importance sampling, as rt_lights.wgsl
// chooses its lamps), and one of the two stays.
// `cs_gi_reuse`: the picks of `NEIGHBOURS` pixels around on the same face
// are weighed in too, each as this pixel would receive its hit (the paper's
// Jacobian), so the light found by one pixel serves those around; shadow
// rays keep it from crossing what stands between, and count only the
// neighbours that could have found the hit themselves (the paper's
// unbiased form), each by how likely it was to find it (the balance
// heuristic), so no light is lost or gained by it and a hit lights no
// pixel more than the one that found it. The pick left
// lights the pixel this frame and goes no further: a pixel's pick of last
// frame is of its own rays alone. (Kept for the next frame, as ReSTIR
// does for lamps, a pick taken from a neighbour is weighed again by the
// pixels around it at every frame: measured, the plaza's indirect light
// ended a third too bright.) That light
// is blended with last frame's, reprojected (`kept`), until
// `params.half.w` frames; a pixel that finds its surface in none of the
// history's pixels around starts again. Last frame's is taken as the
// denoiser's first pass left it (`prev_fed`), as SVGF feeds its history.
// Where the light changed lately (`light_changed`: a lamp switched, moved
// or dimmed, the sun's or the sky's light jumped; rt_light_changes.rs),
// the history holds two frames and a pick whose hit is there is left: a
// lamp gone out would go on lighting the room for the history's length.
// Near a lamp that moves both hold fewer frames (`lamps_fresh`).
// Its guide keeps the luminance's second moment beside, for the denoiser
// (rt_denoise.wgsl), which then filters the half resolution.
// `cs_gi_filter`, at full resolution: the denoised half resolution brought
// up, through the nearest half resolution pixels at the same depth.
// `cs_gi_sky`, at half resolution, with the traced probes: what each pixel
// sees of the sky, the share of the sky's ambient that reaches it
// (`cs_gi_filter` brings it up in the result's alpha), and what its
// reflection sees of the place, the share of the default reflection probe
// it keeps. Each is the pixel's own rays, a ray a frame, kept from frame to
// frame (`gi_sky_pixel`), and pooled with those of its surface around
// before it is brought up (rt_denoise.wgsl `cs_atrous_shares`).

// After rt_common.wgsl, rt_view.wgsl, rt_light.wgsl, rt_history.wgsl and
// wgpu_ray_query's enable (rt_shadows.rs `source`).

struct Params {
    // This frame's projection (with the prepass's jitter), its inverse, and
    // last frame's.
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    prev_clip_from_world: mat4x4<f32>,
    // xyz the eye, this frame's and last frame's.
    camera: vec4<f32>,
    prev_camera: vec4<f32>,
    lit: HitLight,
    // full resolution: width, height, 1 / width, 1 / height
    screen: vec4<f32>,
    // half resolution: width, height; z: the strength (Indirect light
    // intensity, as GTAO's); w: the frames the history averages at most
    // (rt_shadows.rs `gi_history_frames`: half a second of them)
    half: vec4<f32>,
    // x: the rays' reach (m), y: 1 when the avatars' top level is traced,
    // 2 when it holds placed faces that move as well (`placed_hit`),
    // z: the frame's number, w: 1 when last frame's history is valid.
    mode: vec4<f32>,
    // Where the light changed lately (rt_light_changes.rs): xyz a ball's
    // centre, w its radius.
    changed: array<vec4<f32>, 8>,
    // x: how many of them, y: 1 when it changed everywhere, z: the frames
    // the history averages at most where it did; w: how many things move
    // (`movers`).
    changes: vec4<f32>,
    // x: the point lights (`lights`), y: 1 when their shadows are traced,
    // z: 1 when one of them moved since the last frame, w: the view has
    // a receiver texture for fading materials.
    lamps: vec4<f32>,
    // The view `scene_tex` was drawn with, and xy: its size, z: 1 when
    // there is one, w: 1 when `scene_depth_tex` is its depth. Last frame's
    // and the screen's, but for a frame with no history: the view's last
    // frame kept for a photo, with its depth, or none.
    scene_clip_from_world: mat4x4<f32>,
    scene_world_from_clip: mat4x4<f32>,
    scene: vec4<f32>,
    // The places the reflection passes are drawn from (`gi_points`): xyz,
    // w 1 when there is one. 0: the reflection probe captured this frame,
    // 1: in front of the mirror.
    points: array<vec4<f32>, 2u + PICTURES>,
    // The traced pixels' grid (RtTuning, the ray tracing quality): x the
    // screen pixels a side of one (`params.half` is the screen over it,
    // each the first pixel of its block), y one over x, z the neighbours
    // whose picks `cs_gi_reuse` weighs (`NEIGHBOURS` at most); w the
    // diagnosis of the passes' cost (`AURORA_RT_GI_DIAG`, rt_shadows.rs
    // `GiDiag`), 0 without one: `DIAG_*`.
    grid: vec4<f32>,
    // Last frame's clip position of this frame's (x, y, depth, 1) on a
    // still surface, through neither eye's place in the region and with
    // neither frame's jitter (rt_shadows.rs `prev_clip_from_clip`).
    prev_clip_from_clip: mat4x4<f32>,
    // xy: last frame's jitter less this frame's, in pixels: how far from
    // that place last frame's pixels showed the surface.
    jitter_back: vec4<f32>,
    // Where the see-through rigged layers of each skeleton take the place's
    // light (`fiber_place`, rt_shadows.rs `fiber_places`): xyz the place, w
    // its palette's first entry plus one, 0 for an empty slot.
    fibers: array<vec4<f32>, FIBER_SLOTS>,
    // The things that moved since the last frame (`movers_fresh`,
    // rt_movers.rs), three vectors each: the middle of its box and the step
    // it made (m); the box's half sizes along its way, across and up, and
    // the radius of a disc as large as its faces; its way (xy).
    movers: array<vec4<f32>, 3u * MOVERS>,
    // a place from last frame's eye, by its clip space of then without its
    // jitter (`seat_then`)
    prev_eye_from_clip: mat4x4<f32>,
};

// rt_shadows.rs `FIBER_SLOTS`.
const FIBER_SLOTS: u32 = 64u;
// types.rs `IMPOSTOR_CAPTURES`: the impostors' pictures of a frame, whose
// places follow the two of `gi_points` in `params.points`.
const PICTURES: u32 = 2u;
// rt_movers.rs `MAX_MOVERS`.
const MOVERS: u32 = 8u;

// Frames the history averages at most on a surface that moved on its own,
// whose light changes as it goes.
const HISTORY_MOVING: f32 = 8.0;
// Rays a pixel traces on a frame with no history.
const RESET_RAYS: u32 = 16u;
// The brightest a sample counts (its luminance, in the lit colour's units):
// a rare ray that meets a lamp would leave a bright speck for the history's
// length.
const SAMPLE_MAX: f32 = 8.0;
// The rays a pick of last frame stands for at most (ReSTIR's M): past it a
// new ray would no longer weigh against it, and a light that changed would
// stay. Fewer on a surface that moved on its own.
const PICK_RAYS: f32 = 20.0;
// How far a lamp may go while the history holds its light at a place, over
// its distance to the place (`lamps_fresh`). Measured with a lamp carried
// at 3 m/s across a room at night, 60 frames a second: the room's indirect
// light 2.2 levels of 255 off on average with the whole history, 1.9 with a
// tenth, 0.9 with this (0.3 between two runs of the same), for a twentieth
// more grain.
const LAMP_LAG: f32 = 0.03;
const PICK_RAYS_MOVING: f32 = 8.0;
// How far a thing that moves may go while the history holds its light at a
// place, over its distance to the place, and the least that distance counts
// as (m): `movers_fresh`.
const MOVER_LAG: f32 = 0.05;
const MOVER_NEAR: f32 = 0.25;
// How many steps before last frame's place the older rays of a pick started
// (`moved_share`): a quarter of its eight each, one frame in nine given up.
const MOVED_AGES: vec4<f32> = vec4<f32>(0.0, 3.0, 7.0, 15.0);
// How far outside the box of a thing that moves its own surface may be (m).
const ON_MOVER: f32 = 0.02;
// The changes the diagnosis `AURORA_RT_AB` takes out again in one launch,
// and whether this frame runs with one (`params.jitter_back.z`,
// rt_shadows.rs `gi_parts`). #5720's three: `follows`, the facing test of
// `seen_before`, `TWIN`; the facing weight of `cs_gi_filter`; and what a
// turn stretches of the shares' history (`gi_sky_start`). A launch has all
// five.
const PART_STILL: u32 = 1u;
const PART_FACING: u32 = 2u;
const PART_TWIN: u32 = 4u;
const PART_CREASE: u32 = 8u;
const PART_STRETCH: u32 = 16u;
const PART_TURN: u32 = 32u;
// A surface that moves keeps a still one's frames while its last few agree
// with them (rt_history.wgsl `settled_frames`).
const PART_SETTLE: u32 = 64u;
// A pixel nothing is kept for begins with the probes' light (`started`).
const PART_START: u32 = 128u;
// A still surface keeps fewer frames near what moves (`movers_fresh`).
const PART_WAKE: u32 = 256u;
// `lamp`: a kept hit whose light a lamp's move changed goes without the rays
// it stood for (`rays_for`).
const PART_LAMP: u32 = 512u;
// The long history of a surface that moves is brought to its last few frames
// where a patch of the surface agrees that its light changed (`caught_up`).
const PART_SKIN: u32 = 1024u;
// The frames that light counts for: at the scale of the settled light beside
// the pixel, and with none beside it to tell the scale.
const START_FRAMES: f32 = 8.0;
const START_BLIND: f32 = 4.0;
// The pixels looked at for settled light, nearest first, how many of them
// are enough, the furthest (in pixels of the screen), and the most the
// probes' light is scaled up or down by.
const START_TRIES: u32 = 12u;
const START_FOUND: u32 = 4u;
const START_REACH: f32 = 80.0;
const START_SCALE: f32 = 4.0;
fn part(which: u32) -> bool {
    return (u32(params.jitter_back.z) & which) != 0u;
}
// The pixels around whose picks a pixel weighs at most (`params.grid.z`
// says how many), and how far they are taken (screen pixels). Two: four
// took a tenth more of the grain out for half as much time again in the
// reuse.
const NEIGHBOURS: u32 = 2u;
const NEIGHBOUR_REACH: f32 = 60.0;
// A pixel whose history averages fewer frames than this (one that just lost
// it: the view moved, or a jitter of the projection put another leaf there)
// shows its few rays nearly as they are; their light is held to
// `FRESH_GAIN` times what last frame's pixels around it had (`around`).
const FRESH_FRAMES: f32 = 4.0;
const FRESH_GAIN: f32 = 3.0;
// How many frames history borrowed from the leaves around may count for
// (`kept`): with only `FRESH_FRAMES` the edges of leaves and twigs kept too
// little and still sparkled. Clamped all the while (`cs_gi_reuse`).
const LOOSE_FRAMES: f32 = 16.0;

// The screen pixels a side of a traced pixel (`params.grid`).
fn grid_step() -> i32 {
    return i32(params.grid.x + 0.5);
}

// `AURORA_RT_GI_DIAG`'s variants (`params.grid.w`), each leaving out one
// part of the work to measure it, the image with it: the view's rays take
// the posed faces as opaque (no alpha test), or leave them out (and so do
// the reuse's shadow rays), the hits the view does not see are lit with
// no shadow ray, or the probes are read with no visibility ray.
const DIAG_POSED_OPAQUE: u32 = 1u;
const DIAG_NO_POSED: u32 = 2u;
const DIAG_NO_HIT_SHADOWS: u32 = 3u;
const DIAG_NO_PROBE_RAYS: u32 = 4u;
// The views of what the probes give a pixel of the screen, in the indirect
// light's place (`cs_gi_filter`): where its read took its answer from
// (gi_sample.wgsl `gi_shares`: black the first cascade, green a coarser
// one, blue shut away by hidden probes, red nothing, the open sky's
// ambient), the sky's share alone, and the traced light alone.
const DIAG_VIEW_SHARES: u32 = 5u;
const DIAG_VIEW_SKY: u32 = 6u;
const DIAG_VIEW_LIGHT: u32 = 7u;
// The sky's share of each pixel as the probes alone give it, with no ray of
// the pixel's own (`gi_sky_pixel`): to compare the image and the cost.
const DIAG_SKY_PROBES: u32 = 8u;
// A view, as `DIAG_VIEW_*`: the frames each pixel's share of the sky
// averages (`gi_sky_pixel`), green with its whole history, red with none,
// and blue over a surface taken for one that moved on its own.
const DIAG_VIEW_SKY_FRAMES: u32 = 9u;
// The sky's share each traced pixel's own rays give, `SKY_REFERENCE_RAYS`
// of them summed with none of its neighbours': what `gi_sky_pixel` should
// come to, to compare a still view with.
const DIAG_SKY_REFERENCE: u32 = 10u;
// The viewer's share on the left half of the screen and
// `DIAG_SKY_REFERENCE`'s on the right: where they differ, the middle of
// the screen shows a line.
const DIAG_SKY_SPLIT: u32 = 11u;
// What each pixel's reflection sees of the place as the probes alone give
// it (how open the place is, gi_sample.wgsl `gi_sky_view`), with no ray of
// the pixel's own (`open_seen`): to compare the image and the cost.
const DIAG_OPEN_PROBES: u32 = 12u;
// Both shares as each pixel's own rays and its history give them, with none
// of its surface's around (rt_denoise.wgsl `cs_atrous_shares` pools
// nothing): to compare the image and the cost.
const DIAG_SKY_ALONE: u32 = 13u;
// Both shares as `SKY_FRESH_RAYS` of each traced pixel's own give them at
// each frame, with no history and none of its neighbours': what
// `gi_sky_pixel` should come to on a body that moves, where
// `DIAG_SKY_REFERENCE`'s two seconds of frames are behind as well.
const DIAG_SKY_FRESH: u32 = 14u;

fn diag() -> u32 {
    return u32(params.grid.w + 0.5);
}

// Whether the avatars' level is traced: there are posed faces, and no
// diagnosis leaves them out.
fn posed_traced() -> bool {
    return params.mode.y > 0.5 && diag() != DIAG_NO_POSED;
}
// The most a neighbour's pick gains or loses by this pixel being nearer its
// hit or more in front of it than the neighbour is (past it the pick is
// left), and the most a pick's weight is kept at: past them one pick would
// outshine the rest for its whole stay.
const JACOBIAN_MAX: f32 = 4.0;
const WEIGHT_MAX: f32 = 1.0e4;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;

// cs_gi, cs_gi_reuse and cs_gi_sky
// the guide (rt_history.wgsl `pack_normal`): z the distance, w the
// luminance's second moment
@group(0) @binding(3) var prev_guide: texture_2d<f32>;
@group(0) @binding(4) var scene_tlas: acceleration_structure;
@group(0) @binding(5) var posed_tlas: acceleration_structure;
// the depth prepass's motion (rt_history.wgsl), or black without it
@group(0) @binding(12) var motion_tex: texture_2d<f32>;

// cs_gi
// last frame's lit scene (the scene copy, not yet made this frame)
@group(0) @binding(8) var scene_tex: texture_2d<f32>;
// the depth `scene_tex` was drawn with, when it is kept beside it
// (`params.scene.w`); this frame's opaque prepass otherwise
@group(0) @binding(21) var scene_depth_tex: texture_depth_2d;
// the weather's memory, for the snow lying where a ray lands (rt_snow.wgsl)
@group(0) @binding(30) var snow_memory: texture_2d<f32>;
// last frame's picks (`Pick`): xyz the hit, w its rays and normal
// (`pack_tail`); rgb the hit's light, a the pick's weight
@group(0) @binding(14) var prev_hit: texture_2d<f32>;
@group(0) @binding(15) var prev_pick: texture_2d<f32>;
// this frame's
@group(0) @binding(16) var out_hit: texture_storage_2d<rgba32float, write>;
@group(0) @binding(17) var out_pick: texture_storage_2d<rgba16float, write>;
// The frame's point lights: for the hits the view does not see (cs_gi), and
// for those that move (`lamps_fresh`).
@group(0) @binding(20) var<storage, read> lights: array<Light>;

// cs_gi_reuse
// last frame's history: a the frames it averages (its rgb is `prev_fed`'s
// before the denoiser)
@group(0) @binding(2) var prev_color: texture_2d<f32>;
@group(0) @binding(6) var out_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var out_guide: texture_storage_2d<rgba16float, write>;
// last frame's history after the denoiser's first pass (rt_denoise.wgsl
// `cs_atrous` at a step of one pixel): rgb
@group(0) @binding(13) var prev_fed: texture_2d<f32>;
// The mean luminance of each pixel's last `HISTORY_MOVING` frames' light
// (in r) and of all it averages (in g), beside the history: what
// `settled_frames` and `caught_up` hold a moving surface's long history
// against.
@group(0) @binding(31) var prev_fast: texture_2d<f32>;
@group(0) @binding(32) var out_fast: texture_storage_2d<rg32float, write>;
// this frame's picks, as `cs_gi` left them (cs_gi_sky reads the hits' too,
// for `ray_missed`)
@group(0) @binding(18) var hit_tex: texture_2d<f32>;
@group(0) @binding(19) var pick_tex: texture_2d<f32>;

// cs_gi_filter (its own bind group: it reads what the denoiser wrote)
@group(0) @binding(9) var gi_color: texture_2d<f32>;
@group(0) @binding(10) var gi_guide: texture_2d<f32>;
@group(0) @binding(11) var out_gi: texture_storage_2d<rgba16float, write>;
// `cs_gi_sky`'s traced pixels: x what each sees of the sky and y what its
// reflection sees of the place, z and w the rays each is the mean of
// (w: `DIAG_VIEW_SKY_FRAMES`'s, in its view). `cs_gi_filter` reads them
// (`sky_tex`) as rt_denoise.wgsl `cs_atrous_shares` leaves them.
@group(0) @binding(21) var out_sky: texture_storage_2d<rgba16float, write>;
@group(0) @binding(22) var sky_tex: texture_2d<f32>;
// What the reflection of each pixel of the screen sees of the place, read
// by the shading (common.wgsl `screen_open`): `cs_gi_filter` brings it up
// from the traced pixels as it does the light and the sky's share. Read
// from the traced pixels as they are, a ray a frame showed as grain on a
// shiny face for as long as the eye moved, when its history is shortest.
@group(0) @binding(24) var out_open: texture_storage_2d<rgba8unorm, write>;
// how open the places of `params.points` are, in r (`gi_points`)
@group(0) @binding(23) var out_points: texture_storage_2d<rgba16float, write>;
// cs_gi_sky: the translucent layer's surface (the layer prepass's), and
// what the shading reads of each traced pixel: the layer's distance, how
// open the opaque surface is, and what the layer sees of the sky and of
// the place; under them (a second image's height down) the light bounced
// onto the layer
@group(0) @binding(25) var sky_layer: texture_2d<f32>;
@group(0) @binding(26) var out_shading_sky: texture_storage_2d<rgba16float, write>;
// cs_gi_sky: each traced pixel's share of the sky in r and its reflection's
// share of the place in g, each with the frames it averages (`pack_sky`),
// and in b and a the mean of the normals the sky's share's rays were cast
// about (`pack_normal`), last frame's and this one's
@group(0) @binding(27) var prev_sky: texture_2d<f32>;
@group(0) @binding(28) var out_sky_kept: texture_storage_2d<rgba32float, write>;
// cs_gi_sky: one per 8×8 tile of the traced pixels, row by row: 1 when
// its pixels' shares have rays to pool (`shares_differ`; rt_denoise.wgsl
// `tiles`, which `cs_atrous_shares` reads: the others are left as they
// are), from what each pixel says of them (`share_marks`)
@group(0) @binding(29) var<storage, read_write> sky_tiles: array<u32>;
var<workgroup> sky_tile_marks: atomic<u32>;
// The sky's pass: its group's pixels with their own rays, those of them
// with no history, and those a turn of their face took rays from
// (`gi_sky_start`, `SKY_ALONE_PART`).
var<workgroup> sky_group_own: atomic<u32>;
var<workgroup> sky_group_fresh: atomic<u32>;
var<workgroup> sky_group_turned: atomic<u32>;

// `c` no brighter than `SAMPLE_MAX`, its colour kept: held channel by
// channel, a strong coloured light turned towards white.
fn capped(c: vec3<f32>) -> vec3<f32> {
    // (a light past any a lamp gives first: scaling it would leave no number)
    let bounded = min(c, vec3<f32>(1.0e4));
    return bounded * min(1.0, SAMPLE_MAX / max(luma(bounded), 1e-6));
}

// `c` as a 16-bit float holds it, each channel rounded up or down by the
// chance `u` so that its mean is `c`, for a value kept from frame to frame.
// A store rounds as the card does, and one that rounds down takes a little
// of the light at every frame: measured over the 128 frames the history
// holds at 240 frames a second, a room's wall was 3 levels of 255 darker
// than at 60, and 4 darker than with no history. (rt_denoise.wgsl has the
// same.)
fn dithered(c: vec3<f32>, u: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(65504.0));
    // a 16-bit float's steps: 1024 to each power of two, down to 2^-24
    let e = max(floor(log2(max(x, vec3<f32>(1.0e-30)))), vec3<f32>(-14.0));
    let step = exp2(e - vec3<f32>(10.0));
    let q = x / step;
    let lo = floor(q);
    return (lo + vec3<f32>(u < (q - lo))) * step;
}

// The share of a frame in the history of the light at `p`, `slowest` where
// no lamp moves: the light a lamp that moves carries with it goes as far,
// and a history of half a second trailed it across a room. Each lamp's share
// is its step over what `LAMP_LAG` of its distance allows, and they are
// weighed by their light at `p` among the lamps', the sky's and the sun's:
// under the day's light a lamp that moves shortens nothing.
fn lamps_fresh(p: vec3<f32>, slowest: f32) -> f32 {
    // the frames no lamp moves, which is most of them, read no light
    if (params.lamps.z < 0.5) {
        return slowest;
    }
    // what the sky and the sun give a face, as `lamp_light` counts a lamp's
    var all = luma(params.lit.sky_zenith.rgb);
    if (params.lit.light.w > 0.5) {
        all += luma(params.lit.sun_color.rgb) / PI;
    }
    var fresh = all * slowest;
    let count = min(u32(params.lamps.x), HIT_LIGHTS);
    for (var i = 0u; i < count; i++) {
        let lt = lights[i];
        let d = distance(lt.pos_radius.xyz, p);
        if (lt.source.y > 0.5 || d >= lt.pos_radius.w) {
            continue;
        }
        let f = max(lt.color_falloff.w, 0.0);
        let x = 1.0 - clamp((d / lt.pos_radius.w + f) / (1.0 + f), 0.0, 1.0);
        let w = luma(lt.color_falloff.rgb) * 2.0 * x * x / PI;
        all += w;
        fresh += w * clamp(lt.source.z / (LAMP_LAG * max(d, 0.5)), slowest, 1.0);
    }
    return fresh / max(all, 1e-6);
}

// The share of a frame in the history of what a still surface at `p`
// receives, `slowest` where nothing moves. What goes by lights the floor
// beside it and hides the sky from it, and the floor kept half a second of
// both: a vehicle drew streaks of its ground's colour behind it, and dark
// ones. The share is the thing's step over what `MOVER_LAG` of its distance
// allows, by the square of how much of the place's view it fills: a car
// that goes by renews the floor beside it at each frame, and the one across
// the street nothing.
fn movers_fresh(p: vec3<f32>, slowest: f32) -> f32 {
    var fresh = 0.0;
    let count = min(u32(params.changes.w), MOVERS);
    for (var i = 0u; i < count; i++) {
        let at = params.movers[3u * i];
        let size = params.movers[3u * i + 1u];
        let way = params.movers[3u * i + 2u].xy;
        let d = p - at.xyz;
        let q = vec3<f32>(dot(way, d.xy), way.x * d.y - way.y * d.x, d.z);
        let near = length(max(abs(q) - size.xyz, vec3<f32>(0.0)));
        let share = size.w / (size.w + near);
        fresh += share * share * at.w / (MOVER_LAG * max(near, MOVER_NEAR));
    }
    return clamp(fresh, slowest, 1.0);
}

// How far what `p` lies on moved since the last frame, or zero. The
// prepass's motion tells a surface that moves from the camera's own move
// only past a pixel and a half (rt_history.wgsl `back_from`): a vehicle
// that rolls out, or that the view goes along with, still changes what each
// of its hits is worth.
fn step_of(p: vec3<f32>) -> vec3<f32> {
    let count = min(u32(params.changes.w), MOVERS);
    for (var i = 0u; i < count; i++) {
        let d = p - params.movers[3u * i].xyz;
        let way = params.movers[3u * i + 2u].xy;
        let q = vec3<f32>(dot(way, d.xy), way.x * d.y - way.y * d.x, d.z);
        if (all(abs(q) <= params.movers[3u * i + 1u].xyz + vec3<f32>(ON_MOVER))) {
            return vec3<f32>(way, 0.0) * params.movers[3u * i].w;
        }
    }
    return vec3<f32>(0.0);
}

// A direction about `n`, more of them where the cosine is larger.
fn cosine_dir(n: vec3<f32>, u: vec2<f32>) -> vec3<f32> {
    let r = sqrt(u.x);
    let phi = 2.0 * PI * u.y;
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    let t = vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
    let bt = vec3<f32>(b, s + n.y * n.y * a, -n.y);
    return normalize(t * (r * cos(phi)) + bt * (r * sin(phi)) + n * sqrt(max(1.0 - u.x, 0.0)));
}

// Where `p` is in `scene_tex`, the lit scene of a frame before this one
// (its pixels), or negative where that frame did not show it.
fn scene_pixel(p: vec3<f32>) -> vec2<f32> {
    if (params.scene.z < 0.5) {
        return vec2<f32>(-1.0);
    }
    let clip = params.scene_clip_from_world * vec4<f32>(p, 1.0);
    if (clip.w <= 0.0) {
        return vec2<f32>(-1.0);
    }
    let ndc = clip.xy / clip.w;
    if (any(abs(ndc) >= vec2<f32>(1.0))) {
        return vec2<f32>(-1.0);
    }
    return (ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * params.scene.xy;
}

// The step of the nearest thing on the move that `p` stands beside, no
// further from it than it is wide, or zero.
fn step_beside(p: vec3<f32>) -> vec3<f32> {
    let count = min(u32(params.changes.w), MOVERS);
    var step = vec3<f32>(0.0);
    var least = 1.0;
    for (var i = 0u; i < count; i++) {
        let d = p - params.movers[3u * i].xyz;
        let size = params.movers[3u * i + 1u];
        let way = params.movers[3u * i + 2u].xy;
        let q = vec3<f32>(dot(way, d.xy), way.x * d.y - way.y * d.x, d.z);
        let near = length(max(abs(q) - size.xyz, vec3<f32>(0.0))) / size.w;
        if (near < least) {
            least = near;
            step = vec3<f32>(way, 0.0) * params.movers[3u * i].w;
        }
    }
    return step;
}

// The lit colour last frame showed at `then`, on a surface facing `n`, and
// 1; or zero. It showed it only if its surface there was `then`, as its
// guide says (half resolution: the distance from last frame's eye and the
// normal, which faced that eye). A view that went through a thin wall saw
// its other side there, and its outer light lit the room for a second.
// (Looser than the photo's: the guide is of the 2×2's first pixel, a little
// off `then` on a face seen aslant.)
fn shown_then(then: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let before = scene_pixel(then);
    if (before.x < 0.0) {
        return vec4<f32>(0.0);
    }
    let q = min(vec2<i32>(before * params.grid.y), vec2<i32>(params.half.xy) - vec2<i32>(1));
    let was = textureLoad(prev_guide, q, 0);
    let expected = distance(then, params.prev_camera.xyz);
    if (params.mode.w < 0.5 || was.z <= 0.0 || abs(was.z - expected) > 0.05 + 0.03 * expected
        || dot(unpack_normal(was.xy), n) < 0.5) {
        return vec4<f32>(0.0);
    }
    // The colour of the pixel the guide describes, not of `before`: on a
    // leaf or a twig against the sky the two differ under a jittered
    // projection, and `before` showed the sky behind (the clouds' light
    // crawled over the leaves).
    let shown_at = min(q * grid_step(), vec2<i32>(params.scene.xy) - vec2<i32>(1));
    return vec4<f32>(textureLoad(scene_tex, shown_at, 0).rgb, 1.0);
}

// What the view shows of a hit: last frame's lit colour there, and the
// normal of what it shows.
struct Seen {
    light: vec3<f32>,
    normal: vec3<f32>,
    seen: bool,
};

// Last frame's lit colour where the view sees `p` (the view's depth this
// frame finds it in front), met along `dir`; `seen` false where it does
// not. Its normal is the depth's there: the hit's own (rt_common.wgsl
// `surface_at`) reads its face's vertices, a quarter of the pass's time
// when every hit asked for it. What `moved` is looked for where it was then:
// at `p`, that picture already shows what the vehicle left or had not
// reached, its hits were lit by the probes alone and the road behind it was
// up to a sixth darker than at rest.
//
// The ground beside a vehicle is lit by where the vehicle stands, and so is
// looked for where it was from it, then where it is: last frame's picture
// has its shade a frame's drive behind, half a metre at 30 m/s, where the
// light under a bumper doubles within one. Read there bounce after bounce,
// the road under a bus went to two thirds of its light at rest, and its back
// lost the road's colour.
fn seen_before(p: vec3<f32>, dir: vec3<f32>, moved: bool) -> Seen {
    var out = Seen(vec3<f32>(0.0), vec3<f32>(0.0, 0.0, 1.0), false);
    if (params.scene.w > 0.5) {
        // A photo: what the view kept for it shows of `p`, by that view's
        // own depth and not this frame's. A tile of a photo sees its part
        // alone, and a hit lit one way in a tile and another in the next
        // drew the tiles' edges on the walls. (The caller reads the hit's
        // own normal: this depth is not `normal_at`'s.)
        let at = scene_pixel(p);
        if (at.x < 0.0) {
            return out;
        }
        let px = vec2<i32>(at);
        let d = textureLoad(scene_depth_tex, px, 0);
        if (d <= 0.0) {
            return out;
        }
        let ndc = (vec2<f32>(px) + vec2<f32>(0.5)) / params.scene.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
        let shown = params.scene_world_from_clip * vec4<f32>(ndc, d, 1.0);
        if (distance(shown.xyz / shown.w, p) > 0.05 + 0.01 * distance(p, params.camera.xyz)) {
            return out;
        }
        out.light = textureLoad(scene_tex, px, 0).rgb;
        out.seen = true;
        return out;
    }
    let clip = params.clip_from_world * vec4<f32>(p, 1.0);
    if (clip.w <= 0.0) {
        return out;
    }
    let ndc = clip.xy / clip.w;
    if (any(abs(ndc) >= vec2<f32>(1.0))) {
        return out;
    }
    let px = vec2<i32>((ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * params.screen.xy);
    let d = textureLoad(depth_tex, px, 0);
    // A blended receiver is absent from scene_tex. Its guide must never
    // turn the colour behind it into a second bounce from its surface.
    if (d <= 0.0 || d != textureLoad(scene_depth_tex, px, 0)) {
        return out;
    }
    let there = unproject(px, d);
    let eye_dist = distance(p, params.camera.xyz);
    if (distance(there, p) > 0.05 + 0.01 * eye_dist) {
        return out;
    }
    let n = normal_at(px, d);
    // The hit is the face the view shows only if it lies in that face and
    // the ray met it from its front. Within the reach above there is also
    // the other side of what is thin, and what touches it: the sole of a
    // foot, a few centimetres under the lit top of the shoe the view shows
    // and over the ground. A ray from the ground under the foot took the
    // sunlit shoe's colour for the sole's, and the ground glowed in the
    // avatar's own shadow, more at each frame where the view showed the
    // ground itself there (2026-12-03, grid report: a "heat" under the
    // feet). Such a hit is lit as one the view does not show.
    if (part(PART_FACING) && (dot(n, dir) > 0.0 || abs(dot(n, there - p)) > 0.01 + 0.003 * eye_dist)) {
        return out;
    }
    var step = vec3<f32>(0.0);
    if (moved) {
        step = step_of(p);
    } else if (part(PART_WAKE)) {
        step = step_beside(p);
    }
    var was = shown_then(p - step, n);
    if (was.a < 0.5 && !moved && any(step != vec3<f32>(0.0))) {
        was = shown_then(p, n);
    }
    if (was.a < 0.5) {
        return out;
    }
    out.light = was.rgb;
    out.normal = select(n, -n, dot(n, dir) > 0.0);
    out.seen = true;
    return out;
}

// The guide's normal (rt_history.wgsl `pack_normal`).
fn unpack_normal(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// A surface's light of last frame: rgb, the frames it averages (0 without
// any) and the second moment of its luminance.
struct Kept {
    color: vec3<f32>,
    count: f32,
    moment: f32,
    // the mean luminance of its last few frames (`prev_fast`), read only on
    // a surface that moves
    fast: f32,
    // and of all of them, neither ever smoothed (`caught_up`)
    long: f32,
    // the history came from the leaves around (`kept`'s last resort)
    loose: bool,
};

// Whether last frame's half resolution pixel `q` held the surface `back`
// describes, facing `n`: its guide in `g`.
fn held(q: vec2<i32>, back: Back, n: vec3<f32>, g: ptr<function, vec4<f32>>) -> bool {
    if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.half.xy))) {
        return false;
    }
    let was = textureLoad(prev_guide, q, 0);
    *g = was;
    return was.z > 0.0 && abs(was.z - back.expected) < back.tolerance && dot(unpack_normal(was.xy), n) > 0.9;
}

// How much of its worth a surface's history keeps this frame, in
// [`SPREAD_LEAST`, 1]. A face seen edge-on that turns to the eye (the eye
// going round it, or a limb turning) spreads each pixel of its history over
// several of this frame's, and that pixel's light with it: a few rays'
// worth, drawn where the face grazed the view, as wide as the face turned.
// Counted for all the frames it averaged, it stayed for as long: bands
// along the turn across a sphere or a body's skin, and the skin beside an
// arm darker than it is. The history counts for how much less of a pixel
// the face filled last frame, squared, so that this frame's rays take over
// as fast as it thins; a face that turns away or does not turn keeps all
// of it. After a quarter turn round the neon room's ball in 30 frames
// (`AURORA_DEMO_CAMERA=drift,956,1220,30,-30,660`) the ball was 4.2 / 255
// from its settled image (rms of the luminance) and banded; 1.5 so, with no
// band (2026-12-05). `n` is the face's normal, last frame's read from the
// guide on a surface that moved on its own.
const SPREAD_LEAST: f32 = 0.1;
fn spread(world: vec3<f32>, n: vec3<f32>, back: Back) -> f32 {
    var was_n = n;
    if (back.moving) {
        var g = vec4<f32>(0.0);
        let q = vec2<i32>(round((back.at - vec2<f32>(0.5)) * params.grid.y));
        if (back.at.x < 0.0 || !held(q, back, n, &g)) {
            return 1.0;
        }
        was_n = unpack_normal(g.xy);
    }
    let now = max(dot(n, normalize(params.camera.xyz - world)), 0.0) + 1e-3;
    let then = max(dot(was_n, normalize(params.prev_camera.xyz - world)), 0.0) + 1e-3;
    let share = min(then / now, 1.0);
    return max(share * share, SPREAD_LEAST);
}

// Last frame's light of the surface at `back`, facing `n`: the history
// filtered between the four half resolution pixels around where the
// surface was, those that held it. Beside an outline none may have, once
// the view moves: the neighbours' of the same face serve then, where
// starting again leaves one ray's noise.
fn kept(back: Back, n: vec3<f32>) -> Kept {
    var k = Kept(vec3<f32>(0.0), 0.0, 0.0, 0.0, 0.0, false);
    if (params.mode.w < 0.5 || back.at.x < 0.0) {
        return k;
    }
    let means = (back.moving || part(PART_SKIN)) && part(PART_SETTLE);
    // a half resolution pixel is the first of its 2×2
    let c = (back.at - vec2<f32>(0.5)) * params.grid.y;
    let corner = vec2<i32>(floor(c));
    let f = c - floor(c);
    var weight = 0.0;
    var g = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if (w < 1e-3 || !held(corner + o, back, n, &g)) {
            continue;
        }
        k.color += textureLoad(prev_fed, corner + o, 0).rgb * w;
        k.count += textureLoad(prev_color, corner + o, 0).a * w;
        k.moment += g.w * w;
        if (means) {
            let m = textureLoad(prev_fast, corner + o, 0).rg * w;
            k.fast += m.x;
            k.long += m.y;
        }
        weight += w;
    }
    if (weight < 1e-3) {
        weight = 0.0;
        let near = vec2<i32>(round(c));
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let q = near + vec2<i32>(x, y);
                if (!held(q, back, n, &g)) {
                    continue;
                }
                k.color += textureLoad(prev_fed, q, 0).rgb;
                k.count += textureLoad(prev_color, q, 0).a;
                k.moment += g.w;
                if (means) {
                    let m = textureLoad(prev_fast, q, 0).rg;
                    k.fast += m.x;
                    k.long += m.y;
                }
                weight += 1.0;
            }
        }
    }
    // None of the same face either: in foliage, where a jitter of the
    // projection or a turn of the view puts each pixel on another leaf, the
    // leaves around at about the same distance, whatever they face, for
    // `LOOSE_FRAMES` at most. Starting again there left one ray's light on
    // each, and the leaves sparkled.
    var loose = false;
    if (weight < 1e-3) {
        weight = 0.0;
        let near = vec2<i32>(round(c));
        // a 3 x 3 first, then a 5 x 5 (a twig's tip, the sky all around it)
        for (var reach = 1; reach <= 2 && weight < 0.5; reach++) {
            for (var y = -reach; y <= reach; y++) {
                for (var x = -reach; x <= reach; x++) {
                    let q = near + vec2<i32>(x, y);
                    if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.half.xy))) {
                        continue;
                    }
                    let was = textureLoad(prev_guide, q, 0);
                    if (was.z <= 0.0 || abs(was.z - back.expected) >= 2.0 * back.tolerance) {
                        continue;
                    }
                    k.color += textureLoad(prev_fed, q, 0).rgb;
                    k.count += textureLoad(prev_color, q, 0).a;
                    k.moment += was.w;
                    if (means) {
                        let m = textureLoad(prev_fast, q, 0).rg;
                        k.fast += m.x;
                        k.long += m.y;
                    }
                    weight += 1.0;
                }
            }
        }
        loose = true;
    }
    if (weight > 0.0) {
        k.color /= weight;
        k.count /= weight;
        k.moment /= weight;
        k.fast /= weight;
        k.long /= weight;
    }
    if (loose) {
        k.count = min(k.count, LOOSE_FRAMES);
    }
    k.loose = loose && weight > 0.0;
    return k;
}

// What the long history of a surface that moves (`past`) must be multiplied by
// to catch up with its light: the mean of its last few frames over the long
// history's, both of a patch of the surface around where it was. A body's
// light changes as it moves, by a little at each frame, and one pixel's few
// frames are too noisy to tell (`settled_frames`): the history held for up
// to a second the light of where a leg had been, in patches that cleared
// only once it stood, and fewer frames for all of it showed each one's rays
// instead (2026-12-22, grid report). Over the patch the noise of the few is
// that of the many, and what is left between the two is the change alone. 1
// where it is within that noise (`sigma`, one pixel's).
//
// Both means are kept beside the history and never smoothed with it: the
// smoothed history of a dark skin beside a bright one holds some of the
// bright one's light, at rest too, and brought to the few frames' it lost
// that as it moved.
const PATCH_TAPS: u32 = 12u;
fn caught_up(past: Kept, back: Back, n: vec3<f32>, sigma: f32) -> f32 {
    let centre = vec2<i32>(round((back.at - vec2<f32>(0.5)) * params.grid.y));
    var fast = past.fast;
    var slow = past.long;
    var count = 1.0;
    var g = vec4<f32>(0.0);
    for (var k = 0u; k < PATCH_TAPS; k++) {
        // a ring of four, then one of eight
        let turn = select(f32(k) * 1.5708, f32(k - 4u) * 0.7854 + 0.3927, k >= 4u);
        let q = centre + vec2<i32>(round(vec2<f32>(cos(turn), sin(turn)) * select(2.0, 5.0, k >= 4u)));
        if (!held(q, back, n, &g)) {
            continue;
        }
        let means = textureLoad(prev_fast, q, 0).rg;
        fast += means.x;
        slow += means.y;
        count += 1.0;
    }
    // (neighbours share picks: half as many that are chance's own; and a
    // twenty-fifth is no change)
    let noise = sigma / sqrt(max(0.5 * count, 1.0)) + 0.04 * slow / count + 1e-5;
    let sure = smoothstep(1.0, 2.5, abs(fast - slow) / count / noise);
    return mix(1.0, clamp(fast / max(slow, 1e-6), 0.25, 4.0), sure);
}

// The light of last frame's half resolution pixels around where the
// surface at `back` was whose history averaged `FRESH_FRAMES` or more, any
// face but the sky's, at about its distance (as `kept`'s leaves around: a
// twig before a shadowed wall was held to the wall's light, and a lit face
// a turn of the view uncovered behind a dark one to the dark one's), their
// luminance's mean without the brightest, so
// that one speck among them does not raise it; negative with fewer than
// three of them. Fresh ones are left out: held to their own level, a
// foliage that stays fresh would darken frame after frame. The 3 x 3 first,
// then the 5 x 5: a twig or a leaf's edge against the sky has too few of its
// own in the first, and went unclamped.
fn around(back: Back) -> f32 {
    let level = around_within(back, 1);
    if (level >= 0.0) {
        return level;
    }
    return around_within(back, 2);
}

fn around_within(back: Back, reach: i32) -> f32 {
    if (params.mode.w < 0.5 || back.at.x < 0.0) {
        return -1.0;
    }
    let near = vec2<i32>(round((back.at - vec2<f32>(0.5)) * params.grid.y));
    var sum = 0.0;
    var most = 0.0;
    var seen = 0.0;
    for (var y = -reach; y <= reach; y++) {
        for (var x = -reach; x <= reach; x++) {
            let q = near + vec2<i32>(x, y);
            if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.half.xy))) {
                continue;
            }
            let z = textureLoad(prev_guide, q, 0).z;
            if (z <= 0.0 || abs(z - back.expected) >= 2.0 * back.tolerance
                || textureLoad(prev_color, q, 0).a < FRESH_FRAMES) {
                continue;
            }
            let l = luma(textureLoad(prev_fed, q, 0).rgb);
            sum += l;
            most = max(most, l);
            seen += 1.0;
        }
    }
    if (seen < 3.0) {
        return -1.0;
    }
    return (sum - most) / (seen - 1.0);
}

// A pixel's pick (ReSTIR GI's reservoir): the hit kept, the light it
// sends, its normal (facing where it was traced from), the weight the
// light takes at the pixel (the paper's W) and the rays it stands for (M).
struct Pick {
    hit: vec3<f32>,
    normal: vec3<f32>,
    light: vec3<f32>,
    weight: f32,
    rays: f32,
};

fn no_pick() -> Pick {
    return Pick(vec3<f32>(0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0), 0.0, 0.0);
}

// A pick's rays (31 at most) and its normal (9 bits a side) as one whole
// number, which a 32-bit float holds as it is. One bit over them is no part
// of the pick: `missed`, whether the frame's ray met no face of the scene
// (`ray_missed`). Its sign is the pick's too (`pick_moves`): the whole
// number is never 0 for a pick, which stands for a ray at least.
const TAIL_MISSED: u32 = 8388608u;
fn pack_tail(rays: f32, n: vec3<f32>, missed: bool) -> f32 {
    let e = clamp(pack_normal(n) * 0.5 + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let q = vec2<u32>(e * 511.0 + vec2<f32>(0.5));
    return f32(u32(clamp(rays, 0.0, 31.0)) + 32u * (q.x + 512u * q.y) + select(0u, TAIL_MISSED, missed));
}

fn unpack_pick(hit: vec4<f32>, light: vec4<f32>) -> Pick {
    // (the sign is `pick_moves`')
    let bits = u32(abs(hit.w));
    let e = vec2<f32>(f32((bits >> 5u) & 511u), f32((bits >> 14u) & 511u)) / 511.0;
    return Pick(hit.xyz, unpack_normal(e * 2.0 - vec2<f32>(1.0)), light.rgb, light.a, f32(bits & 31u));
}

// Whether the ray `gi_trace_pixel` traced this frame for the pixel whose
// pick's hit is `hit` met no face of the scene within its reach: what
// `sky_seen` asks of a ray of its own, which this one is (cosine-weighted
// about the same normal, from the same place, as far, stopped by the same
// faces). `gi_sky_pixel` reads it in the place of a ray.
fn ray_missed(hit: vec4<f32>) -> bool {
    return (u32(abs(hit.w)) & TAIL_MISSED) != 0u;
}

// Whether the pick stored with `hit` is a hit on something that moves: one
// of the posed level's faces (an avatar, what it wears, a part that moves).
fn pick_moves(hit: vec4<f32>) -> bool {
    return hit.w < 0.0;
}

// Look for a front face around a one-sided back face in the same level.
// If found, the two are the sides of one thing:
// what has no two-sided material is given both by two faces back to back
// in one place (hair, leaves, cloth), and a ray takes either. Without one,
// the ray started where no light comes from, inside a closed thing or
// behind a face the view does not draw from there, and brings none: a
// one-sided face stops the light that reaches its front, as it stops the
// sun's (#3895), and its back sends none, as for the probes' rays
// (gi_trace.wgsl). A pixel's rays start a centimetre or two off its
// surface (rt_view.wgsl `ray_origin`), which is inside what rests on it or
// sinks into it: the foot of an avatar on a floor, most of all in
// mouselook, where the view shows the floor under a body it does not
// draw. Such a hit was lit as a face turned to the ray, by the probes'
// light of the open around it, and the floor under the feet took the
// skin's colour, more as its history filled (2026-12-03, grid report: a
// "heat" under the feet that stays behind when walking off).
// (Every face in the stretch is a candidate, the opaque ones too: a
// skeleton's instance takes no facing cull, rt_shadows.rs.)
// The trace checks this distance (m) each way along the ray.
const TWIN: f32 = 0.002;

// How far along its direction what a kept pick met may have gone, either
// way, and the pick still be of it (m): `follows`.
const FOLLOW: f32 = 0.5;

// Where the pick kept at `hit`, on something that moves, takes its light
// from now: how far from `origin` along its direction the first face of the
// posed level stands within `FOLLOW` of where the pick met one, negative
// when none does. A kept pick is the light of a direction. While what it
// met is still that way it is that thing's light, wherever on it: an avatar
// that walks, breathes or sways is met a little further along, and the pick
// goes with it. Once the direction is empty there, that light no longer
// arrives and the pick is let go: an avatar that walked on went on lighting
// the ground where it had stood for as long as its pick was kept
// (2026-12-03, grid report: a pale patch left under the feet of a walking
// avatar).
//
// That stretch alone is looked at. Nearer, the ray would meet the pixel's
// own avatar wherever the posed level holds it in an earlier frame's pose
// (rt_shadows.rs `pose_budget`), at every frame, and a pick let go at every
// frame is one ray's noise. So a pick stays, as it did before, when
// something else that moves comes to stand before what it met.
//
// The pick alone goes: the pixel starts again from this frame's ray, and
// its history stays, to fade as for any light that changes. #5720 looked
// for a face within 5 cm of the hit, kept such picks for fewer rays and
// began the pixel's history again when one was gone. On the grid avatars
// that stood in place failed that test at every frame, and here every step
// of a walk and every sway of a fringe: the bounced light around whatever
// moved was twice as noisy (taken out, #5972).
//
// Measured at 1600 x 1000, 60 frames a second, on an RTX 5090 (2026-12-07).
// The walk of `AURORA_DEMO_RT_WALK`: the patch 2.4 levels of 255 over the
// settled image without a test, 1.6 with this one at the same noise, 0.7
// with #5720's at 2.2 times the noise. Under the lamps at night
// (`AURORA_DEMO_LAMP_WALK`), the wall behind the walker 0.9 levels too pale
// without it and 0.2 with it. A worn skirt that sways
// (`AURORA_DEMO_SKIRT=1,worn,sway`): 2 to 3 % more noise, where its picks
// are let go; a dancing crowd of 40, the same noise. One ray for each pixel
// whose pick is on something that moves: 0.02 ms of the traced passes' 1.40
// before a standing crowd of 40.
//
// `whole`: the hit is no longer the way it was met (`step_since`), and
// something else that moves may stand before it.
fn follows(origin: vec3<f32>, hit: vec3<f32>, whole: bool) -> f32 {
    let to = hit - origin;
    let far = length(to);
    let least = max(far - FOLLOW, 0.0);
    let ray = RayDesc(0u, SOLID, select(least, 0.0, whole), far + FOLLOW, origin, to / max(far, 1e-6));
    var rq: ray_query;
    rayQueryInitialize(&rq, posed_tlas, ray);
    while (rayQueryProceed(&rq)) {
        if (stops(rayQueryGetCandidateIntersection(&rq), true, ray.dir)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let h = rayQueryGetCommittedIntersection(&rq);
    return select(-1.0, h.t, h.kind != RAY_QUERY_INTERSECTION_NONE && h.t >= least);
}

// How far what last frame's hit at `hit` lies on went since
// (`params.movers`), or zero: the hit goes along with it, and keeps the
// light of its place on it. Looked for where it had been (`follows`), what
// goes faster than `FOLLOW` a frame was lost at each: the road behind a
// vehicle at 30 m/s received a twentieth of the light of its back, and a
// dark trail followed it. Kept the same way from the pixel, it slid along
// the vehicle's underside towards the rear with the light of further in,
// where it is dark: the road there was seven levels of 255 too dark. (A
// turn, or a climb, is not in the table: such a hit is looked for within
// `FOLLOW` of where its way leads.)
fn step_since(hit: vec3<f32>) -> vec3<f32> {
    let count = min(u32(params.changes.w), MOVERS);
    for (var i = 0u; i < count; i++) {
        let step = vec3<f32>(params.movers[3u * i + 2u].xy, 0.0) * params.movers[3u * i].w;
        if (all(step_of(hit + step) == step)) {
            return step;
        }
    }
    return vec3<f32>(0.0);
}

// What the light `light` from `hit` is worth to the surface at `seat`
// facing `n` (ReSTIR's target): its luminance as the surface receives it,
// over pi.
fn worth(light: vec3<f32>, hit: vec3<f32>, seat: vec3<f32>, n: vec3<f32>) -> f32 {
    return luma(light) * max(dot(n, normalize(hit - seat)), 0.0) / PI;
}

// Numbers in [0, 1) for pixel `p` on frame `frame`, apart from `random2`'s
// of the ray and from one `stream` to the next.
fn chance(p: vec2<u32>, frame: u32, stream: u32) -> vec2<f32> {
    return random2(vec2<u32>(p.x, p.y + stream * 65536u), frame);
}

// Last frame's half resolution pixel that held the surface at `back`
// facing `n`, the nearest of the four around where it was; negative
// without one. A pick is one hit: it is taken whole, not filtered.
fn held_at(back: Back, n: vec3<f32>) -> vec2<i32> {
    var best = vec2<i32>(-1);
    if (back.at.x < 0.0) {
        return best;
    }
    let c = (back.at - vec2<f32>(0.5)) * params.grid.y;
    let corner = vec2<i32>(floor(c));
    let f = c - floor(c);
    var most = 0.0;
    var g = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if (w > most && held(corner + o, back, n, &g)) {
            most = w;
            best = corner + o;
        }
    }
    return best;
}

// The trace's pass: `gi_trace_pixel`, its reads of the probes counted for
// `AURORA_RT_GI_DIAG=count` (gi.rs `PLAIN_HOOKS` count nothing,
// shaders/gi_count.wgsl), whatever `return` it ends on.
@compute @workgroup_size(8, 8)
fn cs_gi(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    gi_count_start(0u, group);
    gi_trace_pixel(id);
    gi_count_flush();
}

struct GiSurface {
    world: vec3<f32>,
    depth: f32,
    layer: vec3<f32>,
};

fn layer_offset(hp: vec2<i32>, dist: f32) -> vec3<f32> {
    let ndc = (vec2<f32>(hp) + 0.5) / params.half.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return normalize(from_eye_ndc(ndc, 0.5)) * dist;
}

// Where fur fades in front of another receiver, trace the two surfaces on
// alternate, fixed grid points. Both keep their own depth-guided lighting.
fn gi_surface(hp: vec2<i32>) -> GiSurface {
    let pixel = hp * grid_step();
    let depth = textureLoad(depth_tex, pixel, 0);
    var world = params.camera.xyz;
    if (depth > 0.0) { world = unproject(pixel, depth); }
    if (params.lamps.w > 0.5 && ((hp.x + hp.y) & 1) == 1) {
        let layer = textureLoad(sky_layer, hp, 0);
        if (!direct_only_layer(layer.w) && layer.z > 0.0 && (depth <= 0.0 || layer.z < distance(world, params.camera.xyz))) {
            return GiSurface(params.camera.xyz + layer_offset(hp, layer.z), depth, layer.xyz);
        }
    }
    return GiSurface(world, depth, vec3<f32>(0.0));
}

fn gi_flat(s: GiSurface, pixel: vec2<i32>) -> vec3<f32> {
    if (s.layer.z > 0.0) { return mesh_normal(s.layer.xy); }
    return normal_at(pixel, s.depth);
}

fn gi_normal(s: GiSurface, pixel: vec2<i32>, flat: vec3<f32>) -> vec3<f32> {
    if (s.layer.z > 0.0) { return flat; }
    return smooth_normal(pixel, flat);
}

// Where the surface was last frame (rt_history.wgsl `back_from`), among
// last frame's pixels as they were drawn: `prev_clip_from_clip` has neither
// frame's jitter, and a still surface's history is the jitter's difference
// further (`jitter_back`). A layer's place is not the depth's: it is read
// through its coordinates in the region (`prev_pixel`).
fn gi_back(s: GiSurface, pixel: vec2<i32>, dist: f32) -> Back {
    if (s.layer.z > 0.0) {
        let expected = distance(s.world, params.prev_camera.xyz);
        return Back(prev_pixel(s.world), expected, 0.02 + 0.03 * expected, false, false);
    }
    // (`AURORA_RT_AB`'s `height` taken out)
    if (params.jitter_back.w > 0.5) {
        return back_of(pixel, s.world, dist);
    }
    var b = back_from(pixel, prev_pixel_through(params.prev_clip_from_clip, pixel, s.depth), s.world, dist);
    if (!b.moving && b.at.x >= 0.0) {
        let drawn = b.at + params.jitter_back.xy;
        b.at = select(vec2<f32>(-1.0), drawn, all(drawn >= vec2<f32>(0.0)) && all(drawn < params.screen.xy));
    }
    return b;
}

// Whether a ray that went `to` from a face facing `n` crossed a gap too low
// for a probe, to a face `hn` that looks back at it: the underside of a
// vehicle, of a table. The probes cannot say what light such a face gets.
// They stand a spacing apart, and it took that of the one beside it that
// reached in: as a vehicle drove past them the road under it pulsed, by
// half, every few metres, and where it stopped was a matter of chance. A
// second ray, from that face, brings its light, driving or parked.
fn in_a_gap(to: vec3<f32>, hn: vec3<f32>, n: vec3<f32>) -> bool {
    return dot(hn, n) < -0.5 && dot(to, n) < gi.cascades[0].spacing.x;
}

// A hit in such a gap that the view does not show, all but the light that
// the faces around it bounce there.
struct Unlit {
    s: Surface,
    base: vec3<f32>,
    snow: f32,
    direct: Direct,
}

fn gi_trace_pixel(id: vec3<u32>) {
    let hp = vec2<i32>(id.xy);
    if (any(hp >= vec2<i32>(params.half.xy))) {
        return;
    }
    let frame = u32(params.mode.z);
    // The same pixel of each 2×2 at every frame. Taking each in turn, a
    // 2×2 across an edge was one face then the other: its history and what
    // `cs_gi_filter` spread from it changed with the frame, and the edges
    // glittered with the view still.
    let pixel = hp * grid_step();
    let surface = gi_surface(hp);
    // reversed depth: 0 is the sky
    if (surface.depth <= 0.0 && surface.layer.z <= 0.0) {
        textureStore(out_hit, hp, vec4<f32>(0.0));
        textureStore(out_pick, hp, vec4<f32>(0.0));
        return;
    }
    let world = surface.world;
    let flat = gi_flat(surface, pixel);
    let n = gi_normal(surface, pixel, flat);
    let dist = distance(world, params.camera.xyz);
    let origin = ray_origin(world, flat, dist);
    let posed = posed_traced();
    gi_probe_rays = diag() != DIAG_NO_PROBE_RAYS;
    let posed_flags = select(0u, RAY_FLAG_FORCE_OPAQUE, diag() == DIAG_POSED_OPAQUE);
    // with no history (a photo, a new size), more rays at once
    let rays = select(1u, RESET_RAYS, params.mode.w < 0.5);
    var pick = no_pick();
    // (`pick_moves`)
    var pick_moving = false;
    // (`ray_missed`: of the first ray, the only one of a frame with a history)
    var missed = false;
    // the worths weighed so far, each over how likely its hit was drawn
    var sum = 0.0;
    // Reuse one query for the entire bounce. The query stays outside
    // the loop. naga 30 gives a variable declared in a loop's body a store of
    // its zero value at each turn, and a ray query's is an `OpConstantNull`
    // of `OpTypeRayQueryKHR`, which SPIR-V forbids (an opaque type has no
    // null): AMD's compiler (LLPC, an RX 9070 XT) crashed on it in
    // vkCreateComputePipelines (#4596), and it is an assignment Metal's
    // compiler refuses for a ray query. `rt_shaders_have_no_null_ray_query`
    // and `no_ray_query_is_declared_in_a_loop` check every traced pass.
    // Each traversal finishes and its hit is copied before the next
    // initialisation, including the search for the opposite face.
    var rq: ray_query;
    for (var ray = 0u; ray < rays; ray++) {
        let dir = cosine_dir(n, random2(vec2<u32>(id.xy), frame * RESET_RAYS + ray));

        // The hit, and its light. A second leg only from a face the view does
        // not show over a low gap (`in_a_gap`).
        var hit = vec3<f32>(0.0);
        var hit_facing = vec3<f32>(0.0);
        var moving = false;
        var met = false;
        var hidden = false;
        var first: Unlit;
        // the light the last leg brings back, and the sky's share of it
        var brought = vec4<f32>(0.0);
        var leaves = origin;
        var way = dir;
        for (var leg = 0u; leg < 2u; leg++) {
            var t = -1.0;
            var record = 0u;
            var primitive = 0u;
            var bary = vec2<f32>(0.0);
            var on_posed = false;
            // (the ray met its hit from the face's back, `TWIN`)
            var behind = false;
            // A posed hit can supersede the scene hit up to its distance.
            // Only a miss in the scene on the first ray counts for the sky.
            for (var pass_index = 0u; pass_index < 1u + u32(posed); pass_index++) {
                let on_avatar = pass_index == 1u;
                if (on_avatar) {
                    let reach = select(params.mode.x, t, t >= 0.0);
                    rayQueryInitialize(&rq, posed_tlas, RayDesc(posed_flags, SOLID, 0.0, reach, leaves, way));
                } else {
                    rayQueryInitialize(&rq, scene_tlas, RayDesc(0u, SOLID, 0.0, params.mode.x, leaves, way));
                }
                while (rayQueryProceed(&rq)) {
                    if (stops(rayQueryGetCandidateIntersection(&rq), on_avatar, way)) {
                        rayQueryConfirmIntersection(&rq);
                    }
                }
                let candidate_hit = rayQueryGetCommittedIntersection(&rq);
                if (candidate_hit.kind != RAY_QUERY_INTERSECTION_NONE) {
                    t = candidate_hit.t;
                    let h = hit_of(on_avatar, candidate_hit.instance_custom_data, candidate_hit.geometry_index, candidate_hit.primitive_index);
                    record = h.record;
                    primitive = h.primitive;
                    bary = candidate_hit.barycentrics;
                    behind = !candidate_hit.front_face;
                    on_posed = on_avatar;
                    missed = missed && !(on_avatar && ray == 0u && leg == 0u && is_placed(record) && part(PART_WAKE));
                } else if (!on_avatar && ray == 0u && leg == 0u) {
                    missed = true;
                }
            }
            // a miss brings nothing: it counts as a ray and is never the pick
            // (the second leg's sees the sky)
            if (t < 0.0) {
                brought.a = f32(leg);
                break;
            }
            let at = leaves + way * t;
            var facing = vec3<f32>(0.0);
            var before = seen_before(at, way, on_posed && part(PART_WAKE));
            // a hit the lying snow covers is lit here, on the screen or not
            // (rt_snow.wgsl): the screen's colour lacks the flat snow (drawn
            // after the copy) and holds deep snow, and brightening it by the
            // snow's share over the hit's texture went up to 12 times
            if (before.seen && snow_on_hit(params.lit, at, before.normal) > 0.0) {
                before.seen = false;
            }
            if (before.seen && params.scene.w < 0.5) {
                brought = vec4<f32>(before.light, 0.0);
                facing = before.normal;
            } else {
                if (behind && !two_sided(record) && part(PART_TWIN)) {
                    // FORCE_NO_OPAQUE makes even opaque triangles candidates.
                    // Keep the full face lookup for both kinds of geometry.
                    let twin = RayDesc(RAY_FLAG_FORCE_NO_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT,
                        SOLID, max(t - TWIN, 0.0), t + TWIN, leaves, way);
                    if (on_posed) {
                        rayQueryInitialize(&rq, posed_tlas, twin);
                    } else {
                        rayQueryInitialize(&rq, scene_tlas, twin);
                    }
                    while (rayQueryProceed(&rq)) {
                        let c = rayQueryGetCandidateIntersection(&rq);
                        if (c.front_face && stops(c, on_posed, way)) {
                            rayQueryConfirmIntersection(&rq);
                        }
                    }
                    let other = rayQueryGetCommittedIntersection(&rq);
                    // No light: it counts as a ray and is never the pick.
                    if (other.kind == RAY_QUERY_INTERSECTION_NONE) {
                        break;
                    }
                    let face = hit_of(on_posed, other.instance_custom_data, other.geometry_index, other.primitive_index);
                    record = face.record;
                    primitive = face.primitive;
                    bary = other.barycentrics;
                }
                let s = surface_at(record, primitive, bary, way);
                if (before.seen) {
                    brought = vec4<f32>(before.light, 0.0);
                } else {
                    // (the diagnosis with no shadow ray: no lamp's, and a reach
                    // of 0 for the sun's)
                    let shadows = diag() != DIAG_NO_HIT_SHADOWS;
                    let lamps = Lamps(u32(params.lamps.x), params.lamps.y > 0.5 && shadows, chance(id.xy, frame, 40u + ray).x);
                    let reach = select(0.0, params.mode.x, shadows);
                    // (the snow lying there, on screen or not: rt_snow.wgsl)
                    let snow = snow_on_hit(params.lit, at, s.normal);
                    let base = mix(base_color(s.record, s.uv, 2.0 + log2(1.0 + t)).rgb, snow_hit_albedo(params.lit), snow);
                    // Follow gi_read in place so the probe tests can use rq. Only
                    // the scene hides a probe, whereas avatars cast direct shadows too.
                    var gathered: GiRead;
                    gi_shares = vec3<f32>(0.0);
                    let nears_mover = params.mode.y > 1.5 && posed && part(PART_WAKE)
                        && ((on_posed && is_placed(record)) || (params.changes.w > 0.5 && movers_fresh(at, 0.0) > 0.02));
                    let waits = leg == 0u && part(PART_WAKE) && in_a_gap(at - origin, s.normal, n);
                    if (gi.frame.y != 0u && !waits) {
                        var blend = GiBlend(vec4<f32>(0.0), 0.0, 1.0);
                        for (var c = 0u; c < GI_CASCADES; c++) {
                            let w = gi_cascade_weight(c, at);
                            if (w <= 0.0 || (c == 0u && (gi.frame.w & GI_COARSE) != 0u)) {
                                continue;
                            }
                            let grid = gi_grid(c, at, s.normal, -(way * t), 0.0);
                            var corners: GiCascadeRead;
                            for (var i = 0u; i < 8u; i++) {
                                let p = gi_corner(c, i, grid, at, s.normal);
                                if (p.state == GI_SKIP) {
                                    continue;
                                }
                                var blocked = false;
                                if (p.state == GI_TEST && gi_probe_rays && !(p.reach < 1e-3)) {
                                    let toward = p.delta / p.reach;
                                    let test = RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | SHADOW_CULL,
                                        SOLID, 0.0, p.reach, p.position, toward);
                                    rayQueryInitialize(&rq, scene_tlas, test);
                                    while (rayQueryProceed(&rq)) {
                                        let tri = rayQueryGetCandidateIntersection(&rq);
                                        gi_note_candidate(tri);
                                        if (stops(tri, false, toward)) {
                                            rayQueryConfirmIntersection(&rq);
                                        }
                                    }
                                    blocked = rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
                                }
                                // What moves hid no probe: the underside of a vehicle
                                // took the light of the probes inside it and above,
                                // in patches that went by as it drove over them.
                                if (!blocked && nears_mover && p.reach > 1e-3) {
                                    let toward = p.delta / p.reach;
                                    rayQueryInitialize(&rq, posed_tlas,
                                        RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, PLACED, 0.0, p.reach, p.position, toward));
                                    while (rayQueryProceed(&rq)) {
                                        if (stops(rayQueryGetCandidateIntersection(&rq), true, toward)) {
                                            rayQueryConfirmIntersection(&rq);
                                        }
                                    }
                                    blocked = rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
                                }
                                corners = gi_add_corner(c, s.normal, p, blocked, corners);
                            }
                            let read = gi_resolve_cascade(corners);
                            if (read.weight <= 0.0 && read.shut <= 0.0) {
                                continue;
                            }
                            blend = gi_add_cascade(c, w, read, blend);
                            if (blend.left <= 1e-3) {
                                break;
                            }
                        }
                        gathered = gi_resolve_read(blend);
                    }
                    // Same selection and order as hit_direct. Keep the lamp arrays
                    // local to this scope so they need not cross a function boundary.
                    var direct: Direct;
                    {
                        let lit = params.lit;
                        let offset = 0.01 + 0.002 * (dist + t);
                        /*HIT_LIGHT_PLAN*/
                        for (var k = 0u; k < rays; k++) {
                            var blocked = false;
                            left = vec3<f32>(1.0);
                            if (!(to[k].w <= 0.0)) {
                                let test = RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | SHADOW_CULL,
                                    SOLID | GLASS, 0.0, to[k].w, start, to[k].xyz);
                                for (var level = 0u; level < 1u + u32(posed); level++) {
                                    let on_avatar = level == 1u;
                                    if (on_avatar) {
                                        rayQueryInitialize(&rq, posed_tlas, test);
                                    } else {
                                        rayQueryInitialize(&rq, scene_tlas, test);
                                    }
                                    while (rayQueryProceed(&rq)) {
                                        if (hit_stops(rayQueryGetCandidateIntersection(&rq), on_avatar, to[k].xyz, s.normal, &left)) {
                                            rayQueryConfirmIntersection(&rq);
                                        }
                                    }
                                    if (rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE) {
                                        blocked = true;
                                        break;
                                    }
                                }
                            }
                            if (!blocked) {
                                if (k == 0u && sun) {
                                    d.free = 1.0;
                                    d.glass = left;
                                } else {
                                    d.lamps += brings[k] * left;
                                }
                            }
                        }
                        direct = d;
                    }
                    if (waits) {
                        hidden = true;
                        first = Unlit(s, base, snow, direct);
                    } else {
                        let open = gi_sky_share(gathered);
                        let ambient = hemisphere(params.lit, s.normal) * open;
                        brought = vec4<f32>(gi_shade_hit(params.lit, s, way * t, base, snow, params.half.z, gathered, open, ambient, direct), 0.0);
                    }
                }
                facing = s.normal;
            }
            if (leg == 0u) {
                met = true;
                hit = at;
                hit_facing = facing;
                moving = on_posed;
            }
            if (!hidden || leg == 1u) {
                break;
            }
            leaves = at + facing * (0.01 + 0.002 * (dist + t));
            way = cosine_dir(facing, chance(id.xy, frame, 60u + ray));
        }
        if (!met) {
            continue;
        }
        if (hidden) {
            let gathered = GiRead(vec4<f32>(capped(brought.rgb), brought.a), 1.0, 0.0);
            let ambient = hemisphere(params.lit, first.s.normal) * brought.a;
            brought = vec4<f32>(gi_shade_hit(params.lit, first.s, hit - origin, first.base, first.snow, params.half.z,
                gathered, brought.a, ambient, first.direct), 0.0);
        }
        let light = capped(brought.rgb);
        // the ray was drawn with a density of its cosine over pi
        let w = worth(light, hit, origin, n) * PI / max(dot(n, dir), 1e-4);
        sum += w;
        if (w > 0.0 && chance(id.xy, frame, 1u + ray).x * sum < w) {
            pick.hit = hit;
            pick.normal = hit_facing;
            pick.light = light;
            pick_moving = moving;
        }
    }
    pick.rays = f32(rays);

    // last frame's pick at the same surface, as this pixel receives its hit
    if (params.mode.w > 0.5) {
        let back = gi_back(surface, pixel, dist);
        let q = held_at(back, n);
        var was: Pick;
        var was_moving = false;
        var there = true;
        // where a surface that moved stood then
        var reseated = false;
        var seat = vec3<f32>(0.0);
        var seat_n = n;
        // how far the hit went along with what it lies on
        var rides = vec3<f32>(0.0);
        if (q.x >= 0) {
            let stored = textureLoad(prev_hit, q, 0);
            was = unpack_pick(stored, textureLoad(prev_pick, q, 0));
            was_moving = pick_moves(stored);
            if (part(PART_WAKE) && (back.moving || any(step_of(world) != vec3<f32>(0.0)))) {
                let guide = textureLoad(prev_guide, q, 0);
                reseated = true;
                seat_n = unpack_normal(guide.xy);
                seat = seat_then(q, guide.z, seat_n);
            }
            if (was_moving && part(PART_STILL)) {
                if (part(PART_WAKE)) {
                    rides = step_since(was.hit);
                }
                var at = -1.0;
                if (posed) {
                    at = follows(origin, was.hit + rides, any(rides != vec3<f32>(0.0)));
                }
                there = at >= 0.0;
                if (there) {
                    was.hit = origin + normalize(was.hit + rides - origin) * at;
                }
            }
        }
        // (a hit where the light changed kept the light it had: left; and so
        // is one on something that moved away, `follows`; one that went along
        // and is hidden now brings nothing, and its rays count)
        let fair = part(PART_LAMP);
        if (q.x >= 0 && (fair || !light_changed(was.hit)) && (there || any(rides != vec3<f32>(0.0)))) {
            let longest = select(PICK_RAYS, PICK_RAYS_MOVING, back.moving);
            was.rays = min(was.rays, select(1.0 / lamps_fresh(was.hit, 1.0 / longest), longest, fair)) * spread(world, n, back);
            // of the kept rays, those that speak for a hit where last
            // frame's lies, and for one where this frame's does
            var old = was.rays;
            var young = was.rays;
            if (fair) {
                old = rays_for(was.hit, was.rays, longest);
                young = rays_for(pick.hit, was.rays, longest);
            }
            var w = 0.0;
            if (old > 0.0) {
                w = worth(was.light, was.hit, origin, n) * was.weight * old;
            }
            // Where the pixel stood then, from the hit: either may have moved
            // (`moved_share`). A hit on something that moves and is not in
            // the table goes along with the surface as often as not: it
            // counts by its rays.
            let stood = select(origin, seat, reseated);
            if (w > 0.0 && (any(rides != vec3<f32>(0.0)) || (reseated && !was_moving))) {
                w *= f32(there) * moved_share(was.hit, was.normal, f32(rays), old, stood + rides, seat_n, origin, n).y;
            }
            w *= counted(f32(rays), was.rays, old);
            let goes = select(vec3<f32>(0.0), step_of(pick.hit), pick_moving && part(PART_WAKE));
            if (sum > 0.0 && (any(goes != vec3<f32>(0.0)) || (reseated && !pick_moving))) {
                sum *= moved_share(pick.hit, pick.normal, f32(rays), young, stood + goes, seat_n, origin, n).x;
            }
            sum *= counted(f32(rays), was.rays, young);
            pick.rays += was.rays;
            sum += w;
            if (w > 0.0 && chance(id.xy, frame, 20u).x * sum < w) {
                pick.hit = was.hit;
                pick.normal = was.normal;
                pick.light = was.light;
                pick_moving = was_moving;
            }
        }
    }
    let p = worth(pick.light, pick.hit, origin, n);
    pick.weight = select(0.0, min(sum / (pick.rays * p), WEIGHT_MAX), p > 0.0);
    let tail = pack_tail(pick.rays, pick.normal, missed);
    textureStore(out_hit, hp, vec4<f32>(pick.hit, select(tail, -tail, pick_moving)));
    textureStore(out_pick, hp, vec4<f32>(pick.light, pick.weight));
}

// What the weight of a hit at `hit` facing `hn` gains when it passes from
// the pixel whose rays start at `a` on a surface facing `an`, which drew
// it, to the one whose rays start at `b`, facing `bn`: the hit lights `b`
// as it faces it and by how near it is, not as it lit `a` (the paper's
// Jacobian, its eq. 11). Negative where it does not pass: behind one of
// the two or past the rays' reach from it, edge-on, or a gain or a loss
// past `JACOBIAN_MAX`. Both pixels are taken where their rays start
// (rt_view.wgsl `ray_origin`), which is where a hit's direction was drawn
// from: taken at the surface, the hits nearest a pixel weighed more than
// they brought, and what stands beside a wall lit it too much.
fn carried(hit: vec3<f32>, hn: vec3<f32>, a: vec3<f32>, an: vec3<f32>, b: vec3<f32>, bn: vec3<f32>) -> f32 {
    let to_a = a - hit;
    let to_b = b - hit;
    let da = dot(to_a, to_a);
    let db = dot(to_b, to_b);
    let reach = params.mode.x * params.mode.x;
    if (dot(an, to_a) >= 0.0 || dot(bn, to_b) >= 0.0 || da > reach || db > reach) {
        return -1.0;
    }
    let facing_a = dot(hn, to_a) * inverseSqrt(max(da, 1e-8));
    let facing_b = dot(hn, to_b) * inverseSqrt(max(db, 1e-8));
    if (facing_a <= 1e-3 || facing_b <= 1e-3) {
        return -1.0;
    }
    let gain = facing_b / facing_a * da / max(db, 1e-8);
    if (gain > JACOBIAN_MAX || gain * JACOBIAN_MAX < 1.0) {
        return -1.0;
    }
    return gain;
}

// Where the rays of last frame's half resolution pixel `q` started
// (rt_view.wgsl `ray_origin`), `dist` from the eye of then and facing `n`.
fn seat_then(q: vec2<i32>, dist: f32, n: vec3<f32>) -> vec3<f32> {
    let ndc = (vec2<f32>(q * grid_step()) + vec2<f32>(0.5)) * params.screen.zw * vec2<f32>(2.0, -2.0)
        + vec2<f32>(-1.0, 1.0);
    let far = params.prev_eye_from_clip * vec4<f32>(ndc, 0.5, 1.0);
    let toward = normalize(far.xyz / far.w);
    return params.prev_camera.xyz + toward * dist + normalize(n - toward) * ray_lift(dist);
}

// Of `rays` rays kept, those that speak for a hit at `hit`: none where the
// light changed (`light_changed`), few where a lamp moves (`lamps_fresh`).
// The pixel keeps the count of them all, and each hit is shared among those
// that speak for it (`counted`). Let go with its rays instead, a hit went for
// being near the lamp, which is for being bright, while the pixels that had
// met the dark kept it: the back of a vehicle that drove under its own lamps
// at night lost a third of the light the road sends it.
fn rays_for(hit: vec3<f32>, rays: f32, longest: f32) -> f32 {
    if (light_changed(hit)) {
        return 0.0;
    }
    return min(rays, 1.0 / lamps_fresh(hit, 1.0 / longest));
}

// What a hit that `own` rays of this frame and `then` of the `most` kept
// could have drawn counts for, over what it would if all of them could.
fn counted(own: f32, most: f32, then: f32) -> f32 {
    return (own + most) / (own + then);
}

// What a hit counts for at a surface that moved since last frame, or on
// something that did, over what its rays alone would make it: x drawn by
// this frame's `own` rays, which start at `origin`, facing `n`; y kept from
// the `then` rays of its last frames, which started at `seat`, facing
// `seat_n`: where they did from the hit, that went along with what it lies
// on (`step_since`).
//
// The hit stayed where it was, and fills more or less of the surface's view
// than when it was drawn (`carried`). Passed on as it was, the road a
// vehicle drives away from kept the weight it had from near, and lit its
// back a fifth too much, its front too little. And each hit is shared among
// the rays that could have drawn it, by how likely they were to (the
// balance heuristic), before one is picked: the road a vehicle has just
// uncovered was in no ray's reach but this frame's. Shared after, one ray's
// find stood for all nine and flashed.
fn moved_share(hit: vec3<f32>, hn: vec3<f32>, own: f32, then: f32, seat: vec3<f32>, seat_n: vec3<f32>, origin: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let gain = carried(hit, hn, seat, seat_n, origin, n);
    if (gain <= 0.0) {
        return vec2<f32>((own + then) / own, 0.0);
    }
    let step = origin - seat;
    var before = 0.0;
    for (var i = 0u; i < 4u; i++) {
        before += 0.25 * drawn_from(hit, hn, seat - step * MOVED_AGES[i], seat_n);
    }
    let now = own * drawn_from(hit, hn, origin, n);
    before *= then;
    return vec2<f32>(now / own, before / then * gain) * (own + then) / max(now + before, 1e-12);
}

// How likely a ray that starts at `start` on a surface facing `n` is to draw
// the hit at `hit` facing `hn`, by the hit's area.
fn drawn_from(hit: vec3<f32>, hn: vec3<f32>, start: vec3<f32>, n: vec3<f32>) -> f32 {
    let to = hit - start;
    let far = max(dot(to, to), 1e-8);
    return max(dot(n, to), 0.0) * max(-dot(hn, to), 0.0) / (far * far);
}

// Whether the pixel whose rays start at `origin`, `dist` from the eye, sees
// `hit`: one shadow ray.
fn sees(origin: vec3<f32>, dist: f32, hit: vec3<f32>) -> bool {
    let to = hit - origin;
    let far = length(to);
    let reach = far - (0.02 + 0.004 * (dist + far));
    return reach <= 0.0 || unblocked(origin, to / far, reach, posed_traced());
}

// What a pixel nothing is kept for begins with: a place the view has just
// turned to, or that something moved away from. It began with the light of
// this frame's few rays, and the wall a turn of the view brings in showed
// their noise as specks and streaks along the turn until its history grew.
// The probes know the light there without noise, a little off its level:
// they stand a metre and a half apart, and a room lit by a neon strip is
// darker by them than by the rays. So their light is scaled, a channel at a
// time, by how the settled light of the same face beside the pixel compares
// with the probes' at that place. A room seen for the first time has none
// beside it: the probes' light then counts for less, and the rays soon set
// its level.
//
// Sending more rays there instead (8 for the frame's one) left twice the
// patches and doubled the trace while the view turned before dense foliage
// (5.5 ms against 2.8, 2026-12-21), for however few pixels: one of them
// keeps its whole group waiting.
fn started(hp: vec2<i32>, world: vec3<f32>, flat: vec3<f32>, n: vec3<f32>, dist: f32) -> Kept {
    var k = Kept(vec3<f32>(0.0), 0.0, 0.0, 0.0, 0.0, false);
    gi_probe_rays = diag() != DIAG_NO_PROBE_RAYS;
    let here = gi_read(world, n, params.camera.xyz - world, 0.0);
    if (here.weight <= 0.5) {
        return k;
    }
    k.color = gi_bounced(here);
    k.count = START_BLIND;
    var light = vec3<f32>(0.0);
    var at = vec3<f32>(0.0);
    var total = 0.0;
    var found = 0u;
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    for (var i = 0u; i < START_TRIES && found < START_FOUND; i++) {
        // the golden angle, in rings of equal area
        let radius = START_REACH * params.grid.y * sqrt((f32(i) + 0.5) / f32(START_TRIES));
        let angle = 2.0 * PI * f32(i) * 0.61803399;
        let q = hp + vec2<i32>(round(vec2<f32>(cos(angle), sin(angle)) * radius));
        if (any(q < vec2<i32>(0)) || any(q > last)) {
            continue;
        }
        let s = gi_surface(q);
        if (s.depth <= 0.0 && s.layer.z <= 0.0) {
            continue;
        }
        // on this pixel's face, as the reuse's neighbours
        if (abs(dot(flat, s.world - world)) > 0.01 + 0.01 * dist) {
            continue;
        }
        let pixel = q * grid_step();
        let n_q = gi_normal(s, pixel, gi_flat(s, pixel));
        if (dot(n, n_q) < 0.97) {
            continue;
        }
        let was = held_at(gi_back(s, pixel, distance(s.world, params.camera.xyz)), n_q);
        if (was.x < 0) {
            continue;
        }
        let frames = textureLoad(prev_color, was, 0).a;
        light += textureLoad(prev_fed, was, 0).rgb * frames;
        at += s.world * frames;
        total += frames;
        found += 1u;
    }
    if (total > 0.0) {
        at /= total;
        let there = gi_read(at, n, params.camera.xyz - at, 0.0);
        if (there.weight > 0.5) {
            let scale = (light / total + vec3<f32>(1e-4)) / (gi_bounced(there) + vec3<f32>(1e-4));
            k.color *= clamp(scale, vec3<f32>(1.0 / START_SCALE), vec3<f32>(START_SCALE));
            k.count = START_FRAMES;
        }
    }
    k.fast = luma(k.color);
    k.long = k.fast;
    k.moment = k.fast * k.fast;
    return k;
}

@compute @workgroup_size(8, 8)
fn cs_gi_reuse(@builtin(global_invocation_id) id: vec3<u32>) {
    let hp = vec2<i32>(id.xy);
    if (any(hp >= vec2<i32>(params.half.xy))) {
        return;
    }
    let frame = u32(params.mode.z);
    let pixel = hp * grid_step();
    let surface = gi_surface(hp);
    if (surface.depth <= 0.0 && surface.layer.z <= 0.0) {
        textureStore(out_color, hp, vec4<f32>(0.0));
        textureStore(out_guide, hp, vec4<f32>(0.0));
        return;
    }
    let world = surface.world;
    let flat = gi_flat(surface, pixel);
    let n = gi_normal(surface, pixel, flat);
    let dist = distance(world, params.camera.xyz);
    let origin = ray_origin(world, flat, dist);

    let own = unpack_pick(textureLoad(hit_tex, hp, 0), textureLoad(pick_tex, hp, 0));
    var pick = own;
    var sum = worth(own.light, own.hit, origin, n) * own.weight * own.rays;
    // the neighbours taken: where their rays start, facing what, how far
    // from the eye, the rays of their pick
    // (0: not taken); and the one the pick came from, if not the pixel's own
    var near_at: array<vec3<f32>, NEIGHBOURS>;
    var near_n: array<vec3<f32>, NEIGHBOURS>;
    var near_dist: array<f32, NEIGHBOURS>;
    var near_rays: array<f32, NEIGHBOURS>;
    var source = NEIGHBOURS;
    // one in each ring of equal area about the pixel, the rings turned by
    // the golden angle and all of them anew each frame
    let u = chance(id.xy, frame, 21u);
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    let taken = min(u32(params.grid.z + 0.5), NEIGHBOURS);
    for (var k = 0u; k < NEIGHBOURS; k++) {
        near_rays[k] = 0.0;
    }
    for (var k = 0u; k < taken; k++) {
        let radius = NEIGHBOUR_REACH * params.grid.y * sqrt((f32(k) + u.x) / f32(taken));
        let angle = 2.0 * PI * (u.y + f32(k) * 0.61803399);
        let q = hp + vec2<i32>(round(vec2<f32>(cos(angle), sin(angle)) * radius));
        if (any(q < vec2<i32>(0)) || any(q > last) || all(q == hp)) {
            continue;
        }
        let neighbor = gi_surface(q);
        if (neighbor.depth <= 0.0 && neighbor.layer.z <= 0.0) {
            continue;
        }
        // on this pixel's face: in its plane and facing as it does, where
        // the two receive most of the same light
        let at_q = neighbor.world;
        if (abs(dot(flat, at_q - world)) > 0.01 + 0.01 * dist) {
            continue;
        }
        let flat_q = gi_flat(neighbor, q * grid_step());
        let n_q = gi_normal(neighbor, q * grid_step(), flat_q);
        if (dot(n, n_q) < 0.9) {
            continue;
        }
        let theirs = unpack_pick(textureLoad(hit_tex, q, 0), textureLoad(pick_tex, q, 0));
        let dist_q = distance(at_q, params.camera.xyz);
        let origin_q = ray_origin(at_q, flat_q, dist_q);
        near_at[k] = origin_q;
        near_n[k] = n_q;
        near_dist[k] = dist_q;
        near_rays[k] = theirs.rays;
        if (theirs.weight <= 0.0) {
            continue;
        }
        let gain = carried(theirs.hit, theirs.normal, origin_q, n_q, origin, n);
        if (gain < 0.0) {
            continue;
        }
        let w = worth(theirs.light, theirs.hit, origin, n) * theirs.weight * theirs.rays * gain;
        sum += w;
        if (w > 0.0 && chance(id.xy, frame, 22u + k).x * sum < w) {
            pick.hit = theirs.hit;
            pick.normal = theirs.normal;
            pick.light = theirs.light;
            source = k;
        }
    }
    // The pixel's light this frame: its pick's, at the weight it took. A
    // neighbour's hit that is behind something from here brings none (its
    // share of the weights was for a light that does not arrive): left
    // unchecked, the light went round the corners and under what stands
    // on the ground.
    let p = worth(pick.light, pick.hit, origin, n);
    var sample = vec3<f32>(0.0);
    if (p > 0.0 && sum > 0.0 && (source == NEIGHBOURS || sees(origin, dist, pick.hit))) {
        // The rays the weights are shared between: those of the pixels
        // that could have drawn this hit, the pixel's own and each
        // neighbour that sees it (a shadow ray each; the one it came from
        // drew it). Counting every neighbour, as the paper's cheaper form
        // does, a pixel beside a wall or under an arm lost the light its
        // neighbours could not see from where they are: a third of the
        // indirect light over the demo's plaza, most of it on the avatars
        // and in the corners.
        //
        // Each of them counts by how likely it was to draw the hit: its
        // rays times how the hit stands before it (its own target; the
        // hit's light is the same for all and goes out), in this pixel's
        // measure (`carried`). That is the balance heuristic between the
        // pixels (Bitterli et al. 2020, "Spatiotemporal reservoir
        // resampling", section 4.4's weights). Shared by the rays alone, a
        // hit that grazed a neighbour, drawn there once in many rays and
        // heavy for it, came here at that weight where the surface is
        // turned towards it: on a curved surface (an avatar, a pillar) a
        // frame had hundreds of pixels lit many times their mean. Weighed
        // so, a neighbour's hit lights this pixel no more than it lights
        // the neighbour, by the rays of each.
        let facing = max(dot(n, normalize(pick.hit - origin)), 0.0);
        var among = own.rays * facing;
        var drawn = facing;
        for (var k = 0u; k < NEIGHBOURS; k++) {
            if (near_rays[k] <= 0.0) {
                continue;
            }
            let gain = carried(pick.hit, pick.normal, near_at[k], near_n[k], origin, n);
            if (gain < 0.0) {
                continue;
            }
            if (k != source && !sees(near_at[k], near_dist[k], pick.hit)) {
                continue;
            }
            let there = max(dot(near_n[k], normalize(pick.hit - near_at[k])), 0.0) / gain;
            among += near_rays[k] * there;
            if (k == source) {
                drawn = there;
            }
        }
        let weight = min(sum * drawn / (among * p), WEIGHT_MAX);
        sample = capped(pick.light * (facing / PI * weight));
    }
    let back = gi_back(surface, pixel, dist);
    var past = kept(back, n);
    past.count *= spread(world, n, back);
    if (past.count <= 0.0 && params.mode.w > 0.5 && params.half.w >= START_FRAMES && part(PART_START)) {
        past = started(hp, world, flat, n, dist);
    }
    // A pixel with little or no history: its few rays, held to the light
    // around it, so that one which met a bright face does not light the
    // whole leaf for a frame. Dense foliage loses its history at every frame
    // under a jittered projection (TAA, FSR, DLSS), each pixel on another
    // leaf or the sky between them, and sparkled; a turn of the view did it
    // everywhere. Not where the light changed: that light is new.
    if ((past.count < FRESH_FRAMES || past.loose)
        && params.mode.w > 0.5
        && params.half.w >= FRESH_FRAMES
        && !light_changed(world)) {
        let level = around(back);
        let l = luma(sample);
        if (level >= 0.0 && l > level * FRESH_GAIN) {
            sample *= level * FRESH_GAIN / l;
        }
    }
    var moment = luma(sample) * luma(sample);

    // last frame's at the same surface
    var color = sample;
    let rays = select(1.0, f32(RESET_RAYS), params.mode.w < 0.5);
    var count = min(rays, params.half.w);
    // the mean luminance of the last few frames and of all (`out_fast`)
    var fast = -1.0;
    var long = -1.0;
    if (past.count > 0.0) {
        // (a moving surface's few frames, never more than `half.w`: that is
        // AURORA_RT_RAW's cap of one, rt_shadows.rs `history_cap`, and
        // otherwise at least 32, above HISTORY_MOVING)
        var most = min(select(params.half.w, HISTORY_MOVING, back.moving), params.half.w);
        if ((back.moving || part(PART_SKIN)) && part(PART_SETTLE)) {
            // its last few frames against a still surface's history of it
            let short = min(HISTORY_MOVING, params.half.w);
            let few = min(past.count + 1.0, short);
            if (part(PART_SKIN) && back.rides && past.count > short) {
                let held_to = max(past.moment - luma(past.color) * luma(past.color), 0.0);
                let up = caught_up(past, back, n, sqrt(held_to / short));
                past.color *= up;
                past.long *= up;
                past.moment *= up * up;
            }
            fast = mix(past.fast, luma(sample), 1.0 / few);
            // (a slower one keeps its frames: `caught_up` follows its light)
            if (back.moving) {
                let frames = min(past.count + 1.0, params.half.w);
                let held_as = select(luma(past.color), past.long, part(PART_SKIN));
                let slow = mix(held_as, luma(sample), 1.0 / frames);
                let spread_of = max(mix(past.moment, moment, 1.0 / frames) - slow * slow, 0.0);
                let sigma = sqrt(spread_of / few);
                most = settled_frames(slow, fast, sigma, params.half.w, short);
            }
        }
        most = 1.0 / lamps_fresh(world, 1.0 / most);
        if (!back.moving && part(PART_WAKE)) {
            most = 1.0 / movers_fresh(world, 1.0 / most);
        }
        if (light_changed(world)) {
            most = min(most, params.changes.z);
        }
        count = min(past.count + 1.0, most);
        color = mix(past.color, sample, 1.0 / count);
        moment = mix(past.moment, moment, 1.0 / count);
        if (part(PART_SKIN)) {
            long = mix(past.long, luma(sample), 1.0 / count);
        }
    }
    let toss = vec3<f32>(chance(id.xy, u32(params.mode.z), 30u), chance(id.xy, u32(params.mode.z), 31u).x);
    let means = select(vec2<f32>(luma(color)), vec2<f32>(fast, long), vec2<f32>(fast, long) >= vec2<f32>(0.0));
    textureStore(out_fast, hp, vec4<f32>(means, 0.0, 0.0));
    textureStore(out_color, hp, vec4<f32>(dithered(color, toss), count));
    textureStore(out_guide, hp, vec4<f32>(pack_normal(n), dist, moment));
}

// How open the places the reflection passes are drawn from are (texel i
// for `params.points[i]`), 1 where there is none: the passes see no screen
// of their own, so their faces take the openness of the place they are
// seen from (common.wgsl `reflection_open`). A probe's capture and the
// mirror otherwise lit a closed room with the whole sky's ambient and
// mirrored the outside on its shiny faces, which the view's shiny faces
// reflect in turn.
fn gi_points() {
    for (var i = 0u; i < 2u; i++) {
        var open = 1.0;
        if (params.points[i].w > 0.0) {
            open = gi_open_at(params.points[i].xyz);
        }
        textureStore(out_points, vec2<i32>(i32(i), 0), vec4<f32>(open, open, 0.0, 0.0));
    }
}

// One of the six axes: x, y, z, then their opposites.
fn axis_of(a: u32) -> vec3<f32> {
    let axis = a % 3u;
    let s = select(-1.0, 1.0, a < 3u);
    return vec3<f32>(select(0.0, s, axis == 0u), select(0.0, s, axis == 1u), select(0.0, s, axis == 2u));
}

// Whether nothing placed stands within `reach` of `origin` along `dir`. The
// avatars stop none, as for `sky_seen`: the ray may start inside one.
fn clear_along(origin: vec3<f32>, dir: vec3<f32>, reach: f32) -> bool {
    if (!unblocked(origin, dir, reach, false)) {
        return false;
    }
    let moved = placed_hit(origin, dir, 0u);
    return moved < 0.0 || moved >= reach;
}

// The light of the place the see-through rigged layers of the skeleton of
// `slot` take (strands of hair, lashes, a gloss on the lips: common.wgsl
// `read_fiber_place`), along the axis `a` (x, y, z, then their opposites),
// in the rows under the layers' light (`sky_layer_store`), the slot's
// column. Such layers overlap, and the screen's light describes one surface
// a pixel: they took the whole sky's ambient and none of the bounced light,
// and glowed in a dark room (#5729). The first row, written with the first
// axis: the skeleton's palette entry in r (its low eleven bits) and g (the
// others: a 16-bit float holds 2048 whole), and 1 in a, 0 for an empty
// slot. The six after, one an axis: the light the faces around bounce onto
// a face turned that way, at the Indirect light intensity, and in a the
// share of the sky it sees. The six last: how open the place is that way
// (`GiRead::open`, 1 where the volume does not cover it). The probes' own
// answer, their visibility by rays: they stand a metre and a half apart, so
// one place a skeleton is all they tell apart, and every strand takes the
// same light. One axis a call: a pixel that read the six kept its whole
// group waiting, 0.08 ms more a frame before a crowd of twenty.
fn fiber_place(slot: u32, a: u32) {
    let at = vec2<i32>(i32(slot), 2 * i32(params.half.y));
    let place = params.fibers[slot];
    if (place.w <= 0.0) {
        if (a == 0u) {
            textureStore(out_shading_sky, at, vec4<f32>(0.0));
        }
        return;
    }
    let r = gi_read(place.xyz, axis_of(a), vec3<f32>(0.0), 0.0);
    textureStore(out_shading_sky, at + vec2<i32>(0, 1 + i32(a)), vec4<f32>(gi_bounced(r) * params.half.z, gi_sky_share(r)));
    textureStore(out_shading_sky, at + vec2<i32>(0, 7 + i32(a)), vec4<f32>(clamp(mix(1.0, r.open, r.weight), 0.0, 1.0), 0.0, 0.0, 1.0));
    if (a == 0u) {
        let base = u32(place.w) - 1u;
        textureStore(out_shading_sky, at, vec4<f32>(f32(base & 2047u), f32(base >> 11u), 0.0, 1.0));
    }
}

// The pixels looked at about an avatar for the settled light there, how far
// from its middle they are taken (m), and how far a surface may stand from it.
const PICTURE_TRIES: u32 = 58u;
const PICTURE_ROUND: f32 = 1.4;
const PICTURE_NEAR: f32 = 2.0;
var<workgroup> picture_axes: array<vec4<f32>, 6>;
var<workgroup> picture_ways: array<f32, 6>;
var<workgroup> picture_feet: array<f32, 4>;
var<workgroup> picture_suns: array<f32, 4>;
// common.wgsl `picture_height`: the first height about an avatar's middle
// its lights are asked for at, and how far apart the four are (m).
const PICTURE_FOOT: f32 = -0.9;
const PICTURE_STEP: f32 = 0.6;
var<workgroup> picture_more: array<vec4<f32>, PICTURE_TRIES>;
var<workgroup> picture_probes: array<vec4<f32>, PICTURE_TRIES>;
var<workgroup> picture_found: array<f32, PICTURE_TRIES>;

// The half resolution pixel of the place `at`; negative behind the eye.
fn half_pixel(at: vec3<f32>) -> vec2<f32> {
    let clip = params.clip_from_world * vec4<f32>(at, 1.0);
    if (clip.w <= 1e-3) {
        return vec2<f32>(-1.0);
    }
    return (clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5) * params.half.xy;
}

// The light of the places of the avatars this frame's impostor pictures show,
// a group each, in the three rows of `out_points` of the picture (common.wgsl
// `read_picture_place`). A column an axis: the bounced light and the sky's
// share, then how open the place is that way. In the column after those,
// whether the sun or the moon reaches the avatar at four heights
// (`picture_sun`), and in the last row the same of each lamp, a column each
// (`picture_lamp`).
//
// A picture is taken once and kept, so it has no history of its own for the
// rays' noise: its light is the probes', as a skeleton's see-through layers
// (`fiber_place`). The probes stand a metre and a half apart, and a room lit
// by a neon strip is a third darker by them than by the rays: their light is
// brought to the level the rays settled at on the surfaces about the avatar
// (the floor, a wall: its card is not in the depth the rays start from), as a
// pixel nothing is kept for starts (`started`), or the avatar changed its
// level as it became an impostor. By what the rays found more than the probes
// there, over the avatar's own light where that is more. What a surface has
// more counts by how little of the sky it sees: the open ground, lit by the
// sky alone, has a bounce of next to nothing by the probes and some from the
// avatars on it, which says nothing of the avatar. What it has less counts
// whole: beside a wall the probes let through some light of its other side.
@compute @workgroup_size(8, 8)
fn cs_gi_pictures(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let place = params.points[2u + group.x];
    if (place.w > 0.0) {
        // where the heights stand: over the floor of who sits or lies
        if (local < 4u) {
            let height = PICTURE_FOOT + PICTURE_STEP * f32(local);
            let way = vec3<f32>(0.0, 0.0, sign(height));
            var clear = abs(height);
            for (var k = 0u; k < 3u && !clear_along(place.xyz, way, clear); k++) {
                clear *= 0.5;
            }
            picture_feet[local] = place.z + way.z * clear;
        }
    }
    workgroupBarrier();
    if (place.w > 0.0) {
        gi_probe_rays = diag() != DIAG_NO_PROBE_RAYS;
        if (local < 6u) {
            let r = gi_read(place.xyz, axis_of(local), vec3<f32>(0.0), 0.0);
            picture_axes[local] = vec4<f32>(gi_bounced(r), gi_sky_share(r));
            picture_ways[local] = clamp(mix(1.0, r.open, r.weight), 0.0, 1.0);
            if (local < 4u) {
                let start = vec3<f32>(place.xy, picture_feet[local]);
                picture_suns[local] = select(0.0, 1.0,
                    params.lit.light.w <= 0.0 || clear_along(start, params.lit.light.xyz, params.mode.x));
            }
        } else {
            let i = local - 6u;
            var more = vec4<f32>(0.0);
            var probes = vec4<f32>(0.0);
            var counted = 0.0;
            // the golden angle, in rings of equal area; the reach by the
            // axis the eye sees at its longest (from above, not the height)
            let middle = half_pixel(place.xyz);
            let metre = max(distance(half_pixel(place.xyz + vec3<f32>(0.0, 0.0, 1.0)), middle),
                            max(distance(half_pixel(place.xyz + vec3<f32>(1.0, 0.0, 0.0)), middle),
                                distance(half_pixel(place.xyz + vec3<f32>(0.0, 1.0, 0.0)), middle)));
            let radius = PICTURE_ROUND * metre * sqrt((f32(i) + 0.5) / f32(PICTURE_TRIES));
            let angle = 2.0 * PI * f32(i) * 0.61803399;
            let q = vec2<i32>(floor(middle + vec2<f32>(cos(angle), sin(angle)) * radius));
            if (middle.x >= 0.0 && all(q >= vec2<i32>(0)) && all(q < vec2<i32>(params.half.xy))) {
                let s = gi_surface(q);
                let settled = textureLoad(gi_color, q, 0);
                if ((s.depth > 0.0 || s.layer.z > 0.0) && settled.a > 0.0 && distance(s.world, place.xyz) < PICTURE_NEAR) {
                    let n = unpack_normal(textureLoad(gi_guide, q, 0).xy);
                    let r = gi_read(s.world, n, params.camera.xyz - s.world, 0.0);
                    if (r.weight > 0.5) {
                        let enclosed = 1.0 - clamp(textureLoad(sky_tex, q, 0).r, 0.0, 1.0);
                        probes = vec4<f32>(gi_bounced(r), gi_sky_share(r));
                        let found = vec4<f32>(settled.rgb, 1.0 - enclosed) - probes;
                        more = select(found, found * enclosed, found > vec4<f32>(0.0));
                        counted = 1.0;
                    }
                }
            }
            picture_more[i] = more;
            picture_probes[i] = probes;
            picture_found[i] = counted;
        }
        var lamp = vec4<f32>(1.0);
        if (local < u32(params.lamps.x) && distance(lights[local].pos_radius.xyz, place.xyz) < lights[local].pos_radius.w + 1.0) {
            for (var k = 0u; k < 4u; k++) {
                let start = vec3<f32>(place.xy, picture_feet[k]);
                let to = lamp_ray(local, start);
                lamp[k] = select(0.0, 1.0, to.w <= 0.0 || clear_along(start, to.xyz, to.w));
            }
        }
        textureStore(out_points, vec2<i32>(i32(local), 3 + 3 * i32(group.x)), lamp);
    }
    workgroupBarrier();
    if (place.w <= 0.0 || local >= 6u) {
        return;
    }
    var more = vec4<f32>(0.0);
    var probes = vec4<f32>(0.0);
    var found = 0.0;
    for (var i = 0u; i < PICTURE_TRIES; i++) {
        more += picture_more[i];
        probes += picture_probes[i];
        found += picture_found[i];
    }
    var mean = vec4<f32>(1e-4);
    for (var a = 0u; a < 6u; a++) {
        mean += picture_axes[a] / 6.0;
    }
    more /= max(found, 1.0);
    probes /= max(found, 1.0);
    let level = clamp(1.0 + more / max(probes, mean), vec4<f32>(1.0 / START_SCALE), vec4<f32>(START_SCALE));
    let light = picture_axes[local] * level;
    let at = vec2<i32>(i32(local), 1 + 3 * i32(group.x));
    textureStore(out_points, at, vec4<f32>(light.rgb * params.half.z, clamp(light.a, 0.0, 1.0)));
    textureStore(out_points, at + vec2<i32>(0, 1), vec4<f32>(picture_ways[local], 0.0, 0.0, 1.0));
    if (local == 0u) {
        textureStore(out_points, at + vec2<i32>(6, 1), vec4<f32>(picture_suns[0], picture_suns[1], picture_suns[2], picture_suns[3]));
    }
}

// The sky's pass: `gi_sky_pixel`, counted as `cs_gi`, and its tile's mark
// (`sky_tiles`).
@compute @workgroup_size(8, 8)
fn cs_gi_sky(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    if (local == 0u) {
        atomicStore(&sky_tile_marks, 0u);
        atomicStore(&sky_group_own, 0u);
        atomicStore(&sky_group_fresh, 0u);
        atomicStore(&sky_group_turned, 0u);
    }
    workgroupBarrier();
    gi_count_start(1u, group);
    let start = gi_sky_start(id);
    if (start.x != 0u) {
        atomicAdd(&sky_group_own, 1u);
    }
    if (start.y != 0u) {
        atomicAdd(&sky_group_fresh, 1u);
    }
    if (start.z != 0u) {
        atomicAdd(&sky_group_turned, 1u);
    }
    workgroupBarrier();
    let counted = vec3<u32>(atomicLoad(&sky_group_own), atomicLoad(&sky_group_fresh), atomicLoad(&sky_group_turned));
    atomicOr(&sky_tile_marks, gi_sky_pixel(id, counted));
    gi_count_flush();
    workgroupBarrier();
    if (local == 0u) {
        let marks = atomicLoad(&sky_tile_marks);
        let pooled = shares_differ(marks & 15u) || shares_differ(marks >> 4u);
        sky_tiles[group.x + group.y * ((u32(params.half.x) + 7u) / 8u)] = select(0u, 1u, pooled);
    }
}

// The frames a pixel's share of the sky averages at least, whatever the
// frame rate (the light's history is half a second of them, `params.half.w`):
// the share changes with the faces around, not with the lights, and at a
// ray a frame fewer leave their grain in the shadows.
const SKY_FRAMES: f32 = 32.0;
// The frames the reflection's share averages at least, however fast the
// eye goes (`gi_sky_pixel`).
const OPEN_FRAMES: f32 = 4.0;
// How sure of its mean a share is to be, as a part of it, and the share
// under which that part is of `SHARE_LEAST` (a thousandth of the sky's
// ambient more or less shows nowhere): `share_lack`.
const SHARE_SURE: f32 = 0.015;
const SHARE_LEAST: f32 = 0.002;
// `pack_sky`: what the share is multiplied by, to stay under the frames'
// whole number.
const SKY_PACK: f32 = 0.99;
// (`DIAG_SKY_REFERENCE`; `pack_sky` holds the share to a 4000th beside it)
const SKY_REFERENCE_RAYS: f32 = 2048.0;
// (`DIAG_SKY_FRESH`)
const SKY_FRESH_RAYS: u32 = 256u;
// How far the mean of the normals a share's rays were cast about may be
// from the face's own, as the sine of the angle between them
// (`gi_sky_start`): three hundredths of the sky's ambient at most on a
// face the sky's edge crosses, where the share changes fastest with the
// normal (by half of it a radian).
const SKY_TURN: f32 = 0.03;
// The part of a face's bend over a screen pixel (`bend_beside`'s, over a
// traced pixel's side) that mean may be off by besides: the jitter shows a
// still face up to half a screen pixel to either side along each of the
// screen's axes, and the mean of its frames is the face's own normal. No
// less: a part of the bend along one axis alone left the back of an avatar
// standing still, which bends along both, a twentieth lighter in a patch
// (frames lost at each breath, and the pooling's rays in their place, from
// the open skin around).
const TURN_BEND: f32 = 0.5;
// GGX's alpha (the roughness squared, of a roughness of 0.3) of the face
// `open_seen` spreads its rays as. The pass runs before the frame's faces
// are drawn and knows no pixel's own roughness. The rays tell what stands
// in a reflection's way, which the roughness changes little; a mirror's,
// all one way, would draw what stands there in steps of the traced pixels.
const OPEN_ALPHA: f32 = 0.09;

// How much of its frames a share's history keeps on a face whose normal is
// `lag` from the mean of those its rays were cast about, which may be
// `most` from it (the sines of the angles): the frames that put the mean at
// `most`, as a face that turns evenly leaves it behind by the turn of each
// frame it holds.
fn turn_worth(lag: f32, most: f32) -> f32 {
    return min(most / max(lag, 1e-6), 1.0);
}

// How far the normal `n` of the traced pixel `hp` (its guide `guide`) is
// from those of the traced pixels beside it that show its surface, the
// further of the two along each of the screen's axes, both together: the
// surface's bend over a traced pixel. Along an axis with the surface on
// one side only (its rim, where a rounded body turns from the view ever
// faster), twice what that side tells.
fn bend_beside(hp: vec2<i32>, guide: vec4<f32>, n: vec3<f32>) -> f32 {
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    var bend = 0.0;
    for (var axis = 0u; axis < 2u; axis++) {
        var along = 0.0;
        var sides = 0u;
        for (var side = -1; side <= 1; side += 2) {
            let q = clamp(hp + select(vec2<i32>(0, side), vec2<i32>(side, 0), axis == 0u), vec2<i32>(0), last);
            let beside = textureLoad(gi_guide, q, 0);
            if (beside.z > 0.0 && abs(beside.z - guide.z) <= max(0.03, 0.03 * guide.z)) {
                along = max(along, distance(unpack_normal(beside.xy), n));
                sides += 1u;
            }
        }
        bend += along * select(1.0, 2.0, sides == 1u);
    }
    return bend;
}

// The mean of normals summed in `sum`, and `n` where they cancel out (or
// none was summed).
fn mean_normal(sum: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let l = length(sum);
    if (l > 1e-4) {
        return sum / l;
    }
    return n;
}

// What the shares `m`, each the mean of `n` rays that passed or did not,
// lack of rays to be sure of their means, from 0 (none) to 1 (as many
// again, or more): rt_denoise.wgsl `cs_atrous_shares` pools the rays of
// the surface around by as much, and has the same function (rt_shadows.rs
// `the_shares_lack_the_same_rays_in_both_shaders`). A mean of `n` rays
// deviates by the root of m (1 - m) / n: it is sure once that is under
// `SHARE_SURE` of it. The share is taken as likely as its rays leave it
// (Krichevsky and Trofimov's estimate): no ray of a few that passed is not
// a share of nothing. A share that is no ray's mean (`n` 0) lacks none.
fn share_lack(m: vec2<f32>, n: vec2<f32>) -> vec2<f32> {
    let likely = (m * n + vec2<f32>(0.5)) / (n + vec2<f32>(1.0));
    let allowed = SHARE_SURE * (likely + vec2<f32>(SHARE_LEAST));
    let wanted = likely * (vec2<f32>(1.0) - likely) / (allowed * allowed);
    return clamp(wanted / max(n, vec2<f32>(1e-3)) - vec2<f32>(1.0), vec2<f32>(0.0), vec2<f32>(1.0)) * step(vec2<f32>(0.5), n);
}

// What a share, the mean of `rays` rays, says of its tile's (`cs_gi_sky`),
// in four bits: 4, it is not nothing, and 1, it lacks rays as well
// (`share_lack`); 8, it is not everything, and 2, it lacks rays as well.
fn share_marks(share: f32, rays: f32, lack: f32) -> u32 {
    if (rays < 0.5) {
        return 0u;
    }
    var marks = 0u;
    if (share > 0.5 * SHARE_LEAST) {
        marks |= select(4u, 5u, lack > 0.0);
    }
    if (share < 1.0 - 0.5 * SHARE_LEAST) {
        marks |= select(8u, 10u, lack > 0.0);
    }
    return marks;
}

// Whether a tile whose pixels' `share_marks` are `marks`, together, has
// rays to pool: one of its shares lacks some, and they are not all nothing
// or all everything. Those, pooled, are themselves again: a room no ray
// leaves, open ground. A pixel the view just uncovered in a shadow, whose
// single ray passed, is a share of everything among shares of nothing, and
// the brightest dot there is: its tile is pooled.
fn shares_differ(marks: u32) -> bool {
    return ((marks & 1u) != 0u && (marks & 8u) != 0u) || ((marks & 2u) != 0u && (marks & 4u) != 0u);
}

// A share of the sky and the frames it averages in one number (the
// history is one channel): the frames, whole, and the share in the rest.
fn pack_sky(share: f32, count: f32) -> f32 {
    return round(count) + clamp(share, 0.0, 1.0) * SKY_PACK;
}

// How far along `dir` from `origin` a ray meets a placed thing that moves (a
// vehicle, a door), or -1. Those are traced with the avatars, and the rays
// that ask for the sky left all of that level out: the floor under a
// vehicle, dark while it stood, took the whole sky's light from its first
// step to the next still set after its last.
fn placed_hit(origin: vec3<f32>, dir: vec3<f32>, ray_flags: u32) -> f32 {
    if (params.mode.y < 1.5 || !posed_traced() || !part(PART_WAKE)) {
        return -1.0;
    }
    var rq: ray_query;
    rayQueryInitialize(&rq, posed_tlas, RayDesc(ray_flags, PLACED, 0.0, params.mode.x, origin, dir));
    while (rayQueryProceed(&rq)) {
        if (stops(rayQueryGetCandidateIntersection(&rq), true, dir)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let hit = rayQueryGetCommittedIntersection(&rq);
    return select(-1.0, hit.t, hit.kind != RAY_QUERY_INTERSECTION_NONE);
}

// Whether `record` is a placed face's, not one an avatar's bones or its
// attachment points carry.
fn is_placed(record: u32) -> bool {
    return (record_vec(record, RECORD_FLAGS).x & (FLAG_SKINNED | FLAG_ANCHORED)) == 0u;
}

// The share of `rays` cosine-weighted rays from `origin` about `n` that meet
// no face of the scene within the rays' reach: what the pixel sees of the
// sky. Any face stops a ray, from either side, as it stops the view's rays
// (`gi_trace_pixel`); the avatars stop none, as they hide no probe, and
// what is placed and moves does (`placed_hit`).
fn sky_seen(id: vec2<u32>, origin: vec3<f32>, n: vec3<f32>, rays: u32) -> f32 {
    let frame = u32(params.mode.z);
    var rq: ray_query;
    var seen = 0.0;
    for (var k = 0u; k < rays; k++) {
        let dir = cosine_dir(n, chance(id, frame, 50u + k));
        rayQueryInitialize(&rq, scene_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, SOLID, 0.0, params.mode.x, origin, dir));
        while (rayQueryProceed(&rq)) {
            if (stops(rayQueryGetCandidateIntersection(&rq), false, dir)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        if (rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE
            && placed_hit(origin, dir, RAY_FLAG_TERMINATE_ON_FIRST_HIT) < 0.0) {
            seen += 1.0;
        }
    }
    return seen / f32(rays);
}

// The share of `rays` rays from `origin` that no face of the scene stops:
// what the reflection of the pixel, seen from `v`, sees of the place the
// default reflection probe shows (common.wgsl `default_probe_outside`).
// The rays go about `v` mirrored by `n`, spread as a face of `OPEN_ALPHA`
// spreads the light (`ggx_facet`); one that would leave under the triangle
// `flat` is folded back over it. Each goes to its nearest face: the terrain
// stops none, the probe shows it from wherever the eye is. A face stops
// less from half the rays' reach on and nothing at the reach, where it
// would otherwise show at once as the view nears it. The avatars stop
// none, as for `sky_seen`.
fn open_seen(id: vec2<u32>, origin: vec3<f32>, v: vec3<f32>, n: vec3<f32>, flat: vec3<f32>, rays: u32) -> f32 {
    let frame = u32(params.mode.z);
    let reach = params.mode.x;
    var rq: ray_query;
    var seen = 0.0;
    for (var k = 0u; k < rays; k++) {
        var dir = reflect(-v, ggx_facet(n, v, OPEN_ALPHA, chance(id, frame, 80u + k)));
        let under = dot(dir, flat);
        if (under < 0.0) {
            dir -= 2.0 * under * flat;
        }
        rayQueryInitialize(&rq, scene_tlas, RayDesc(0u, SOLID, 0.0, reach, origin, dir));
        while (rayQueryProceed(&rq)) {
            if (stops(rayQueryGetCandidateIntersection(&rq), false, dir)) {
                rayQueryConfirmIntersection(&rq);
            }
        }
        let hit = rayQueryGetCommittedIntersection(&rq);
        var shows = 1.0;
        if (hit.kind != RAY_QUERY_INTERSECTION_NONE) {
            let record = hit_of(false, hit.instance_custom_data, hit.geometry_index, hit.primitive_index).record;
            if ((record_vec(record, RECORD_FLAGS).x & FLAG_TERRAIN) == 0u) {
                shows = smoothstep(0.5 * reach, reach, hit.t);
            }
        }
        if (shows > 0.0) {
            let moved = placed_hit(origin, dir, 0u);
            if (moved >= 0.0) {
                shows = min(shows, smoothstep(0.5 * reach, reach, moved));
            }
        }
        seen += shows;
    }
    return seen / f32(rays);
}

// rt_view.wgsl `from_eye` at a place between the pixels: `p` in pixels, a
// pixel's centre at its number.
fn from_eye_at(p: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = (p + vec2<f32>(0.5)) * params.screen.zw * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let m = params.world_from_clip;
    let eye = params.camera.xyz;
    let place = (m[0].xyz - eye * m[0].w) * ndc.x + (m[1].xyz - eye * m[1].w) * ndc.y
        + (m[2].xyz - eye * m[2].w) * depth + (m[3].xyz - eye * m[3].w);
    return place / (m[0].w * ndc.x + m[1].w * ndc.y + m[2].w * depth + m[3].w);
}

// Where the surface was last frame for the sky's share, whose history is
// the longest and is read again each frame: a place a pixel off, the same
// way each frame, carries the open floor's share into a shadow, in patches.
// The place is the one the view's move gives, without the jitter of either
// frame, as the prepass's motion is: a still view's pixel was itself
// (`sky_kept`, which goes on to where last frame's pixels showed it).
fn sky_back(pixel: vec2<i32>, depth: f32, world: vec3<f32>, dist: f32) -> Back {
    return back_from(pixel, prev_pixel_through(params.prev_clip_from_clip, pixel, depth), world, dist);
}

// A surface's share of the sky last frame and the frames it averages (0
// without any), the same of its reflection's share of the place, and the
// mean of the normals the sky's share's rays were cast about.
struct SkyKept {
    share: f32,
    count: f32,
    open: f32,
    open_count: f32,
    normal: vec3<f32>,
};

// Whether last frame's traced pixel `q` held the face at `pixel` (`back`, at
// `dist` from the eye and `height` from it along the triangle's normal
// `flat`, the shading's `n`), `exact` being where the face was among last
// frame's traced pixels: its guide is at the distance the face's plane has
// there and faces the same way. The plane's own slope is counted, to the
// place between this frame's pixels that `q` showed: seen from near the
// ground, a floor's distance changes by more than `held`'s tolerance within
// one traced pixel, and a view that moved lost the history of the pixels
// that fell between two of last frame's (grain, for as long as it moved).
fn sky_held(q: vec2<i32>, exact: vec2<f32>, pixel: vec2<i32>, back: Back, dist: f32, height: f32, flat: vec3<f32>, n: vec3<f32>) -> bool {
    // how far the plane is along the ray of the place as far from this
    // pixel as `q` is from where the face was
    let through = from_eye_at(vec2<f32>(pixel) + (vec2<f32>(q) - exact) * params.grid.x, 0.5);
    let slant = dot(through, flat);
    if (abs(slant) < 1e-6 * length(through)) {
        return false;
    }
    let there = length(through) * height / slant;
    let was = textureLoad(prev_guide, q, 0);
    return there > 0.0 && was.z > 0.0 && abs(was.z - (back.expected + there - dist)) <= back.tolerance
        && dot(unpack_normal(was.xy), n) >= 0.9;
}

// Last frame's shares of the face at `pixel` (`back`, `world` at `dist`
// from the eye, the triangle's normal `flat`, the shading's `n`): those of
// the four traced pixels the face was between, each as near as it is, of
// those that held it (`sky_held`); with `nearest`, the nearest's alone (the
// reference's rays are one pixel's). Each share counts by the rays it is
// the mean of: beside a pixel of thirty frames, one the view just
// uncovered, whose single ray passed, is not half of their mean.
//
// Where the face was is `back`'s place, which leaves the jitter aside: a
// still view's pixel reads itself alone, and its history is the mean of
// its own rays. Read where the jitter puts the face, between two pixels at
// every frame, the history spreads further at each frame and a share's
// edge with it: the floor beside a shadow lights the shadow's rim. Nothing
// here smooths a ray a frame: the rays a pixel lacks are its surface's
// around, pooled by what each pixel's say (rt_denoise.wgsl
// `cs_atrous_shares`) and not by how near they are.
fn sky_kept(pixel: vec2<i32>, back: Back, world: vec3<f32>, dist: f32, flat: vec3<f32>, n: vec3<f32>, nearest: bool) -> SkyKept {
    var k = SkyKept(0.0, 0.0, 0.0, 0.0, n);
    if (params.mode.w < 0.5 || back.at.x < 0.0) {
        return k;
    }
    // a traced pixel is the first of its block
    let c = (back.at - vec2<f32>(0.5)) * params.grid.y;
    // (where last frame's pixels showed the face: the jitter's move further)
    let exact = c + params.jitter_back.xy * params.grid.y;
    let corner = vec2<i32>(floor(c));
    var f = c - floor(c);
    if (nearest) {
        f = step(vec2<f32>(0.5), f);
    }
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    let height = dot(world - params.camera.xyz, flat);
    var weight = 0.0;
    var normals = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let q = corner + o;
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        // (a still view's three other pixels weigh nothing, and are not read)
        if (w < 0.01 || any(q < vec2<i32>(0)) || any(q > last) || !sky_held(q, exact, pixel, back, dist, height, flat, n)) {
            continue;
        }
        let all_there = textureLoad(prev_sky, q, 0);
        let kept_there = all_there.rg;
        let rays_there = floor(kept_there) * w;
        normals += unpack_normal(all_there.ba) * rays_there.x;
        k.share += fract(kept_there.x) / SKY_PACK * rays_there.x;
        k.count += rays_there.x;
        k.open += fract(kept_there.y) / SKY_PACK * rays_there.y;
        k.open_count += rays_there.y;
        weight += w;
    }
    if (weight < 1e-3) {
        return sky_kept_beside(pixel, back, c, exact, corner, f, dist, height, flat, n, nearest);
    }
    // (the shares over their rays, then the rays a pixel has of them)
    k.share /= max(k.count, 1e-6);
    k.normal = mean_normal(normals, n);
    k.open /= max(k.open_count, 1e-6);
    k.count /= weight;
    k.open_count /= weight;
    return k;
}

// `sky_kept` where none of the pixels it read held the face: a strand of
// lace, a vine or a leaf's edge, thinner than a traced pixel, which the
// jittered pixel shows one frame and misses the next (what stands behind it
// the other). Such a pixel had no history at any frame and traced
// `RESET_RAYS` of each share at every one: in a skybox hung with lace, 37 ms
// of the sky's pass (41 ms; 4 ms with one ray). The nearest of last frame's
// traced pixels around the place (`c`, among last frame's pixels; `corner`
// and `f` as `sky_kept` read them) that held the same face lends its
// shares: the face's own, as `cs_atrous_shares` pools them, a pixel's alone
// and not a blend that spreads at each frame. They count as no more rays than
// a reset traces, so the pixel's own rays soon outweigh them where it keeps
// its history after all. The reference keeps its own pixel's.
fn sky_kept_beside(pixel: vec2<i32>, back: Back, c: vec2<f32>, exact: vec2<f32>, corner: vec2<i32>, f: vec2<f32>, dist: f32, height: f32, flat: vec3<f32>, n: vec3<f32>, nearest: bool) -> SkyKept {
    var k = SkyKept(0.0, 0.0, 0.0, 0.0, n);
    if (nearest) {
        return k;
    }
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    let mid = vec2<i32>(floor(c + vec2<f32>(0.5)));
    var best = 1e9;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = mid + vec2<i32>(x, y);
            let o = q - corner;
            // (the four `sky_kept` read, and failed)
            if (all(o >= vec2<i32>(0)) && all(o <= vec2<i32>(1))
                && mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y)) >= 0.01) {
                continue;
            }
            let d = distance(vec2<f32>(q), c);
            if (d >= best || any(q < vec2<i32>(0)) || any(q > last) || !sky_held(q, exact, pixel, back, dist, height, flat, n)) {
                continue;
            }
            let all_there = textureLoad(prev_sky, q, 0);
            let kept_there = all_there.rg;
            let rays_there = min(floor(kept_there), vec2<f32>(f32(RESET_RAYS)));
            if (rays_there.x < 1.0) {
                continue;
            }
            best = d;
            // (as rays cast about this pixel's own normal: the lender's is
            // another place's, held to its face at every frame, and not
            // this face's a turn ago; `gi_sky_start` would trace the lent
            // rays again at each frame)
            k = SkyKept(fract(kept_there.x) / SKY_PACK, rays_there.x, fract(kept_there.y) / SKY_PACK, rays_there.y, n);
        }
    }
    return k;
}

// What the shading reads of the translucent layer before the traced pixel
// `hp` (common.wgsl `sky_at_layer`): its distance, what it sees of the sky
// and what its reflection sees of the place, from the probes (`sky`, the
// pixel's own, where the pixel traced the layer itself and `probes` says
// the probes gave it: a pixel's own rays are a ray a frame, pooled only
// after this pass); and, a second image's height down, the light bounced
// onto it, from the traced pixels around that are as far. (g was how open
// the opaque surface is, which the shading now reads at the screen's size,
// `out_open`.)
fn sky_layer_store(hp: vec2<i32>, guide: vec4<f32>, sky: vec2<f32>, probes: bool) {
    var layer_distance = 0.0;
    var visibility = vec2<f32>(1.0);
    if (params.lamps.w > 0.5) {
        let layer = textureLoad(sky_layer, hp, 0);
        if (!direct_only_layer(layer.w) && layer.z > 0.0 && (guide.z <= 0.0 || layer.z <= guide.z + max(0.03, 0.01 * layer.z))) {
            layer_distance = layer.z;
            let n = mesh_normal(layer.xy);
            if (probes && abs(guide.z - layer.z) <= max(0.01, 0.002 * layer.z) && dot(n, unpack_normal(guide.xy)) > 0.98) {
                visibility = sky;
            } else {
                let offset = layer_offset(hp, layer.z);
                visibility = gi_sky_view(params.camera.xyz + offset, n, -offset);
            }
        }
    }
    textureStore(out_shading_sky, hp, vec4<f32>(layer_distance, 1.0, visibility));
    if (layer_distance > 0.0) {
        var bounced = vec3<f32>(0.0);
        var total = 0.0;
        let reach = max(0.03, 0.01 * layer_distance);
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let q = clamp(hp + vec2<i32>(x,y), vec2<i32>(0), vec2<i32>(params.half.xy) - 1);
                let dist = textureLoad(gi_guide, q, 0).z;
                let w = (1.0 - smoothstep(reach, 2.0 * reach, abs(layer_distance - dist))) / f32(1 + x*x + y*y);
                if (dist > 0.0 && w > 0.0) {
                    bounced += textureLoad(gi_color, q, 0).rgb * w;
                    total += w;
                }
            }
        }
        textureStore(out_shading_sky, hp + vec2<i32>(0, i32(params.half.y)),
            vec4<f32>(bounced * (params.half.z / max(total, 1e-5)), 1.0));
    }
}

// What `gi_sky_start` found of an invocation's traced pixel, for
// `gi_sky_pixel` once its group has counted the pixels without history.
struct SkyStart {
    // in the image
    live: bool,
    s: GiSurface,
    guide: vec4<f32>,
    // its shares are its own rays' (`gi_sky_pixel`), and what follows is set
    own: bool,
    flat: vec3<f32>,
    back: Back,
    // the reference's 2048 rays (`DIAG_SKY_REFERENCE`, `DIAG_SKY_SPLIT`)
    truth: bool,
    past: SkyKept,
    // no history
    fresh: bool,
    // the rays of each share's history a turn of the view took from it
    lost: vec2<f32>,
    // those a turn of the face took, of a pixel without history's rays
    turned: vec2<f32>,
};
var<private> sky_start: SkyStart;

// A pixel without history traces `RESET_RAYS` where at least one pixel in
// this many of its group's with their own rays has none either: what a view
// uncovers comes in patches (the screen's edge, the side of a body), where
// the pooling finds no rays around. Scattered pixels, a strand at a time,
// stay under it. The rays a turn of the face took are traced again by the
// same count: a body that turns fills its groups, and a turned pixel alone
// is the rim of a thing that moves over a still one (the drops of a
// fountain), which shows another face than a frame ago. Each such pixel had
// its group wait on its rays: 0.010 ms of the pass's 0.047 in the still
// demo, for its fountain alone.
const SKY_ALONE_PART: u32 = 2u;

// The rays a still face keeps of the `had` its history holds (x), and those
// it traces again besides its frame's one (y), where what moves beside it
// takes the share `fresh` of a frame (`movers_fresh`): as many as a
// reset's lacks there, however short the history. Only what the history
// lost was traced again, and the ground a wheel had just uncovered, a ray
// or two old, stayed half last frame's: a dark spot behind each wheel.
fn beside_mover(had: f32, fresh: f32) -> vec2<f32> {
    let reset = f32(RESET_RAYS);
    let holds = max(select((reset + 1.0) * (1.0 - fresh), 1.0 / fresh - 1.0, fresh * (reset + 1.0) <= 1.0), 1.0);
    return vec2<f32>(min(had, holds), ceil(max(reset - holds, 0.0)));
}

// The first half of `gi_sky_pixel`: the traced pixel `id`'s surface and
// last frame's shares of it (`sky_kept`), in `sky_start`. Returns
// (whether the pixel has its own rays, whether it has no history, whether a
// turn of its face took rays from it), for its group to count.
fn gi_sky_start(id: vec3<u32>) -> vec3<u32> {
    gi_probe_rays = diag() != DIAG_NO_PROBE_RAYS;
    if (all(id.xy == vec2<u32>(0u))) {
        gi_points();
    }
    if (id.y < 6u && id.x < FIBER_SLOTS) {
        fiber_place(id.x, id.y);
    }
    let hp = vec2<i32>(id.xy);
    sky_start.live = all(hp < vec2<i32>(params.half.xy));
    sky_start.own = false;
    sky_start.fresh = false;
    if (!sky_start.live) {
        return vec3<u32>(0u);
    }
    let pixel = hp * grid_step();
    let s = gi_surface(hp);
    let guide = textureLoad(gi_guide, hp, 0);
    sky_start.s = s;
    sky_start.guide = guide;
    if (guide.z <= 0.0) {
        return vec3<u32>(0u);
    }
    let view = diag();
    let pos = s.world;
    let n = unpack_normal(guide.xy);
    let dist = distance(pos, params.camera.xyz);
    // (`gi_sky_pixel` says why a layer has its own rays where it lies on
    // its surface)
    var lies = s.layer.z <= 0.0;
    if (!lies && s.depth > 0.0) {
        let behind = distance(unproject(pixel, s.depth), params.camera.xyz);
        // (rt_view.wgsl `LAYER_REACH`)
        lies = abs(behind - s.layer.z) <= max(LAYER_REACH, 0.01 * s.layer.z);
    }
    sky_start.own = gi.frame.y != 0u && view != DIAG_SKY_PROBES && view != DIAG_VIEW_SHARES && lies;
    if (!sky_start.own) {
        return vec3<u32>(0u);
    }
    sky_start.flat = gi_flat(s, pixel);
    sky_start.back = sky_back(pixel, s.depth, pos, dist);
    sky_start.truth = view == DIAG_SKY_REFERENCE || view == DIAG_SKY_FRESH
        || (view == DIAG_SKY_SPLIT && f32(pixel.x) >= params.screen.x * 0.5);
    sky_start.past = sky_kept(pixel, sky_start.back, pos, dist, sky_start.flat, n, sky_start.truth);
    if (view == DIAG_SKY_FRESH) {
        sky_start.past = SkyKept(0.0, 0.0, 0.0, 0.0, n);
    }
    // A face seen edge-on that turns to the eye spreads each traced pixel of
    // its history over several of this frame's (`spread`), each with the
    // whole count: the shares of a few rays, cast where the face grazed the
    // view, were kept for all their frames across the side of a body the
    // view turned to. Where one ray in thirty sees the sky (a room under a
    // sky without sun, where the sky's share is all the light there is) the
    // skin showed bands and patches up to half too dark or too light, for
    // the second its history takes. The history counts for as much less as
    // the bounced light's does, and the pixel traces again the rays that
    // takes from it (`gi_sky_pixel`): thinned alone, the few rays left drew
    // blotches as large as the pooling reaches.
    sky_start.lost = vec2<f32>(0.0);
    sky_start.turned = vec2<f32>(0.0);
    if (part(PART_STRETCH) && !sky_start.truth) {
        let worth = spread(pos, n, sky_start.back);
        sky_start.lost = vec2<f32>(sky_start.past.count, sky_start.past.open_count) * (1.0 - worth);
        sky_start.past.count *= worth;
        sky_start.past.open_count *= worth;
    }
    // A share of the sky is what the face sees about its normal. On a face
    // that turns on its own (a body that dances, an object a script spins)
    // the history holds the rays of the ways it faced, half a second of
    // them: the side turning to the open sky stayed as dark as it was, the
    // side turning from it as light, in cloudy patches where the pixels'
    // histories differed in length (4.6 % of the light on a body rocking 40
    // degrees a second under a sky without sun,
    // `AURORA_DEMO_PHYSICS=rock`). The history keeps the frames that leave
    // the mean of its rays' normals within `SKY_TURN` of the face's own
    // (`turn_worth`), a ray's at least (the pixel is not one without
    // history), and the pixel traces again what that takes of the rays a
    // pixel without history traces (`RESET_RAYS`), where the turn comes in
    // a patch (`gi_sky_pixel`, `SKY_ALONE_PART`): its history is no shorter
    // than such a pixel's. Thinned alone, the
    // history of a body that dances was three to five rays long: under a
    // sky that trees and walls half hide, where a ray passes or does not,
    // blotches as large as the pooling reaches, pale where it reaches open
    // skin (a dance on the grid, 2026-12-20). A history that keeps a
    // reset's rays traces none again: a slow turn costs no ray.
    //
    // The reflection's share is thinned as far: its rays are traced in the
    // same frames, and turn twice as far as the face over a spread
    // (`OPEN_ALPHA`) three times `SKY_TURN`.
    if (part(PART_TURN) && !sky_start.truth && sky_start.past.count >= 0.5) {
        let lag = length(cross(n, sky_start.past.normal));
        if (lag > SKY_TURN) {
            let most = SKY_TURN + TURN_BEND * params.grid.y * bend_beside(hp, guide, n);
            let had = vec2<f32>(sky_start.past.count, sky_start.past.open_count);
            let kept = max(had * turn_worth(lag, most), min(had, vec2<f32>(1.0)));
            sky_start.turned = ceil(clamp(vec2<f32>(f32(RESET_RAYS)) - kept, vec2<f32>(0.0), had - kept));
            sky_start.past.count = kept.x;
            sky_start.past.open_count = kept.y;
        }
    }
    // What passes a still face hides the sky from it, and then no longer:
    // the history gives way as far as `movers_fresh` says, and the rays that
    // takes from it are traced again as a turn's are. Each frame then adds
    // one ray and as many as a history shorter than a reset's lacks.
    if (part(PART_WAKE) && !sky_start.truth && !sky_start.back.moving && params.changes.w > 0.5) {
        let had = vec2<f32>(sky_start.past.count, sky_start.past.open_count);
        let fresh = movers_fresh(pos, 1.0 / max(params.half.w, SKY_FRAMES));
        let of_sky = beside_mover(had.x, fresh);
        let of_open = beside_mover(had.y, fresh);
        sky_start.turned = max(sky_start.turned, vec2<f32>(of_sky.y, of_open.y));
        sky_start.past.count = of_sky.x;
        sky_start.past.open_count = of_open.x;
    }
    sky_start.fresh = sky_start.truth || params.mode.w < 0.5 || sky_start.past.count < 0.5;
    return vec3<u32>(1u, select(0u, 1u, sky_start.fresh), select(0u, 1u, sky_start.turned.x + sky_start.turned.y > 0.0));
}

// What a traced pixel sees of the sky and what its reflection sees of the
// place (common.wgsl `screen_sky`, `screen_open`), at the place and with the
// normal its guide holds: both whole where it holds no face, and the
// probes' own (gi_sample.wgsl `gi_sky_view`) without their rays. The
// probes stand metres apart: a pixel under a parked car read the light of
// those beside the car, in patches of their size. Its own rays say it, a
// ray a frame for each share, averaged with last frame's (`sky_kept`): the
// sky's is the indirect light's ray of the frame, one of the same rays
// (`ray_missed`), and the reflection's is traced here.
//
// A ray passes or does not. Under that car one in a hundred sees the sky,
// and a pixel's mean of the frames it keeps is nothing or a bright dot, the
// brighter the fewer its frames (a face the view just uncovered): no
// history is long enough. Each share goes out with the rays it is the mean
// of, for the pixels of its surface around to pool theirs with it
// (rt_denoise.wgsl `cs_atrous_shares`) before `cs_gi_filter` brings it up.
// Returns what its shares say of its tile's (`share_marks`, the sky's then
// the reflection's four bits higher), for the tile's mark.
//
// `group` is how many of its group's pixels have their own rays and how
// many of those have no history (`gi_sky_start`).
fn gi_sky_pixel(id: vec3<u32>, group: vec3<u32>) -> u32 {
    if (!sky_start.live) {
        return 0u;
    }
    let hp = vec2<i32>(id.xy);
    let pixel = hp * grid_step();
    let s = sky_start.s;
    let guide = sky_start.guide;
    var sky = vec2<f32>(1.0);
    var kept_now = vec2<f32>(pack_sky(1.0, 0.0));
    // (the mean of the normals the sky's share's rays were cast about)
    var kept_normal = vec3<f32>(0.0, 0.0, 1.0);
    // (`sky` is the probes' answer, or none)
    var probes = true;
    // The rays each share is the mean of. 0: it is no ray's mean (the
    // probes' own, the reference's), and is left as it is.
    var rays_of = vec2<f32>(0.0);
    // (for `DIAG_VIEW_SKY_FRAMES`: the share of its whole history)
    var frames = 0.0;
    var moved = 0.0;
    let view = diag();
    if (guide.z > 0.0) {
        let pos = s.world;
        let n = unpack_normal(guide.xy);
        let dist = distance(pos, params.camera.xyz);
        // The pixel's own rays say both shares, with the probes
        // (`gi.frame.y`; without them the whole sky's ambient reaches every
        // place, as before them). The probes are read only where their own
        // answer is shown: eight of them a cascade, and a ray to those
        // whose distances do not settle whether they see the pixel.
        // A pixel that traced the translucent layer before it
        // (`gi_surface`) has its own rays too where the layer lies on the
        // solid surface behind it (a shell of fur, a layer of clothing: as
        // near as common.wgsl `layer_on_surface` asks), which sees the same
        // sky: its ray is one of that surface's. A layer that stands off
        // (a pane before a room) keeps the probes' answer, as the shading
        // reads the layer's own from them (`sky_layer_store`).
        let own = sky_start.own;
        if (!own || view == DIAG_OPEN_PROBES) {
            sky = gi_sky_view(pos, n, params.camera.xyz - pos);
        }
        if (view == DIAG_VIEW_SHARES) {
            textureStore(out_sky, hp, vec4<f32>(gi_shares, 1.0));
            sky_layer_store(hp, guide, sky, probes);
            return 0u;
        }
        if (own) {
            probes = view == DIAG_OPEN_PROBES;
            let flat = sky_start.flat;
            let back = sky_start.back;
            let truth = sky_start.truth;
            let past = sky_start.past;
            let fresh = sky_start.fresh;
            // With no history (a photo, a new size, and each pixel a moving
            // view uncovers: what comes in at the screen's edge, what stood
            // behind an avatar, the side of a body the view turns to), as
            // many rays as the light's, the pass's own. One ray a frame
            // left such a pixel black or white, and the pixels uncovered
            // with it too: splotches over the skin of an avatar the view
            // turns around, for the half second their history took.
            //
            // A pixel alone without one among pixels that kept theirs (a
            // strand of lace or a leaf's edge that no pixel around held,
            // `sky_kept_beside`) traces one ray: its share goes out as one
            // ray's mean, and the pooling gives it those of its surface
            // around (rt_denoise.wgsl `cs_atrous_shares`). Scattered over
            // lace and ivy, such pixels had nearly every group of the pass
            // wait on one pixel's `RESET_RAYS`.
            let reset = truth || params.mode.w < 0.5 || (fresh && group.y * SKY_ALONE_PART >= group.x);
            let origin = ray_origin(pos, flat, dist);
            var rays = select(1u, RESET_RAYS, reset);
            if (view == DIAG_SKY_FRESH) {
                rays = SKY_FRESH_RAYS;
            }
            // The rays a turn of the view took from each share's history
            // (`gi_sky_start`) are traced again, no more than a pixel
            // without history traces: the history is as long as it was, of
            // rays cast from where the pixel is. Those a turn of the face
            // took as well, of such a pixel's rays, where the turn takes
            // rays from a patch of the group (`SKY_ALONE_PART`). Half a turn
            // round a still body in a dim room, 7 degrees a frame
            // (`AURORA_DEMO_MESH_BODY=rezzed,side=-1.2` in the neon room,
            // under a sky without sun): the sky's share on its skin was
            // 3.9 / 255 from that of 384 rays a frame (of 9.2; rms over
            // blurred patches, two such runs 0.14 apart), 0.6 and blotched
            // with the history thinned alone, 0.4 with its rays traced
            // again; no cost to measure in the traced passes' 1.2 ms
            // during the turn, and none in a still view (2026-12-19).
            let wide = group.z * SKY_ALONE_PART >= group.x;
            let again = vec2<u32>(min(sky_start.lost + select(vec2<f32>(0.0), sky_start.turned, wide), vec2<f32>(f32(RESET_RAYS))));
            let open_rays = rays + again.y;
            var seen = 0.0;
            if (fresh) {
                rays += again.x;
                seen = sky_seen(id.xy, origin, n, rays);
            } else {
                if (ray_missed(textureLoad(hit_tex, hp, 0))) {
                    seen = 1.0;
                }
                if (again.x > 0u) {
                    seen = (seen + sky_seen(id.xy, origin, n, again.x) * f32(again.x)) / f32(again.x + 1u);
                    rays += again.x;
                }
            }
            // (as many frames on a surface that moved on its own: what it
            // sees of the sky changes no faster for it, and the light's
            // eight frames leave its grain for as long as it moves)
            let most = select(max(params.half.w, SKY_FRAMES), SKY_REFERENCE_RAYS, truth);
            let count = min(past.count + f32(rays), max(most, f32(rays)));
            sky.x = mix(past.share, seen, f32(rays) / count);
            kept_now = vec2<f32>(pack_sky(sky.x, count), pack_sky(1.0, 0.0));
            kept_normal = mean_normal(mix(past.normal, n, f32(rays) / count), n);
            rays_of.x = select(count, 0.0, truth);
            // The reflection's rays go where the eye's direction sends
            // them. Its history holds the frames in which the eye went, as
            // the face sees it, by no more than the rays are spread: more
            // would show what stood in the reflection's way from where the
            // eye was.
            if (view != DIAG_OPEN_PROBES) {
                let open = open_seen(id.xy, origin, (params.camera.xyz - pos) / max(dist, 1e-4), n, flat, open_rays);
                let went = distance(params.camera.xyz, params.prev_camera.xyz) / max(dist, 1e-4);
                let open_most = clamp(2.0 * OPEN_ALPHA / max(went, 1e-9), OPEN_FRAMES, most);
                let open_count = min(past.open_count + f32(open_rays), max(open_most, f32(open_rays)));
                sky.y = mix(past.open, open, f32(open_rays) / open_count);
                kept_now.y = pack_sky(sky.y, open_count);
                rays_of.y = select(open_count, 0.0, truth);
            }
            frames = min(count / max(params.half.w, SKY_FRAMES), 1.0);
            moved = select(0.0, 1.0, back.moving);
        }
    }
    textureStore(out_sky_kept, hp, vec4<f32>(kept_now, pack_normal(kept_normal)));
    if (view == DIAG_VIEW_SKY_FRAMES) {
        // (its view reads the frames in the rays' place: nothing is pooled)
        textureStore(out_sky, hp, vec4<f32>(sky, 0.0, 0.5 * frames + moved));
        sky_layer_store(hp, guide, sky, probes);
        return 0u;
    }
    textureStore(out_sky, hp, vec4<f32>(sky, rays_of));
    sky_layer_store(hp, guide, sky, probes);
    if (view == DIAG_SKY_ALONE) {
        return 0u;
    }
    let lack = share_lack(sky, rays_of);
    return share_marks(sky.x, rays_of.x, lack.x) | (share_marks(sky.y, rays_of.y, lack.y) << 4u);
}

// `cs_gi_filter`'s traced pixels, read once by its workgroup: the 8 x 8
// screen pixels of a workgroup take their 4 x 4 taps among 7 x 7 traced
// pixels at most (5 x 5 at a step of 4), each read here by one invocation
// in the place of up to sixteen. Each holds what the traced pixel at
// `GiTile`'s place, clamped to the image, gives: the guide's distance and
// normal, the light, the sky's share and the reflection's. The same values
// in the same order: the image is the same as with each tap read on its
// own.
const GI_TILE: u32 = 8u;
var<workgroup> gi_tile_dist: array<f32, 64>;
var<workgroup> gi_tile_light: array<vec3<f32>, 64>;
var<workgroup> gi_tile_sky: array<vec2<f32>, 64>;
var<workgroup> gi_tile_normal: array<vec3<f32>, 64>;

@compute @workgroup_size(8, 8)
fn cs_gi_filter(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    // The tile's first traced pixel: the one before the first the
    // workgroup's first pixel takes (its taps go from -1 to 2).
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    let first = vec2<i32>(floor(vec2<f32>(group.xy * GI_TILE) * params.grid.y)) - vec2<i32>(1);
    {
        let q = clamp(first + vec2<i32>(i32(local % GI_TILE), i32(local / GI_TILE)), vec2<i32>(0), last);
        let guide = textureLoad(gi_guide, q, 0);
        gi_tile_dist[local] = guide.z;
        gi_tile_normal[local] = unpack_normal(guide.xy);
        gi_tile_light[local] = textureLoad(gi_color, q, 0).rgb;
        gi_tile_sky[local] = textureLoad(sky_tex, q, 0).rg;
    }
    workgroupBarrier();
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    if (depth <= 0.0) {
        // (a: the whole sky, so that a face's edge sampled towards the sky
        // keeps its ambient)
        textureStore(out_gi, pixel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(out_open, pixel, vec4<f32>(1.0));
        return;
    }
    let dist = distance(unproject(pixel, depth), params.camera.xyz);
    let creases = part(PART_CREASE);
    var n = vec3<f32>(0.0);
    if (creases) {
        n = smooth_normal(pixel, normal_at(pixel, depth));
    }
    // a half resolution pixel is the first of its 2×2
    let centre = vec2<f32>(pixel) * params.grid.y;
    let base = vec2<i32>(floor(centre));
    // The traced pixels of this one's own face weigh more: nearer, of the
    // same depth and facing the same way. Depth alone tells an outline,
    // not the crease between two faces of one thing, where it runs on:
    // each block there took the light of whichever face its traced pixel
    // was on, a sawtooth along the crease that crawled as the view moved.
    // A pixel with none of its own face around it (a face a pixel or two
    // wide) takes the others' by depth alone, as before.
    //
    // Measured at 1600 x 1000 on an RTX 5090 (2026-12-07). The edge of a
    // box seen close in `AURORA_DEMO_NEON_ROOM`, its top lit and its side
    // not: the pixels between the two faces' levels 4.1 across the crease
    // by depth alone and 2.7 with the facing (6.9 and 4.1 at the Low
    // quality's step of 4), still and while the view turns. A worn skirt
    // with a fringe that sways (`AURORA_DEMO_SKIRT=1,worn,sway`): a third
    // fewer dots in the bounced light (5.9 to 3.9) and a tenth fewer
    // blotches. 0.012 ms of the traced passes' 1.41 before a standing crowd
    // of 40.
    var sum = vec3<f32>(0.0);
    var sky_sum = vec2<f32>(0.0);
    var weight = 0.0;
    var sum_any = vec3<f32>(0.0);
    var sky_any = vec2<f32>(0.0);
    var weight_any = 0.0;
    for (var y = -1; y <= 2; y++) {
        for (var x = -1; x <= 2; x++) {
            let at = base + vec2<i32>(x, y);
            let q = clamp(at, vec2<i32>(0), last);
            let k = u32(at.x - first.x) + GI_TILE * u32(at.y - first.y);
            let qd = gi_tile_dist[k];
            if (qd <= 0.0) {
                continue;
            }
            let off = vec2<f32>(q) - centre;
            // nearer and of the same depth weigh more
            let w_space = exp(-dot(off, off));
            let w_depth = exp(-abs(qd - dist) / (0.01 + 0.02 * dist));
            let w_any = w_space * w_depth;
            var w = w_any;
            if (creases) {
                w *= pow(max(dot(n, gi_tile_normal[k]), 0.0), 16.0);
            }
            sum += gi_tile_light[k] * w;
            sky_sum += gi_tile_sky[k] * w;
            weight += w;
            sum_any += gi_tile_light[k] * w_any;
            sky_any += gi_tile_sky[k] * w_any;
            weight_any += w_any;
        }
    }
    if (weight <= 1e-4) {
        sum = sum_any;
        sky_sum = sky_any;
        weight = weight_any;
    }
    let gi = select(vec3<f32>(0.0), sum / max(weight, 1e-6), weight > 1e-4);
    // a: the share of the sky's ambient the traced probes let through
    // (`cs_gi_sky`, upsampled as the light; common.wgsl `screen_sky`), the
    // whole sky where no half resolution pixel holds the face
    let shares = select(vec2<f32>(1.0), sky_sum / max(weight, 1e-6), weight > 1e-4);
    let sky = shares.x;
    let view = diag();
    // (`DIAG_VIEW_SHARES` keeps something else in the traced pixels)
    textureStore(out_open, pixel, vec4<f32>(select(shares.y, 1.0, view == DIAG_VIEW_SHARES)));
    if (view == DIAG_VIEW_SHARES) {
        // (the traced pixel of this one's block, unfiltered: a share has
        // hard edges, which are what is looked for)
        let s = textureLoad(sky_tex, clamp(base, vec2<i32>(0), last), 0);
        let nothing = max(1.0 - s.x - s.y - s.z, 0.0);
        textureStore(out_gi, pixel, vec4<f32>(vec3<f32>(nothing, s.y, s.z) * s.a * 2.0, 0.0));
        return;
    }
    if (view == DIAG_VIEW_SKY_FRAMES) {
        // (`gi_sky_pixel`: half the frames' share, and 1 more when moving)
        let f = textureLoad(sky_tex, clamp(base, vec2<i32>(0), last), 0).a;
        let moving = select(0.0, 1.0, f > 0.75);
        let frames = (f - moving) * 2.0;
        textureStore(out_gi, pixel, vec4<f32>(vec3<f32>(1.0 - frames, frames, moving * 2.0) * 0.5, 0.0));
        return;
    }
    if (view == DIAG_VIEW_SKY) {
        textureStore(out_gi, pixel, vec4<f32>(0.0, 0.0, 0.0, sky));
        return;
    }
    if (view == DIAG_VIEW_LIGHT) {
        textureStore(out_gi, pixel, vec4<f32>(gi * params.half.z, 0.0));
        return;
    }
    textureStore(out_gi, pixel, vec4<f32>(gi * params.half.z, sky));
}
