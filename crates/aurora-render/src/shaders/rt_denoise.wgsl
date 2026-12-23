// The denoiser of the traced passes that keep a history (rt_shadows.rs
// `Denoise`: rt_gi.wgsl's indirect light, rt_lights.wgsl's share of the
// local light), after SVGF (Schied et al. 2017, "Spatiotemporal
// Variance-Guided Filtering"):
//
// `cs_variance`: each pixel's variance from the luminance moments its
// history kept (the guide's `w`); where the history is short, from its
// neighbours' moments instead, raised the shorter it is. Each 8×8 tile
// with any variance is marked (`tiles`), as AMD's FidelityFX Shadow
// Denoiser and NVIDIA's NRD SIGMA classify theirs.
// `cs_atrous`, `ATROUS_PASSES` times (rt_shadows.rs) with the step
// doubling: an à-trous wavelet (3×3 with holes, which costs half SVGF's 5×5
// for the same reach once the steps double) whose weights stop at a different depth, a
// different normal and, by the variance, a luminance too far apart to be
// noise: the noisy parts blur wide, the edges and the real changes stay.
// A tile whose own pixels and its neighbours' have none (a light's share
// lit through or shadowed through, most of the image) is copied as it is:
// the filter would leave each of its pixels unchanged. The passes write to
// two images in turn, so from the third on the image a pass writes to
// holds such a tile already, from the pass before the last: it is copied
// once to each image and left alone after (`params.mode.z`, `.w`).
//
// The image filtered: rgb a value, a its history's frames (`cs_variance`'s
// input) or its variance (`cs_atrous`'s). The guide (rt_history.wgsl
// `pack_normal`): xy the normal, z the distance from the eye (0 where
// nothing is), w the second moment of the luminance.
//
// `cs_variance_pair` and `cs_atrous_pair` are the same for two numbers
// filtered at once, each by its own variance: rt_lights.wgsl's share of
// the local light (r, its frames in a, its second moment in the guide) and
// the sun's light
// (g, its frames in b as rt_lights.wgsl `sun_frames_kept` packs them,
// below zero where its shadow is sharp; a ray is
// stopped or is not, so its second moment is its mean). Between the passes
// b and a are their variances. One pass's
// reads serve both, and a shadow's sharp edge is not blurred by the noise
// of the other light's penumbra across it. Beside the pair,
// `cs_atrous_pair` filters the share by colour (rt_lights.wgsl's tint) with
// the share's weights, where `params.mode.x` says there is one.
//
// `cs_atrous_shares` is another filter, with such passes (one more,
// rt_shadows.rs `SHARE_PASSES`) and the same stops at another surface: the
// two shares rt_gi.wgsl's sky pass gives each
// traced pixel (`gi_sky_pixel`: r what it sees of the sky, g what its
// reflection sees of the place), each the mean of rays that passed or did
// not, with their number beside (b, a). No variance is measured: such a
// mean says its own (`share_lack`), and the sky pass marks the tiles
// itself. A history cannot be long enough where one ray in a hundred
// passes (the floor under a parked car: each pixel's mean is nothing, or a
// bright dot). Each pass pools the rays of the surface around into the
// pixels that lack some, ray for ray: a pixel weighs as the rays it holds,
// one the view just uncovered as its one or two, and takes its surface's
// share at once. The pooled share goes on with the rays it now stands for,
// and a pixel that has enough stops there: a wall's foot keeps the detail
// its rays resolve, the floor under the car is pooled through every pass.
// A neighbour whose share is too far from the pixel's to be the same
// share's chance is left out (`alike`), so a shadow's edge stays.

struct Params {
    // width, height of the image, z: this pass's step (pixels), w: the
    // variance under which a pixel has no noise worth filtering
    size: vec4<f32>,
    // x: 1 when the pair has a tint beside (`input_tint`); y: over 0 when
    // `cs_atrous`'s image is kept as the next frame's history, a number
    // that changes with the frame (`dithered`), and for `cs_atrous_shares`
    // the part of the rays its weights count that this pass brings
    // (rt_shadows.rs `pooled_rays_brought`); z: 1 when `output` holds
    // the tiles with no noise already, w: 1 when `output_tint` does
    mode: vec4<f32>,
};

