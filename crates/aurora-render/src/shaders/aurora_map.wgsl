// Aurora Weather: the northern lights' sky map (aurora_map.rs).
//
// Three passes a frame while they show. The curtains are kept as seen from
// above, around the viewer: columns are azimuths from north, clockwise, rows
// the logarithm of the distance. A view at elevation e meets height h at the
// distance h / tan(e), in its own column: the whole layer is the same
// stretch of rows for every direction, walked a row a step. A row holds the
// mean of its places (`cs_light`), so that no sheet is stepped over.
//
// 1. `cs_field`, at a smaller size: how far across each sheet is and how fast
//    that changes (the folds and the domain warp stretch it), and what
//    changes slowly: the warp along, the lower edge, how diffuse and how
//    rayed the display is.
// 2. `cs_light`: the light standing at each place, in three layers: the rays,
//    the sheets without them, and the wide haze around them.
// 3. `cs_sky`: each direction of the upper sky, walked up the layer. The rays
//    hold near the lower edge, the sheets rise over them, and the haze
//    fills the sky highest of all. Rows are elevations, `(pi / 2) * v * v`:
//    more of them near the horizon, where the curtains are flattened.
//
// Every map has one more column on each side, so that a clamping sampler
// wraps (env.wgsl `aurora_sky` samples the sky map with one).

