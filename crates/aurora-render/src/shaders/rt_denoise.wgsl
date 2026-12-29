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

// Default portable precision; `rt_shadows.rs::denoise_source(true)` switches
// these aliases to native `f16` (with `enable f16;`) when the device supports
// `wgpu::Features::SHADER_F16`. Depth, variance/moments, `dithered`, and
// `cs_atrous_shares` ray counts remain `f32` throughout.
alias h1 = f32;
alias h2 = vec2<f32>;
alias h3 = vec3<f32>;
alias h4 = vec4<f32>;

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

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var input: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var output: texture_storage_2d<rgba16float, write>;
// one per 8×8 tile, row by row: 1 when a pixel of it has variance (for
// `cs_atrous_shares`: when its shares have rays to pool, rt_gi.wgsl
// `sky_tiles`)
@group(0) @binding(4) var<storage, read_write> tiles: array<u32>;
// `cs_atrous_pair` alone: rgb the share by colour, read and written only
// with `params.mode.x`
@group(0) @binding(5) var input_tint: texture_2d<f32>;
@group(0) @binding(6) var output_tint: texture_storage_2d<rgba16float, write>;

var<workgroup> tile_noisy: atomic<u32>;

// Frames under which the variance comes from the neighbours.
const SHORT_HISTORY: f32 = 4.0;
// How many standard deviations apart two luminances may be and still be
// one surface's noise (SVGF's sigma_l), and how sharp the normals' stop is
// (its sigma_n).
const SIGMA_LUMA: f32 = 4.0;
const NORMAL_POWER: f32 = 64.0;
// The weight of its surface's pixels around under which a pixel of the
// indirect light is alone (`cs_atrous`: the eight around weigh 3 together,
// `variance_at`: 48), and takes the others' at its depth for what it lacks.
const ALONE: f32 = 1.0;

// Rounding the mean to half precision can push a calm tile above the
// noise floor when its square is subtracted from the second moment.
fn moment_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn luma(c: h3) -> h1 {
    return dot(c, h3(0.2126, 0.7152, 0.0722));
}

fn unpack_normal(e: h2) -> h3 {
    var n = h3(e, h1(1.0) - abs(e.x) - abs(e.y));
    if (n.z < h1(0.0)) {
        let s = select(h2(-1.0), h2(1.0), n.xy >= h2(0.0));
        n = h3((h2(1.0) - abs(n.yx)) * s, n.z);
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

// The edge stops between the pixel (normal `n`, distance `d`, slope `slope`)
// and one `pixels` away with guide `g`: x the normals', y the distance's.
fn geometry_stops(n: h3, d: f32, slope: f32, g: vec4<f32>, pixels: f32) -> h2 {
    if (g.z <= 0.0) {
        return h2(0.0);
    }
    // `NORMAL_POWER` is 64 (2^6): six squarings avoid `pow` SFU latency and
    // stay NaN-free in `f16` when the dot product clamps to zero.
    var w_n = max(dot(n, unpack_normal(h2(g.xy))), h1(0.0));
    w_n *= w_n;
    w_n *= w_n;
    w_n *= w_n;
    w_n *= w_n;
    w_n *= w_n;
    w_n *= w_n;
    let w_z = h1(exp(-abs(g.z - d) / (slope * pixels + 0.002 * d + 1e-3)));
    return h2(w_n, w_z);
}

fn geometry_weight(n: h3, d: f32, slope: f32, g: vec4<f32>, pixels: f32) -> h1 {
    let stops = geometry_stops(n, d, slope, g, pixels);
    return stops.x * stops.y;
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
fn alone(friends: h1) -> h1 {
    return clamp(h1(1.0) - friends / h1(ALONE), h1(0.0), h1(1.0));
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
    let mean = moment_luma(c.rgb);
    var variance = max(g.w - mean * mean, 0.0);
    if (c.a < SHORT_HISTORY) {
        // SVGF's spatial estimate: the moments of the neighbours on the
        // same surface, 7×7
        let n = unpack_normal(h2(g.xy));
        let slope = depth_slope(p, g.z);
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
                let stops = geometry_stops(n, g.z, slope, gq, length(vec2<f32>(f32(x), f32(y))));
                if (stops.y <= h1(0.0)) {
                    continue;
                }
                let w = vec2<f32>(h2(stops.x, h1(1.0) - stops.x) * stops.y);
                m1 += moment_luma(textureLoad(input, q, 0).rgb) * w;
                m2 += gq.w * w;
                w_sum += w;
            }
        }
        // (the pixel itself weighs 1)
        let mix_in = vec2<f32>(1.0, f32(alone(h1(w_sum.x - 1.0))));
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
    let n = unpack_normal(h2(g.xy));
    let slope = depth_slope(p, g.z);
    let l = f32(luma(h3(c.rgb)));

    // of its surface, and of the others at its depth (`alone`); the
    // variances' sums: own by own, own by other, other by other
    var sum = h3(0.0);
    var sum_other = h3(0.0);
    var w_sum = h2(0.0);
    var variance = vec3<f32>(0.0);
    var friends = h1(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y) * step;
            if (!inside(q)) {
                continue;
            }
            let cq = textureLoad(input, q, 0);
            let cq_rgb = h3(cq.rgb);
            let gq = textureLoad(guide, q, 0);
            let pixels = length(vec2<f32>(f32(x), f32(y))) * f32(step);
            let k = select(h1(0.5), h1(1.0), x == 0) * select(h1(0.5), h1(1.0), y == 0);
            let stops = geometry_stops(n, g.z, slope, gq, pixels);
            let w_luma = h1(exp(-abs(f32(luma(cq_rgb)) - l) / sigma));
            let w = k * stops.y * w_luma * h2(stops.x, h1(1.0) - stops.x);
            let w_f = vec2<f32>(w);
            sum += cq_rgb * w.x;
            sum_other += cq_rgb * w.y;
            variance += cq.a * vec3<f32>(w_f.x * w_f.x, w_f.x * w_f.y, w_f.y * w_f.y);
            w_sum += w;
            if (x != 0 || y != 0) {
                friends += k * stops.x * stops.y;
            }
        }
    }
    let lack = alone(friends);
    let lack_f = f32(lack);
    let weight = f32(w_sum.x) + lack_f * f32(w_sum.y);
    if (weight <= 1e-6) {
        textureStore(output, p, c);
        return;
    }
    var value = vec3<f32>(sum + sum_other * lack) / weight;
    if (params.mode.y > 0.5) {
        value = dithered(value, vec2<u32>(id.xy), u32(params.mode.y));
    }
    let spread = variance.x + 2.0 * lack_f * variance.y + lack_f * lack_f * variance.z;
    textureStore(output, p, vec4<f32>(value, spread / (weight * weight)));
}