// The view the image was traced in (rt_shadows.rs `DenoiseSeen`): from the
// eye, a place on the ray through the first pixel (w: 1 while `AURORA_RT_AB`'s
// `steep` is taken out, `apart`), and how far it goes for the next pixel to
// the right and down.
struct Seen {
    first: vec4<f32>,
    // (w: 1 while `AURORA_RT_AB`'s `width` is taken out, `sun_passes`)
    right: vec4<f32>,
    // (w: 1 while `few` is, `sun_own`, and 2 more while `lone` is, `lone`)
    down: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(7) var<uniform> seen: Seen;
@group(0) @binding(1) var input: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var output: texture_storage_2d<rgba16float, write>;
// one per 8×8 tile, row by row: 1 when a pixel of it has variance (for
// `cs_atrous_shares`: when its shares have rays to pool, rt_gi.wgsl
// `sky_tiles`)
@group(0) @binding(4) var<storage, read_write> tiles: array<u32>;
// `cs_atrous_pair` alone: rgb the share by colour, a the frames of the
// share's history (rt_lights.wgsl `share_frames_kept`, for `lone`), read and
// written only with `params.mode.x`
@group(0) @binding(5) var input_tint: texture_2d<f32>;
@group(0) @binding(6) var output_tint: texture_storage_2d<rgba16float, write>;
// `cs_variance_pair` alone: the sun's rays of this frame (rt_shadows.wgsl
// `out_tex`: g 1 where one was stopped, b the width of its shadow's penumbra
// there, rt_sun_ray.wgsl `pack_penumbra`)
@group(0) @binding(8) var sun_rays: texture_2d<f32>;

var<workgroup> tile_noisy: atomic<u32>;

// Frames under which the variance comes from the neighbours.
const SHORT_HISTORY: f32 = 4.0;
// How many standard deviations apart two luminances may be and still be
// one surface's noise (SVGF's sigma_l), and how sharp the normals' stop is
// (its sigma_n).
const SIGMA_LUMA: f32 = 4.0;
const NORMAL_POWER: f32 = 64.0;
// The weight of its surface's pixels around under which a pixel is alone
// (`cs_atrous` and `cs_atrous_pair`: the eight around weigh 3 together,
// `variance_at` and `variance_pair_at`: 48), and takes the others' at its
// depth for what it lacks.
const ALONE: f32 = 1.0;

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn unpack_normal(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// A hash of `v` (PCG).
fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

// `c` as a 16-bit float holds it, each channel rounded up or down by
// chance so that its mean is `c` (rt_gi.wgsl `dithered`, which says why):
// for the image kept as a history, another chance for each pixel `p` at
// each `frame`.
fn dithered(c: vec3<f32>, p: vec2<u32>, frame: u32) -> vec3<f32> {
    let a = pcg(p.x + pcg(p.y + pcg(frame)));
    let b = pcg(a);
    let u = vec3<f32>(f32(a >> 8u), f32(b >> 8u), f32(pcg(b) >> 8u)) / 16777216.0;
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(65504.0));
    let e = max(floor(log2(max(x, vec3<f32>(1.0e-30)))), vec3<f32>(-14.0));
    let step = exp2(e - vec3<f32>(10.0));
    let q = x / step;
    let lo = floor(q);
    return (lo + vec3<f32>(u < (q - lo))) * step;
}

fn inside(q: vec2<i32>) -> bool {
    return all(q >= vec2<i32>(0)) && all(q < vec2<i32>(params.size.xy));
}

// How much the distance changes from one pixel to the next about `p`: the
// smaller one-sided difference on each axis, so an edge beside the pixel
// does not count.
fn depth_slope(p: vec2<i32>, d: f32) -> f32 {
    var slope = 0.0;
    for (var axis = 0; axis < 2; axis++) {
        let o = select(vec2<i32>(0, 1), vec2<i32>(1, 0), axis == 0);
        var best = 1e9;
        for (var s = -1; s <= 1; s += 2) {
            let q = p + o * s;
            if (inside(q)) {
                let dq = textureLoad(guide, q, 0).z;
                if (dq > 0.0) {
                    best = min(best, abs(dq - d));
                }
            }
        }
        if (best < 1e9) {
            slope = max(slope, best);
        }
    }
    return slope;
}

// A pixel as the edge stops take it.
struct Place {
    // from the eye, and its normal
    at: vec3<f32>,
    n: vec3<f32>,
    // its distance from the eye, and that one's slope (`depth_slope`)
    d: f32,
    slope: f32,
    // how far off its plane a pixel of its surface may lie, for each pixel
    // between the two (m)
    off: f32,
};

// The place from the eye of what the pixel `p` shows at the distance `d`.
fn place_at(p: vec2<i32>, d: f32) -> vec3<f32> {
    return normalize(seen.first.xyz + seen.right.xyz * f32(p.x) + seen.down.xyz * f32(p.y)) * d;
}

fn place_of(p: vec2<i32>, n: vec3<f32>, d: f32) -> Place {
    let at = place_at(p, d);
    // half as far as it is beside, across the view, for what curves, and a
    // tenth of how far it is along the surface, for a smooth normal is not
    // quite its facet's
    let wide = distance(at, place_at(p + vec2<i32>(1, 1), d)) * 0.7;
    let facing = max(abs(dot(n, at)) / max(d, 1e-6), 0.02);
    return Place(at, n, d, depth_slope(p, d), wide * (0.5 + 0.1 / facing));
}

// Whether what lies `off` metres off a plane is of the surface there, 1 to
// 0, `pixels` away in the image. The distance alone does not say: ground
// seen through a gap a pixel wide has no pixel of its own beside it, so its
// slope is the step to what stands before it. The leaves of a bush passed
// for the ground between them, which took their light, twenty times its own,
// and gave it to the ground the view uncovered next to it (rt_gi.wgsl
// `started`): bright dots on dark snow (2026-12-22, grid report).
fn apart(own: Place, off: f32, pixels: f32) -> f32 {
    let most = own.off * pixels + 0.002 * own.d + 1e-3;
    return select(exp(-off * off / (most * most)), 1.0, seen.first.w > 0.5);
}

// The edge stops between the pixel `own` and the pixel `q` of guide `g`,
// `pixels` away: x the weight of a pixel of its surface, y that of one at its
// depth that faces another way (`alone`), and lies on a surface that meets
// this pixel.
fn geometry_stops(own: Place, q: vec2<i32>, g: vec4<f32>, pixels: f32) -> vec2<f32> {
    if (g.z <= 0.0) {
        return vec2<f32>(0.0);
    }
    let n_q = unpack_normal(g.xy);
    let to = place_at(q, g.z) - own.at;
    let w_n = pow(max(dot(own.n, n_q), 0.0), NORMAL_POWER);
    let w_z = exp(-abs(g.z - own.d) / (own.slope * pixels + 0.002 * own.d + 1e-3));
    return vec2<f32>(w_n * apart(own, abs(dot(own.n, to)), pixels), (1.0 - w_n) * apart(own, abs(dot(n_q, to)), pixels)) * w_z;
}

fn geometry_weight(own: Place, q: vec2<i32>, g: vec4<f32>, pixels: f32) -> f32 {
    return geometry_stops(own, q, g, pixels).x;
}

// How much a pixel lacks pixels of its own surface around, 0 to 1, from the
// weight `friends` of those it has. On the rounded edge of a mesh drawn
// smooth, on a thin part and on an outline seen edge-on, a pixel faces as
// none of its neighbours does: the normals' stop left it nothing to be
// filtered with, and it showed its own rays as they came. One pick lit too
// much (rt_gi.wgsl's reuse makes a few at each frame, which a flat surface
// averages away) stayed there a bright dot for as long as its history, and
// the edges sparkled, most of all with the view moving. Such a pixel takes
// the pixels at its depth whatever they face, by as much as it lacks its
// own: the light on an edge is between the lights of the faces it joins.
fn alone(friends: f32) -> f32 {
    return clamp(1.0 - friends / ALONE, 0.0, 1.0);
}

fn tiles_wide() -> u32 {
    return (u32(params.size.x) + 7u) / 8u;
}

// The variance of pixel `p`, written with its value to `output`.
fn variance_at(p: vec2<i32>) -> f32 {
    let g = textureLoad(guide, p, 0);
    let c = textureLoad(input, p, 0);
    if (g.z <= 0.0) {
        textureStore(output, p, vec4<f32>(c.rgb, 0.0));
        return 0.0;
    }
    let mean = luma(c.rgb);
    var variance = max(g.w - mean * mean, 0.0);
    if (c.a < SHORT_HISTORY) {
        // SVGF's spatial estimate: the moments of the neighbours on the
        // same surface, 7×7
        let n = unpack_normal(g.xy);
        let own = place_of(p, n, g.z);
        // x: of its surface, y: of the others at its depth (`alone`)
        var m1 = vec2<f32>(0.0);
        var m2 = vec2<f32>(0.0);
        var w_sum = vec2<f32>(0.0);
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                let q = p + vec2<i32>(x, y);
                if (!inside(q)) {
                    continue;
                }
                let gq = textureLoad(guide, q, 0);
                let w = geometry_stops(own, q, gq, length(vec2<f32>(f32(x), f32(y))));
                if (w.x + w.y <= 0.0) {
                    continue;
                }
                m1 += luma(textureLoad(input, q, 0).rgb) * w;
                m2 += gq.w * w;
                w_sum += w;
            }
        }
        // (the pixel itself weighs 1)
        let mix_in = vec2<f32>(1.0, alone(w_sum.x - 1.0));
        let weight = dot(w_sum, mix_in);
        if (weight > 0.0) {
            let mean1 = dot(m1, mix_in) / weight;
            let mean2 = dot(m2, mix_in) / weight;
            variance = max(mean2 - mean1 * mean1, 0.0) * SHORT_HISTORY / max(c.a, 1.0);
        }
    }
    textureStore(output, p, vec4<f32>(c.rgb, variance));
    return variance;
}