struct AuroraU {
    // brightness (0.08..1), heading (rad), foot height (0..1), colours
    look: vec4<f32>,
    // distance of the main curtain toward the heading, its swing, the span
    // along its side (squared), storm (pink fringe)
    geom: vec4<f32>,
    // time (s), places a row of the light averages, the rows drawn this frame: their parity, 1 for
    // all of them (aurora_map.rs `rows`)
    step: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: AuroraU;
@group(0) @binding(1) var lin: sampler;
@group(0) @binding(2) var across_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var slope_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var slow_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var across_in: texture_2d<f32>;
@group(0) @binding(6) var slope_in: texture_2d<f32>;
@group(0) @binding(7) var slow_in: texture_2d<f32>;
@group(0) @binding(8) var light_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var light_in: texture_2d<f32>;
@group(0) @binding(10) var sky_out: texture_storage_2d<rgba16float, write>;

const PI: f32 = 3.14159265;
// The distances kept (heights of the lower edge).
const R_NEAR: f32 = 0.008;
const R_FAR: f32 = 45.0;
// The layer walked, the curtains' lower edge being about 1 (100 km).
const H_LOW: f32 = 0.82;
const H_HIGH: f32 = 5.0;
// The map's brightness.
const GAIN: f32 = 2.1;

// The row a thread draws: every row, or every other one.
fn row_of(y: u32) -> u32 {
    return select(y * 2u + u32(u.step.z), y, u.step.w > 0.5);
}

fn pcg3(v_in: vec3<u32>) -> vec3<u32> {
    var v = v_in * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

fn grad(i: vec3<f32>) -> vec3<f32> {
    let h = pcg3(vec3<u32>(vec3<i32>(i) + vec3<i32>(65536)));
    return normalize(vec3<f32>(h & vec3<u32>(0xffffu)) / 32767.5 - 1.0 + vec3<f32>(1e-4));
}

fn corner(i: vec3<f32>, f: vec3<f32>, o: vec3<f32>) -> f32 {
    return dot(grad(i + o), f - o);
}

// Gradient noise in 0..1, quintic fade.
fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let x00 = mix(corner(i, f, vec3<f32>(0.0, 0.0, 0.0)), corner(i, f, vec3<f32>(1.0, 0.0, 0.0)), w.x);
    let x10 = mix(corner(i, f, vec3<f32>(0.0, 1.0, 0.0)), corner(i, f, vec3<f32>(1.0, 1.0, 0.0)), w.x);
    let x01 = mix(corner(i, f, vec3<f32>(0.0, 0.0, 1.0)), corner(i, f, vec3<f32>(1.0, 0.0, 1.0)), w.x);
    let x11 = mix(corner(i, f, vec3<f32>(0.0, 1.0, 1.0)), corner(i, f, vec3<f32>(1.0, 1.0, 1.0)), w.x);
    return clamp(0.5 + 0.75 * mix(mix(x00, x10, w.y), mix(x01, x11, w.y), w.z), 0.0, 1.0);
}

// The azimuth of a column of a map `width` wide (its pads included).
fn azimuth(x: u32, width: u32) -> f32 {
    return (f32(x) - 0.5) / f32(width - 2u) * 2.0 * PI;
}

fn radius(v: f32) -> f32 {
    return R_NEAR * pow(R_FAR / R_NEAR, v);
}

// A place as (along the heading's side, toward it), in swings from the main
// curtain.
fn place(az: f32, r: f32) -> vec2<f32> {
    let a = az - u.look.y;
    return vec2<f32>(sin(a) * r, cos(a) * r - u.geom.x) / u.geom.y;
}

fn warped(q: vec2<f32>) -> vec2<f32> {
    let t = u.step.x;
    let wq = q * vec2<f32>(0.3, 0.8);
    let w = vec2<f32>(
        noise3(vec3<f32>(wq, t * 0.011)),
        noise3(vec3<f32>(wq + vec2<f32>(5.2, 1.3), t * 0.011 + 7.0)),
    ) - 0.5;
    return w * vec2<f32>(2.4, 1.0) * (0.5 + clamp(u.look.x, 0.0, 1.0));
}

// A sheet's line: broad folds and smaller kinks, drifting.
fn fold(x: f32, k: f32) -> f32 {
    let t = u.step.x;
    return (noise3(vec3<f32>(x * 0.3 + k * 13.1, k * 3.7, t * 0.02)) - 0.5) * 2.2
        + (noise3(vec3<f32>(x * 1.3 + k * 7.3, 9.0 + k, t * 0.05)) - 0.5) * 0.5;
}

// How far across each sheet a place is, in swings.
fn across(q: vec2<f32>) -> vec4<f32> {
    let offsets = vec4<f32>(0.0, 1.4, -1.0, 2.6);
    let qw = q + warped(q);
    return qw.y - offsets - vec4<f32>(fold(qw.x, 0.0), fold(qw.x, 1.0), fold(qw.x, 2.0), fold(qw.x, 3.0));
}

@compute @workgroup_size(8, 8)
fn cs_field(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(across_out);
    let y = row_of(id.y);
    if (id.x >= size.x || y >= size.y) { return; }
    let at = vec2<u32>(id.x, y);
    let r = radius((f32(y) + 0.5) / f32(size.y));
    let q = place(azimuth(id.x, size.x), r);
    let t = u.step.x;
    let e = 0.02;
    let a = across(q);
    let ax = (across(q + vec2<f32>(e, 0.0)) - a) / e;
    let ay = (across(q + vec2<f32>(0.0, e)) - a) / e;
    let w = warped(q);
    let x = q.x + w.x;
    textureStore(across_out, at, clamp(a, vec4<f32>(-8.0), vec4<f32>(8.0)));
    textureStore(slope_out, at, sqrt(ax * ax + ay * ay));
    textureStore(slow_out, at, vec4<f32>(
        w.x,
        // the lower edge rises and falls along the display
        1.0 + 0.22 * (noise3(vec3<f32>(x * 0.6, (q.y + w.y) * 0.4, t * 0.03)) - 0.5),
        // parts of it diffuse for a while
        smoothstep(0.35, 0.75, noise3(vec3<f32>(x * 0.13, 70.0, t * 0.012))),
        // and only active parts are rayed
        smoothstep(0.36, 0.66, noise3(vec3<f32>(x * 0.55, 90.0, t * 0.05))),
    ));
}

// The light at a place, `dl` of the distance's logarithm for itself.
fn light_at(az: f32, v: f32, dl: f32) -> vec4<f32> {
    let r = radius(v);
    let q = place(az, r);
    let t = u.step.x;
    let swing = u.geom.y;
    let field = vec2<f32>(textureDimensions(across_in));
    let uv = vec2<f32>((az / (2.0 * PI) * (field.x - 2.0) + 1.0) / field.x, v);
    let a = textureSampleLevel(across_in, lin, uv, 0.0);
    let slope = textureSampleLevel(slope_in, lin, uv, 0.0);
    let slow = textureSampleLevel(slow_in, lin, uv, 0.0);
    let x = q.x + slow.x;
    let diffuse = slow.z;
    // so far along the heading's side
    let side = q.x * swing;
    // (and gone before the farthest kept: no edge there)
    let span = exp(-side * side / u.geom.z) * (1.0 - smoothstep(0.6 * R_FAR, 0.95 * R_FAR, r));
    if (span < 1e-3) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    // no thinner than its part of a step at this distance
    let thinnest = 1.1 * r * dl;
    // how far along the sheets one such step goes: the rays and the pulses
    // it would jump over (a woven pattern) melt into their mean
    let dv = 0.5 * dl / log(R_FAR / R_NEAR);
    let ahead = textureSampleLevel(slow_in, lin, uv + vec2<f32>(0.0, dv), 0.0).x;
    let behind = textureSampleLevel(slow_in, lin, uv - vec2<f32>(0.0, dv), 0.0).x;
    let jump = abs(q.x * dl + ahead - behind);
    let coarse_kept = 1.0 - smoothstep(0.15, 0.5, jump * 7.0);
    let fine_kept = 1.0 - smoothstep(0.15, 0.5, jump * 15.0);
    var brights = array<f32, 4>(1.0, 0.6, 0.4, 0.4);
    var rayed = 0.0;
    var sheets = 0.0;
    var haze = 0.0;
    for (var k = 0; k < 4; k++) {
        let fk = f32(k);
        let d = abs(a[k]) * swing / max(slope[k], 0.6);
        // the haze: wide, a part of the sky around the sheet
        haze += brights[k] * exp(-d * d / 0.6);
        if (d > 1.6) { continue; }
        // it comes and goes along its line, and pulses run along it
        let there = smoothstep(0.36, 0.66, noise3(vec3<f32>(x * 0.32 + fk * 17.0, 30.0 + fk, t * 0.02)) + 0.1 * brights[k]);
        let pulse = there * (0.3 + 1.0 * noise3(vec3<f32>(x * 0.7 + fk * 3.0, 2.0 + fk, t * 0.2 - x * 0.04)));
        // (a wider sheet is as bright in all: dimmer where it is crossed)
        let core = mix(0.05, 0.22, diffuse * diffuse);
        let width = sqrt(core * core + thinnest * thinnest);
        let body = exp(-d * d / (width * width)) * (0.05 / width) * mix(1.0, 2.2, diffuse);
        let soft_w = 0.15 + core;
        let soft = exp(-d * d / (soft_w * soft_w)) * 0.07;
        let flat = brights[k] * pulse * span;
        sheets += flat * (0.4 * body + soft);
        if (d > 3.0 * width) { continue; }
        // rays: streaks up the curtain, coarse and fine, flickering
        let coarse = mix(0.52, noise3(vec3<f32>(x * 7.0 + fk * 5.0, fk, t * 0.25)), coarse_kept);
        let fine = mix(0.5, noise3(vec3<f32>(x * 15.0 + fk * 2.0, 40.0 + fk, t * 0.7)), fine_kept);
        let streaks = 0.1 + 3.0 * coarse * coarse * (0.3 + 1.2 * fine);
        let rays = mix(1.0, streaks, slow.w * (1.0 - 0.8 * diffuse));
        let flicker = 1.0 + u.look.x * 0.3 * (noise3(vec3<f32>(x * 4.0, 60.0 + fk, t * 1.8)) - 0.5) * coarse_kept;
        rayed += flat * 1.3 * body * rays * flicker;
    }
    return vec4<f32>(rayed, sheets, haze * span, slow.y);
}

@compute @workgroup_size(8, 8)
fn cs_light(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(light_out);
    let y = row_of(id.y);
    if (id.x >= size.x || y >= size.y) { return; }
    let az = azimuth(id.x, size.x);
    // a row is one step of `cs_sky`: the mean of a few places along it, so
    // that what is finer than the step is kept in all and weaves no pattern
    let parts = i32(u.step.y);
    let dl = log(R_FAR / R_NEAR) / f32(size.y);
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < parts; i++) {
        let v = (f32(y) + (f32(i) + 0.5) / f32(parts)) / f32(size.y);
        sum += light_at(az, v, dl / f32(parts));
    }
    textureStore(light_out, vec2<u32>(id.x, y), sum / f32(parts));
}