// The share's variance (x) and the sun's (y) at pixel `p`, written with
// their values to `output`.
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
    if (min(c.a, select(sun_frames, SHORT_HISTORY, sharp)) < SHORT_HISTORY) {
        let n = unpack_normal(h2(g.xy));
        let slope = depth_slope(p, g.z);
        var m1 = vec2<f32>(0.0);
        var m2 = 0.0;
        var w_sum = 0.0;
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                let q = p + vec2<i32>(x, y);
                if (!inside(q)) {
                    continue;
                }
                let gq = textureLoad(guide, q, 0);
                let w = f32(geometry_weight(n, g.z, slope, gq, length(vec2<f32>(f32(x), f32(y)))));
                if (w <= 0.0) {
                    continue;
                }
                m1 += textureLoad(input, q, 0).rg * w;
                m2 += gq.w * w;
                w_sum += w;
            }
        }
        if (w_sum > 0.0) {
            m1 /= w_sum;
            m2 /= w_sum;
            if (c.a < SHORT_HISTORY) {
                variance.x = max(m2 - m1.x * m1.x, 0.0) * SHORT_HISTORY / max(c.a, 1.0);
            }
            if (!sharp && sun_frames < SHORT_HISTORY) {
                variance.y = max(variance.y, m1.y * (1.0 - m1.y)) * SHORT_HISTORY / max(sun_frames, 1.0);
            }
        }
    }
    textureStore(output, p, vec4<f32>(c.rg, variance));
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
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y);
            if (inside(q)) {
                let k = select(0.5, 1.0, x == 0) * select(0.5, 1.0, y == 0);
                v += textureLoad(input, q, 0).ba * k;
                v_w += k;
            }
        }
    }
    let noisy = v > vec2<f32>(noise_floor(), sun_floor(c.g)) * v_w;
    if (!any(noisy)) {
        store_pair(p, c, t);
        return;
    }
    let sigma = SIGMA_LUMA * sqrt(max(v / v_w, vec2<f32>(0.0))) + vec2<f32>(1e-4);
    let step = i32(params.size.z);
    let n = unpack_normal(h2(g.xy));
    let slope = depth_slope(p, g.z);

    var sum = h2(0.0);
    var variance = vec2<f32>(0.0);
    var w_sum = h2(0.0);
    var tint = h3(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y) * step;
            if (!inside(q)) {
                continue;
            }
            let cq = textureLoad(input, q, 0);
            let gq = textureLoad(guide, q, 0);
            let pixels = length(vec2<f32>(f32(x), f32(y))) * f32(step);
            let k = select(h1(0.5), h1(1.0), x == 0) * select(h1(0.5), h1(1.0), y == 0);
            let w_val = h2(exp(-abs(cq.rg - c.rg) / sigma));
            let w = k * geometry_weight(n, g.z, slope, gq, pixels) * w_val;
            let w_f = vec2<f32>(w);
            sum += h2(cq.rg) * w;
            variance += cq.ba * w_f * w_f;
            w_sum += w;
            // the colours are the share's own samples: its weights are theirs
            if (tinted && noisy.x) {
                tint += h3(textureLoad(input_tint, q, 0).rgb) * w.x;
            }
        }
    }
    let w_sum_f = vec2<f32>(w_sum);
    let filtered = vec2<bool>(noisy.x && w_sum_f.x > 1e-6, noisy.y && w_sum_f.y > 1e-6);
    let safe = max(w_sum_f, vec2<f32>(1e-6));
    store_pair(
        p,
        vec4<f32>(select(c.rg, vec2<f32>(sum) / safe, filtered), select(c.ba, variance / (safe * safe), filtered)),
        vec4<f32>(select(t.rgb, vec3<f32>(tint) / safe.x, filtered.x), t.a),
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
    let n = unpack_normal(h2(g.xy));
    let slope = depth_slope(p, g.z);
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
            let near = k * f32(geometry_weight(n, g.z, slope, textureLoad(guide, q, 0), pixels));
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