@compute @workgroup_size(8, 8)
fn cs_variance(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) tile: vec3<u32>,
) {
    if (local == 0u) {
        atomicStore(&tile_noisy, 0u);
    }
    workgroupBarrier();
    let p = vec2<i32>(id.xy);
    if (inside(p) && variance_at(p) > noise_floor()) {
        atomicOr(&tile_noisy, 1u);
    }
    workgroupBarrier();
    if (local == 0u) {
        tiles[tile.x + tile.y * tiles_wide()] = atomicLoad(&tile_noisy);
    }
}

// Whether tile `t` and the eight around it have no variance.
fn calm(t: vec2<i32>) -> bool {
    let wide = i32(tiles_wide());
    let high = (i32(params.size.y) + 7) / 8;
    for (var y = max(t.y - 1, 0); y <= min(t.y + 1, high - 1); y++) {
        for (var x = max(t.x - 1, 0); x <= min(t.x + 1, wide - 1); x++) {
            if (tiles[x + y * wide] != 0u) {
                return false;
            }
        }
    }
    return true;
}

@compute @workgroup_size(8, 8)
fn cs_atrous(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) tile: vec3<u32>) {
    let p = vec2<i32>(id.xy);
    if (!inside(p)) {
        return;
    }
    if (calm(vec2<i32>(tile.xy))) {
        if (params.mode.z < 0.5) {
            textureStore(output, p, textureLoad(input, p, 0));
        }
        return;
    }
    let c = textureLoad(input, p, 0);
    let g = textureLoad(guide, p, 0);
    if (g.z <= 0.0) {
        textureStore(output, p, c);
        return;
    }
    // the variance blurred 3×3 (SVGF): one pixel's is noisy itself
    var v = 0.0;
    var v_w = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y);
            if (inside(q)) {
                let k = select(0.5, 1.0, x == 0) * select(0.5, 1.0, y == 0);
                v += textureLoad(input, q, 0).a * k;
                v_w += k;
            }
        }
    }
    // no noise about it (lit through, or shadowed through, for long
    // enough): nothing to filter, which is most of the image
    if (v <= noise_floor() * v_w) {
        textureStore(output, p, c);
        return;
    }
    let sigma = SIGMA_LUMA * sqrt(max(v / v_w, 0.0)) + 1e-4;
    let step = i32(params.size.z);
    let n = unpack_normal(g.xy);
    let own = place_of(p, n, g.z);
    let l = luma(c.rgb);

    // of its surface, and of the others at its depth (`alone`); the
    // variances' sums: own by own, own by other, other by other
    var sum = vec3<f32>(0.0);
    var sum_other = vec3<f32>(0.0);
    var w_sum = vec2<f32>(0.0);
    var variance = vec3<f32>(0.0);
    var friends = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y) * step;
            if (!inside(q)) {
                continue;
            }
            let cq = textureLoad(input, q, 0);
            let gq = textureLoad(guide, q, 0);
            let pixels = length(vec2<f32>(f32(x), f32(y))) * f32(step);
            let k = select(0.5, 1.0, x == 0) * select(0.5, 1.0, y == 0);
            let stops = geometry_stops(own, q, gq, pixels);
            let w = k * exp(-abs(luma(cq.rgb) - l) / sigma) * stops;
            sum += cq.rgb * w.x;
            sum_other += cq.rgb * w.y;
            variance += cq.a * vec3<f32>(w.x * w.x, w.x * w.y, w.y * w.y);
            w_sum += w;
            if (x != 0 || y != 0) {
                friends += k * stops.x;
            }
        }
    }
    let lack = alone(friends);
    let weight = w_sum.x + lack * w_sum.y;
    if (weight <= 1e-6) {
        textureStore(output, p, c);
        return;
    }
    var value = (sum + sum_other * lack) / weight;
    if (params.mode.y > 0.5) {
        value = dithered(value, vec2<u32>(id.xy), u32(params.mode.y));
    }
    let spread = variance.x + 2.0 * lack * variance.y + lack * lack * variance.z;
    textureStore(output, p, vec4<f32>(value, spread / (weight * weight)));
}