// The light of a place (its three layers) at height `h`.
fn emission(h: f32, light: vec4<f32>) -> vec3<f32> {
    let x = h - light.a;
    let up = max(x, 0.0);
    // the lower edge, soft below, crisp for the rays
    let edge = smoothstep(-0.07, 0.05, x);
    let wide_edge = smoothstep(-0.16, 0.22, x);
    // each layer thins out into the sky, the wider the higher; none is cut
    let ceiling = 1.0 - smoothstep(2.4, 3.9, x);
    let rays = light.r * edge * exp(-up / 0.32);
    let sheets = light.g * wide_edge * exp(-up / 0.7);
    let haze = light.b * wide_edge * exp(-up / 1.1);
    // how far up the colour turns from the lower one to the upper one
    let turn = smoothstep(0.1, 1.2, x);
    let colours = i32(u.look.w + 0.5);
    // oxygen green 557.7 nm, paler above
    var low_c = vec3<f32>(0.10, 1.0, 0.30);
    var top_c = vec3<f32>(0.08, 0.62, 0.42);
    var fringe_c = vec3<f32>(0.9, 0.2, 0.55);
    if (colours == 1) {
        // sunlit nitrogen violet above
        top_c = vec3<f32>(0.50, 0.12, 1.0);
    } else if (colours == 2) {
        // oxygen red 630 nm
        top_c = vec3<f32>(1.0, 0.05, 0.12);
    } else if (colours == 3) {
        // the brand's: teal, violet, indigo (theme.rs Palette, linear)
        low_c = vec3<f32>(0.11, 0.83, 0.66);
        top_c = vec3<f32>(0.30, 0.10, 0.95);
        fringe_c = vec3<f32>(0.08, 0.06, 0.78);
    }
    let fx = x / 0.06;
    let fringe = exp(-fx * fx) * u.geom.w * 0.16 * light.r;
    return ((rays + sheets + 0.012 * haze) * mix(low_c, top_c, turn) + fringe * fringe_c) * ceiling;
}