// The à-trous passes (1 to 4; 0: none) that filter the sun's light where its
// shadow's penumbra is `wide` pixels: as many as reach no further than the
// penumbra goes, for one, two, three and four passes average 2, 6, 14 and 30
// pixels each way. Beyond its own softness a shadow has no noise, only the
// light beside it. A still shadow's edge was told from noise by its history
// (`SHARP_PENUMBRA`), and one that moves has none to tell it: it was filtered
// as the widest penumbra, and the light around it went over it. The shadows
// a body casts on itself, a few pixels wide between the thighs and under the
// chin, were gone while it moved and back once it stood (2026-12-22, grid
// report).
fn sun_passes(wide: f32) -> f32 {
    if (seen.right.w > 0.5) {
        return 4.0;
    }
    return dot(vec4<f32>(1.0), step(vec4<f32>(2.0, 6.0, 14.0, 30.0), vec4<f32>(wide)));
}
// (rt_sun_ray.wgsl's)
const PENUMBRA_SPAN: f32 = 32.0;

// The mean width of the penumbrae of the rays stopped around `p`, `reach`
// pixels each way, every other pixel (pixels). Far more than any where none
// was: the faint end of a wide one stops few.
fn penumbra_about(p: vec2<i32>, reach: i32) -> f32 {
    var sum = 0.0;
    var count = 0.0;
    for (var y = -reach; y <= reach; y++) {
        for (var x = -reach; x <= reach; x++) {
            let q = p + vec2<i32>(x, y);
            if (((x + y) & 1) != 0 || !inside(q)) {
                continue;
            }
            let ray = textureLoad(sun_rays, q, 0);
            if (ray.g > 0.5) {
                sum += ray.b * PENUMBRA_SPAN;
                count += 1.0;
            }
        }
    }
    return select(1e9, sum / max(count, 1.0), count > 0.0);
}

// The pair's variances between the passes, and in their signs how many
// passes may filter the sun's light there (`sun_passes`, 1 to 4 less one):
// the first's the ones, the second's the twos.
const VARIANCE_LEAST: f32 = 1e-6;
fn pack_variances(v: vec2<f32>, passes: f32) -> vec2<f32> {
    let few = u32(clamp(passes, 1.0, 4.0)) - 1u;
    return select(v, -max(v, vec2<f32>(VARIANCE_LEAST)), vec2<bool>((few & 1u) != 0u, (few & 2u) != 0u));
}
fn passes_of(v: vec2<f32>) -> f32 {
    return 1.0 + select(0.0, 1.0, v.x < 0.0) + select(0.0, 2.0, v.y < 0.0);
}

// How much of its own light the sun's history of `frames` frames is filtered
// from, the rest the mean of the pixels around it: none of it at one frame,
// all of it from `SHORT_HISTORY`. A shadow that moves keeps a frame or two
// (rt_lights.wgsl `sun_behind`), and a pixel of it holds what its one ray
// found, all the sun's light or none: no estimate of the light there, and
// the passes took it for one. They weigh a neighbour by how far its light is
// from the pixel's own, so a ray that passed through the dark end of a
// penumbra was an edge to them and stayed a bright dot, every frame in
// another place: the faint shadow of an arm or a leg that swings was a band
// of dots for as long as it moved, and Ray Reconstruction kept them as
// detail (2026-12-22, grid report). The history itself keeps its rays.
fn sun_own(frames: f32) -> f32 {
    // (`AURORA_RT_AB`'s `few` taken out: all its own, as it was)
    if ((u32(seen.down.w) & 1u) != 0u) {
        return 1.0;
    }
    return clamp((frames - 1.0) / (SHORT_HISTORY - 1.0), 0.0, 1.0);
}

// `alone` for the lamps' share. The normals' stop left it, too, nothing to
// filter a pixel with that faces as none around it does: a wrist, a hand,
// the fold of a sleeve, an outline seen edge-on. A still shadow's long
// history hid it. Where something moves, its shadow keeps a frame or two
// (rt_lights.wgsl `lamp_frames`), and such a pixel showed what its few rays
// found: under the lamps of a room the forearms and the hands of an avatar
// that moves its arms were dotted, and Ray Reconstruction made crawling
// blotches of the dots (2026-12-22, grid report). A pixel new that frame has
// no variance of its own either (`variance_pair_at` takes that of the pixels
// around it): alone, it passed for a quiet one and the passes left it as it
// was.
//
// Not the sun's shadow, which keeps to the pixels of its surface. The line
// of shade between two fingers is such a pixel too, with full light on the
// fingers beside it, and no ray of it is noise: filtered with the others at
// its depth, the creases of a hand that moves in the sun took the light of
// the skin beside them, and came back dark when it stood. Under lamps the
// same creases came nearer their standing shade with the others than
// without (hidden runs, 2026-12-23).
//
// And only while the share's history (`frames`, 0 without a share) is
// shorter than tells its light, by as much as it is: the narrow shade a lamp
// leaves between an arm and the body is a few such pixels wide, with the
// others at their depth in the light. With them a standing body's own
// shadows were 4 of 255 too light there, against 48 frames of its rays.
fn lone(friends: f32, frames: f32) -> f32 {
    // (`AURORA_RT_AB`'s `lone` taken out: its own surface's only, as it was)
    if ((u32(seen.down.w) & 2u) != 0u || frames <= 0.0) {
        return 0.0;
    }
    return alone(friends) * clamp((SHORT_HISTORY - frames) / (SHORT_HISTORY - 1.0), 0.0, 1.0);
}