@compute @workgroup_size(8, 8)
fn cs_sky(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(sky_out);
    let y = row_of(id.y);
    if (id.x >= size.x || y >= size.y) { return; }
    let row = (f32(y) + 0.5) / f32(size.y);
    let elev = 0.5 * PI * row * row;
    let col_u = (f32(id.x) + 0.5) / f32(size.x);
    // a step is a row of the light
    let range = log(R_FAR / R_NEAR);
    let dl = range / f32(textureDimensions(light_in).y);
    let steps = i32(ceil(log(H_HIGH / H_LOW) / dl));
    let foot = -log(tan(elev)) - log(R_NEAR);
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < steps; i++) {
        let l = log(H_LOW) + (f32(i) + 0.5) * dl;
        let v = (foot + l) / range;
        if (v > 1.0) { break; }
        // (nearer than the nearest kept: straight overhead)
        let light = textureSampleLevel(light_in, lin, vec2<f32>(col_u, max(v, 0.0)), 0.0);
        let h = exp(l);
        // the layer is crossed in h * dl of height
        sum += emission(h, light) * h * dl;
    }
    // seen through more of it the lower the view, to a limit
    let path = min(1.0 / max(sin(elev), 1e-3), 4.0);
    textureStore(sky_out, vec2<u32>(id.x, y), vec4<f32>(sum * path * GAIN, 1.0));
}