// The share's variance (x) and the sun's (y) at pixel `p`, written with
// their values to `output`: the sun's, where its history is short, as the
// passes start from it (`sun_own`).
fn variance_pair_at(p: vec2<i32>) -> vec2<f32> {
    let g = textureLoad(guide, p, 0);
    let c = textureLoad(input, p, 0);
    if (g.z <= 0.0) {
        textureStore(output, p, vec4<f32>(c.rg, 0.0, 0.0));
        return vec2<f32>(0.0);
    }
    // A sharp shadow's sun (its frames below zero, rt_lights.wgsl
    // `SHARP_PENUMBRA`) has no noise to filter: what it holds between lit
    // and dark is how much of the pixel the shadow covers, and its
    // neighbours' is another amount. Filtered as a penumbra's noise, the
    // shadow of a part thinner than a pixel went into the light around it.
    let sharp = c.b < 0.0;
    let sun_frames = floor(abs(c.b));
    var variance = vec2<f32>(max(g.w - c.r * c.r, 0.0), select(c.g * (1.0 - c.g), 0.0, sharp));
    let short = min(c.a, select(sun_frames, SHORT_HISTORY, sharp)) < SHORT_HISTORY;
    // the sun's light around the pixel, where its history is short: the mean
    // of the pixels beside it (x) and of those three each way (y), and how
    // much of its own it keeps
    var around = vec2<f32>(c.g);
    var keeps = 1.0;
    if (short) {
        let n = unpack_normal(g.xy);
        let own = place_of(p, n, g.z);
        // the share and its second moment, x: of its surface, y: of the
        // others at its depth (`lone`)
        var m1_share = vec2<f32>(0.0);
        var m2 = vec2<f32>(0.0);
        var w_sum = vec2<f32>(0.0);
        // the sun's of its surface, and that of the pixels beside the pixel
        // with their weight
        var m1_sun = 0.0;
        var beside = vec2<f32>(0.0);
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                let q = p + vec2<i32>(x, y);
                if (!inside(q)) {
                    continue;
                }
                let gq = textureLoad(guide, q, 0);
                let w = geometry_stops(own, q, gq, length(vec2<f32>(f32(x), f32(y))));
                if (w.x + w.y <= 0.0) {
                    continue;
                }
                let cq = textureLoad(input, q, 0).rg;
                m1_share += cq.r * w;
                m2 += gq.w * w;
                w_sum += w;
                m1_sun += cq.g * w.x;
                if (max(abs(x), abs(y)) <= 1) {
                    beside += vec2<f32>(cq.g, 1.0) * w.x;
                }
            }
        }
        // (the pixel itself weighs 1)
        let mix_in = vec2<f32>(1.0, lone(w_sum.x - 1.0, c.a));
        let weight = dot(w_sum, mix_in);
        if (c.a < SHORT_HISTORY && weight > 0.0) {
            let mean = dot(m1_share, mix_in) / weight;
            variance.x = max(dot(m2, mix_in) / weight - mean * mean, 0.0) * SHORT_HISTORY / max(c.a, 1.0);
        }
        if (!sharp && sun_frames < SHORT_HISTORY && w_sum.x > 0.0) {
            let mean = m1_sun / w_sum.x;
            variance.y = max(variance.y, mean * (1.0 - mean)) * SHORT_HISTORY / max(sun_frames, 1.0);
            around = vec2<f32>(beside.x / max(beside.y, 1e-6), mean);
            keeps = sun_own(sun_frames);
        }
    }
    var passes = 4.0;
    var sun = c.g;
    if (variance.y > sun_floor(c.g)) {
        passes = sun_passes(penumbra_about(p, select(2, 3, short && !sharp)));
        if (passes < 1.0) {
            variance.y = 0.0;
        } else if (keeps < 1.0) {
            // (from no further than the passes go: one reaches the pixels
            // beside, two those three each way)
            sun = mix(select(around.x, around.y, passes > 1.5), c.g, keeps);
        }
    }
    textureStore(output, p, vec4<f32>(c.r, sun, pack_variances(variance, passes)));
    return variance;
}

@compute @workgroup_size(8, 8)
fn cs_variance_pair(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) tile: vec3<u32>,
) {
    if (local == 0u) {
        atomicStore(&tile_noisy, 0u);
    }
    workgroupBarrier();
    let p = vec2<i32>(id.xy);
    if (inside(p)) {
        let v = variance_pair_at(p);
        if (v.x > noise_floor() || v.y > sun_floor(textureLoad(input, p, 0).g)) {
            atomicOr(&tile_noisy, 1u);
        }
    }
    workgroupBarrier();
    if (local == 0u) {
        tiles[tile.x + tile.y * tiles_wide()] = atomicLoad(&tile_noisy);
    }
}

// The variance under which a pixel is left alone (rt_shadows.rs
// `SHARE_NOISE_FLOOR`: half a percent of the whole light).
fn noise_floor() -> f32 {
    return params.size.w;
}

// The same for the sun's shadow, by what the pixel shows: a deviation of
// 2 % of the light the pixel has (`sun`, the sun's share that arrives, over
// a shade taken as 0.3 % of the sun), and never more than `noise_floor`.
// Half a percent of the whole sun is nothing in full light and many times
// the shade at the dark end of a penumbra, where it left the dots alone.
fn sun_floor(sun: f32) -> f32 {
    let shown = 0.02 * (clamp(sun, 0.0, 1.0) + 0.003);
    return min(noise_floor(), shown * shown);
}

// A pixel of the pair's image, and of its tint's where there is one.
fn store_pair(p: vec2<i32>, c: vec4<f32>, tint: vec4<f32>) {
    textureStore(output, p, c);
    if (params.mode.x > 0.5) {
        textureStore(output_tint, p, tint);
    }
}

@compute @workgroup_size(8, 8)
fn cs_atrous_pair(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) tile: vec3<u32>) {
    let p = vec2<i32>(id.xy);
    if (!inside(p)) {
        return;
    }
    let tinted = params.mode.x > 0.5;
    if (calm(vec2<i32>(tile.xy))) {
        if (params.mode.z < 0.5) {
            textureStore(output, p, textureLoad(input, p, 0));
        }
        if (tinted && params.mode.w < 0.5) {
            textureStore(output_tint, p, textureLoad(input_tint, p, 0));
        }
        return;
    }
    let c = textureLoad(input, p, 0);
    var t = vec4<f32>(0.0);
    if (tinted) {
        t = textureLoad(input_tint, p, 0);
    }
    let g = textureLoad(guide, p, 0);
    if (g.z <= 0.0) {
        store_pair(p, c, t);
        return;
    }
    var v = vec2<f32>(0.0);
    var v_w = 0.0;
    // (the fewest of those around whose sun has noise: a pixel in the light
    // beside a narrow shadow met none of it)
    var passes = 4.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y);
            if (inside(q)) {
                let k = select(0.5, 1.0, x == 0) * select(0.5, 1.0, y == 0);
                let vq = textureLoad(input, q, 0).ba;
                v += abs(vq) * k;
                v_w += k;
                if (abs(vq.y) > VARIANCE_LEAST) {
                    passes = min(passes, passes_of(vq));
                }
            }
        }
    }
    // (this pass's step is 1, 2, 4 or 8)
    let within = params.size.z < exp2(passes) - 0.5;
    let noisy = v > vec2<f32>(noise_floor(), sun_floor(c.g)) * v_w & vec2<bool>(true, within);
    if (!any(noisy)) {
        store_pair(p, c, t);
        return;
    }
    let sigma = SIGMA_LUMA * sqrt(max(v / v_w, vec2<f32>(0.0))) + vec2<f32>(1e-4);
    let step = i32(params.size.z);
    let n = unpack_normal(g.xy);
    let own = place_of(p, n, g.z);

    var sum = vec2<f32>(0.0);
    var variance = vec2<f32>(0.0);
    var w_sum = vec2<f32>(0.0);
    var tint = vec3<f32>(0.0);
    // The share's of the others at its depth (`lone`): its sum, its
    // variance's sums own by other and other by other, their weight; and
    // its tint's.
    var other = vec4<f32>(0.0);
    var tint_other = vec3<f32>(0.0);
    var friends = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y) * step;
            if (!inside(q)) {
                continue;
            }
            let cq = textureLoad(input, q, 0);
            let gq = textureLoad(guide, q, 0);
            let pixels = length(vec2<f32>(f32(x), f32(y))) * f32(step);
            let k = select(0.5, 1.0, x == 0) * select(0.5, 1.0, y == 0);
            let stops = k * geometry_stops(own, q, gq, pixels);
            let like = exp(-abs(cq.rg - c.rg) / sigma);
            let w = stops.x * like;
            let w_o = stops.y * like.x;
            let noise = abs(cq.ba);
            sum += cq.rg * w;
            variance += noise * w * w;
            w_sum += w;
            other += vec4<f32>(cq.r, noise.x * w.x, noise.x * w_o, 1.0) * w_o;
            // the colours are the share's own samples: its weights are theirs
            if (tinted && noisy.x) {
                let tq = textureLoad(input_tint, q, 0).rgb;
                tint += tq * w.x;
                tint_other += tq * w_o;
            }
            if (x != 0 || y != 0) {
                friends += stops.x;
            }
        }
    }
    // (the share's alone: the sun's shadow keeps to its surface, `lone`)
    let lack = lone(friends, t.a);
    let safe = max(w_sum + vec2<f32>(lack * other.w, 0.0), vec2<f32>(1e-6));
    let filtered = vec2<bool>(noisy.x && safe.x > 1e-6, noisy.y && safe.y > 1e-6);
    let value = sum + vec2<f32>(lack * other.x, 0.0);
    let spread = variance + vec2<f32>(lack * (2.0 * other.y + lack * other.z), 0.0);
    store_pair(
        p,
        vec4<f32>(select(c.rg, value / safe, filtered), pack_variances(select(abs(c.ba), spread / (safe * safe), filtered), passes)),
        vec4<f32>(select(t.rgb, (tint + lack * tint_other) / safe.x, filtered.x), t.a),
    );
}

// rt_gi.wgsl's, which say why: both shaders hold the same (rt_shadows.rs
// `the_shares_lack_the_same_rays_in_both_shaders`).
const SHARE_SURE: f32 = 0.015;
const SHARE_LEAST: f32 = 0.002;
fn share_lack(m: vec2<f32>, n: vec2<f32>) -> vec2<f32> {
    let likely = (m * n + vec2<f32>(0.5)) / (n + vec2<f32>(1.0));
    let allowed = SHARE_SURE * (likely + vec2<f32>(SHARE_LEAST));
    let wanted = likely * (vec2<f32>(1.0) - likely) / (allowed * allowed);
    return clamp(wanted / max(n, vec2<f32>(1e-3)) - vec2<f32>(1.0), vec2<f32>(0.0), vec2<f32>(1.0)) * step(vec2<f32>(0.5), n);
}

// How many standard deviations apart two shares may be and still be pooled
// (`alike`), and the most rays a pooled share is counted for (a 16-bit
// float holds 65,504).
const SHARE_APART: f32 = 1.5;
const SHARE_RAYS: f32 = 40000.0;

// How alike two shares are, each the means (`rg`) of its rays (`ba`): 1
// where the chance of one same share explains how far apart the means are,
// towards 0 past `SHARE_APART` standard deviations of it. That share is
// taken from both's rays together, as likely as they leave it
// (`share_lack`). A ray's worth of each mean is no difference: the one ray
// of a pixel just uncovered, passed or not, says nothing of where it is.
fn alike(a: vec4<f32>, b: vec4<f32>) -> vec2<f32> {
    let likely = (a.rg * a.ba + b.rg * b.ba + vec2<f32>(0.5)) / (a.ba + b.ba + vec2<f32>(1.0));
    let each = vec2<f32>(1.0) / max(a.ba, vec2<f32>(1e-3)) + vec2<f32>(1.0) / max(b.ba, vec2<f32>(1e-3));
    let apart = max(abs(a.rg - b.rg) - each, vec2<f32>(0.0));
    let variance = likely * (vec2<f32>(1.0) - likely) * each;
    return exp(-apart * apart / (2.0 * SHARE_APART * SHARE_APART * variance));
}

@compute @workgroup_size(8, 8)
fn cs_atrous_shares(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) tile: vec3<u32>) {
    let p = vec2<i32>(id.xy);
    if (!inside(p)) {
        return;
    }
    if (calm(vec2<i32>(tile.xy))) {
        if (params.mode.z < 0.5) {
            textureStore(output, p, textureLoad(input, p, 0));
        }
        return;
    }
    let c = textureLoad(input, p, 0);
    let g = textureLoad(guide, p, 0);
    let lack = share_lack(c.rg, c.ba);
    // enough rays of its own (the open ground, a share the probes gave):
    // nothing to pool, which is most of the image
    if (g.z <= 0.0 || all(lack <= vec2<f32>(0.0))) {
        textureStore(output, p, c);
        return;
    }
    let step = i32(params.size.z);
    let n = unpack_normal(g.xy);
    let own = place_of(p, n, g.z);
    // the rays that passed, the rays, and the rays by their weights squared
    // (the pixel's own weigh 1)
    var passed = c.rg * c.ba;
    var rays = c.ba;
    var squared = c.ba;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y) * step;
            if ((x == 0 && y == 0) || !inside(q)) {
                continue;
            }
            let pixels = length(vec2<f32>(f32(x), f32(y))) * f32(step);
            let k = select(0.5, 1.0, x == 0) * select(0.5, 1.0, y == 0);
            let near = k * geometry_weight(own, q, textureLoad(guide, q, 0), pixels);
            if (near <= 0.0) {
                continue;
            }
            let cq = textureLoad(input, q, 0);
            let w = lack * near * alike(c, cq);
            passed += cq.rg * cq.ba * w;
            rays += cq.ba * w;
            squared += cq.ba * w * w;
        }
    }
    // The rays the pooled share stands for, by its deviation: the weighted
    // rays' sum squared over the sum of the weights squared, were the
    // pixels' rays all their own. From the second pass on they are not:
    // pixels a step apart hold some of the same rays already, and the pass
    // brings `params.mode.y` of what the weights count.
    let pooled = rays * rays / max(squared, vec2<f32>(1e-6));
    let counted = min(c.ba + (pooled - c.ba) * params.mode.y, vec2<f32>(SHARE_RAYS));
    let filtered = lack > vec2<f32>(0.0);
    textureStore(output, p, vec4<f32>(
        select(c.rg, passed / max(rays, vec2<f32>(1e-6)), filtered),
        select(c.ba, counted, filtered),
    ));
}
