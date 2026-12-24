// Discover's planet (planet.rs): the grid drawn as a holographic globe, an
// analytic sphere seen in an orthographic view, in a sky of its own that
// fills the whole window: layered stars, slow aurora veils and nebulae.
//
// Ported from MCD Next (the planet view of MCDUnreal/Source/MCDNext/
// MCDPlanet.cpp, the author's own logic, no Unreal Engine code) and from the
// author's GLSL planet shader and mockup given for Aurora (2026-12-03),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later. See NOTICE.md.
//
// The map is equirectangular (u: longitude from -180 to 180, v: latitude from
// 90 north to 90 south) and made on the CPU from the grid:
//   r  surface detail (value noise)
//   g  signed distance to the coast, 0.5 at the coast, higher inland
//   b  activity (people at the guide's places, 0..1)
//   a  unused
// Everything is sampled at level 0 (no implicit derivatives: the longitude
// wraps), and every line and dot is antialiased with the size of a pixel on
// the sphere, worked out from the view. The little lights on the land and the
// grid are decoration, far smaller than the places' markers drawn over it.

const PI: f32 = 3.14159265358979;
const TAU: f32 = 6.28318530717959;

struct View {
    // longitude in the middle (radians), tilt to the north (radians),
    // radius in pixels, time in seconds
    a: vec4<f32>,
    // target width, height, heatmap on (0 / 1), glow
    b: vec4<f32>,
    // globe centre x, y in pixels, map width, map height
    c: vec4<f32>,
    // motion (1, 0 for reduced motion), pixels per point, sky on (0 / 1), 0
    d: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var map: texture_2d<f32>;
@group(0) @binding(2) var map_sampler: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VOut;
    o.ndc = p * 2.0 - 1.0;
    o.pos = vec4<f32>(o.ndc, 0.0, 1.0);
    return o;
}

// The mockup's palette.
const SPACE = vec3<f32>(0.027, 0.043, 0.094);
const OCEAN_DARK = vec3<f32>(0.022, 0.03, 0.085);
const OCEAN_LIGHT = vec3<f32>(0.063, 0.082, 0.184);
const LAND_DARK = vec3<f32>(0.19, 0.12, 0.40);
const LAND_LIGHT = vec3<f32>(0.52, 0.34, 0.92);
const VIOLET = vec3<f32>(0.58, 0.38, 1.0);
const MAGENTA = vec3<f32>(0.894, 0.353, 1.0);
const CYAN = vec3<f32>(0.435, 0.906, 1.0);
const BLUE = vec3<f32>(0.337, 0.549, 1.0);
const TEAL = vec3<f32>(0.25, 0.85, 0.78);
const GREEN = vec3<f32>(0.35, 0.95, 0.55);

fn hash2(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<f32>(1.0, 0.0));
    let c = hash2(i + vec2<f32>(0.0, 1.0));
    let d = hash2(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 4; i++) {
        v += vnoise(q) * amp;
        q = q * 2.03 + vec2<f32>(1.7, 9.2);
        amp *= 0.5;
    }
    return v;
}

// The activity gradient: violet, magenta, orange, warm yellow.
fn activity_color(v: f32) -> vec3<f32> {
    let orange = vec3<f32>(1.0, 0.682, 0.349);
    let yellow = vec3<f32>(1.0, 0.906, 0.639);
    if v < 0.35 {
        return mix(VIOLET, MAGENTA, v / 0.35);
    }
    if v < 0.75 {
        return mix(MAGENTA, orange, (v - 0.35) / 0.4);
    }
    return mix(orange, yellow, (v - 0.75) / 0.25);
}

// A thin line at `d` = 0, `w` wide (in the same units as `d`).
fn line(d: f32, w: f32) -> f32 {
    return 1.0 - smoothstep(0.0, w, abs(d));
}

// One layer of stars: cells of `size` pixels, one star at most in each.
fn star_layer(p: vec2<f32>, size: f32, seed: f32, density: f32, t: f32, scale: f32) -> vec3<f32> {
    let cell = floor(p / size);
    let h = hash2(cell + seed);
    if h < 1.0 - density {
        return vec3<f32>(0.0);
    }
    let at = (cell + vec2<f32>(hash2(cell + 3.1 + seed), hash2(cell + 7.7 + seed))) * size;
    let d = length(p - at) / scale;
    let k = (h - (1.0 - density)) / density;
    let big = 0.6 + 1.6 * k * k;
    // slow, out of step with its neighbours
    let twinkle = 0.55 + 0.45 * sin(t * (0.35 + h * 0.9) + h * 60.0);
    let core = 1.0 - smoothstep(0.0, big, d);
    let halo = exp(-d / (big * 2.5)) * 0.25 * k;
    let tint = mix(vec3<f32>(0.75, 0.82, 1.0), mix(CYAN, MAGENTA, hash2(cell + 1.3)), 0.35 * k);
    return tint * (core + halo) * (0.35 + 0.65 * k) * twinkle;
}

// The sky behind everything: deep space, nebulae, aurora veils and stars.
fn sky(px: vec2<f32>, t: f32, motion: f32, scale: f32, lon0: f32) -> vec3<f32> {
    let size = view.b.xy;
    let uv = px / size;
    var col = SPACE * (0.85 + 0.25 * (1.0 - uv.y));
    // nebulae: soft violet and blue clouds, drifting very slowly
    let n = fbm(uv * vec2<f32>(3.0, 2.2) + vec2<f32>(t * 0.004, 0.0) * motion);
    let n2 = fbm(uv * vec2<f32>(5.0, 3.5) - vec2<f32>(t * 0.006, t * 0.002) * motion + 4.0);
    col += VIOLET * smoothstep(0.4, 0.85, n) * 0.12;
    col += BLUE * smoothstep(0.45, 0.9, n2) * 0.09;
    col += MAGENTA * smoothstep(0.6, 0.95, n * n2 * 1.8) * 0.06;
    // aurora: three veils hanging from the top, rippling slowly
    for (var k = 0; k < 3; k++) {
        let fk = f32(k);
        let x = uv.x * (2.2 + fk * 0.7) + fk * 1.9;
        let wave = sin(x * 2.1 + t * (0.05 + fk * 0.02) * motion) * 0.05
            + sin(x * 5.3 - t * (0.08 + fk * 0.015) * motion + fk) * 0.025;
        let base = 0.16 + fk * 0.09 + wave;
        let band = exp(-pow((uv.y - base) / (0.07 + fk * 0.02), 2.0));
        // rays rising from the veil
        let rays = 0.55 + 0.45 * vnoise(vec2<f32>(x * 18.0, t * 0.05 * motion + fk * 3.0));
        let fade = (1.0 - smoothstep(base - 0.02, base + 0.18, uv.y)) * smoothstep(-0.02, 0.08, uv.y);
        var tint = mix(TEAL, VIOLET, fk * 0.5);
        if k == 1 {
            tint = mix(GREEN, TEAL, 0.5);
        }
        col += tint * band * rays * fade * (0.16 - fk * 0.035);
    }
    // stars in three depths, the near ones moving a little with the globe
    let far = star_layer(px + vec2<f32>(lon0 * 6.0, 0.0) * scale, 19.0 * scale, 0.0, 0.10, t * motion, scale);
    let mid = star_layer(px + vec2<f32>(lon0 * 14.0, 0.0) * scale, 37.0 * scale, 11.0, 0.18, t * motion, scale);
    let near = star_layer(px + vec2<f32>(lon0 * 30.0, 0.0) * scale, 83.0 * scale, 23.0, 0.25, t * motion, scale);
    col += far * 0.7 + mid * 1.0 + near * 1.3;
    return col;
}

@fragment
fn fs_planet(in: VOut) -> @location(0) vec4<f32> {
    let size = view.b.xy;
    let px = vec2<f32>((in.ndc.x * 0.5 + 0.5) * size.x, (0.5 - in.ndc.y * 0.5) * size.y);
    let radius = max(view.a.z, 1.0);
    let t = view.a.w;
    let motion = view.d.x;
    let scale = max(view.d.y, 0.5);
    let q = (px - view.c.xy) / radius;
    let x = q.x;
    let y = -q.y;
    let rr = x * x + y * y;
    let r = sqrt(rr);
    let one_px = 1.0 / radius;

    var back = SPACE;
    if view.d.z > 0.5 {
        back = sky(px, t, motion, scale, view.a.x);
    }
    // a faint violet haze about the planet
    back += VIOLET * 0.06 * exp(-max(r - 1.0, 0.0) * 1.4);
    // the atmosphere: layers of light from cyan through blue to violet,
    // brighter where the sun grazes the rim
    let outside = max(r - 1.0, 0.0);
    let angle = atan2(y, x);
    let sun_side = 0.5 + 0.5 * cos(angle - 2.3);
    let rim_color = mix(VIOLET, mix(BLUE, CYAN, sun_side), sun_side);
    var halo = exp(-outside * 40.0) * 0.95 + exp(-outside * 12.0) * 0.4 + exp(-outside * 4.0) * 0.16;
    // a few intense glints along the rim
    let glint = pow(max(cos(angle - 2.25), 0.0), 40.0) * 1.4 + pow(max(cos(angle + 0.55), 0.0), 60.0) * 0.8;
    halo += glint * exp(-outside * 30.0);
    back += rim_color * halo * view.b.w * step(1.0, r);
    if r > 1.0 + one_px {
        return vec4<f32>(back, 1.0);
    }

    // the sphere: the point under the pixel, turned back to the globe
    let z = sqrt(max(1.0 - rr, 0.0));
    let tilt = view.a.y;
    let ct = cos(tilt);
    let st = sin(tilt);
    let py = ct * y + st * z;
    let pz = -st * y + ct * z;
    let lat = asin(clamp(py, -1.0, 1.0));
    var lon = atan2(x, pz) + view.a.x;
    lon = lon - TAU * floor((lon + PI) / TAU);
    let uv = vec2<f32>(lon / TAU + 0.5, 0.5 - lat / PI);
    let m = textureSampleLevel(map, map_sampler, uv, 0.0);
    // the size of a pixel on the map, in texels of latitude
    let texel = view.c.w / PI * one_px / max(z, 0.08);

    // the light from the upper left, in front
    let n = vec3<f32>(x, y, z);
    let light = normalize(vec3<f32>(-0.55, 0.62, 0.56));
    let diffuse = max(dot(n, light), 0.0);
    let lighting = 0.45 + diffuse * 0.75;

    // land: the coast where the signed distance crosses 0.5, made ragged
    // at three scales (bays, headlands, islets off the shore)
    let lat_d = lat * 180.0 / PI;
    let lon_d = lon * 180.0 / PI;
    let cos_l = max(cos(lat), 0.15);
    let geo = vec2<f32>(lon_d * cos_l, lat_d);
    let warp = fbm(geo * 0.12 + 11.0);
    let rag = fbm(geo * 0.45 + vec2<f32>(warp * 3.0, 0.0));
    let fine = textureSampleLevel(map, map_sampler, uv * vec2<f32>(5.0, 5.0), 0.0).r;
    let sd = (m.g - 0.5) * 64.0 + (warp - 0.5) * 12.0 + (rag - 0.5) * 7.0 + (fine - 0.5) * 2.0;
    let land = smoothstep(-texel, texel, sd);
    let ocean = mix(OCEAN_DARK, OCEAN_LIGHT, diffuse * 0.8 + 0.1 * fine);
    // the ground itself stays dark: a night side seen from orbit
    let ground = mix(vec3<f32>(0.035, 0.032, 0.09), vec3<f32>(0.085, 0.065, 0.17), clamp(0.5 * m.r + 0.5 * diffuse, 0.0, 1.0));
    var color = mix(ocean, ground, land);
    // the shore: a faint line, brighter in places, never a glowing rim
    let shore = line(sd, texel * 1.4) * (0.25 + 0.75 * smoothstep(0.35, 0.8, vnoise(geo * 0.9)));
    color += mix(BLUE, CYAN, diffuse) * shore * 0.35;
    color *= lighting;

    // the grid as dots: along the parallels every 10 degrees and the
    // meridians every 15, a dot every 2.5 degrees, each its own brightness
    let lat_deg = lat * 180.0 / PI;
    let lon_deg = lon * 180.0 / PI;
    let cos_lat = max(cos(lat), 0.15);
    let deg_px = one_px * 180.0 / PI / max(z, 0.1);
    let dot_r = deg_px * 1.1 * scale;
    // distance (in degrees of the sphere) to the nearest dot of each family
    let on_par = vec2<f32>(lat_deg - round(lat_deg / 10.0) * 10.0, (lon_deg - round(lon_deg / 2.5) * 2.5) * cos_lat);
    let on_mer = vec2<f32>((lon_deg - round(lon_deg / 15.0) * 15.0) * cos_lat, lat_deg - round(lat_deg / 2.5) * 2.5);
    let dp = length(on_par);
    let dm = length(on_mer);
    let cell_id = vec2<f32>(round(lon_deg / 2.5), round(lat_deg / 2.5));
    let dot_h = hash2(cell_id + 5.0);
    let dot_twinkle = 0.7 + 0.3 * sin(t * motion * (0.4 + dot_h) + dot_h * 30.0);
    let grid_dot = max(1.0 - smoothstep(0.0, dot_r, dp), 1.0 - smoothstep(0.0, dot_r, dm));
    let grid_tint = mix(BLUE, CYAN, dot_h);
    color += grid_tint * grid_dot * (0.25 + 0.5 * dot_h) * dot_twinkle * (1.0 - land * 0.4) * (0.4 + 0.6 * z);

    // the lights of the land, as cities at night: clusters of fine points
    // whose density follows a slow noise and, where people are, the
    // activity; faint filaments between them. The activity only tints and
    // thickens them: no round blot of its own.
    let heat_v = clamp(m.b, 0.0, 1.0) * view.b.z;
    let inland_mask = smoothstep(0.0, 2.5, sd) * land;
    let cluster = smoothstep(0.38, 0.78, fbm(geo * 0.32 + 3.0));
    let busy = heat_v * (0.55 + 0.9 * rag);
    let density = clamp(cluster * 0.75 + busy * 0.9, 0.0, 1.0) * inland_mask;
    var lights = 0.0;
    var warmth = 0.0;
    for (var k = 0; k < 3; k++) {
        let cell_size = select(select(0.55, 0.28, k == 1), 0.14, k == 2);
        let cell = floor(geo / cell_size) + f32(k) * 101.0;
        let h = hash2(cell);
        if h < density * (0.55 + 0.25 * f32(k)) {
            let at = (floor(geo / cell_size) + vec2<f32>(hash2(cell + 2.0), hash2(cell + 9.0))) * cell_size;
            let d_px = length(geo - at) / deg_px;
            let size = (0.55 + 0.9 * hash2(cell + 4.0)) * scale * select(1.0, 0.7, k == 2);
            let glow = 1.0 - smoothstep(0.0, size, d_px);
            let twinkle = 0.75 + 0.25 * sin(t * motion * (0.25 + h * 0.8) + h * 70.0);
            let b = (0.35 + 0.65 * hash2(cell + 6.0)) * twinkle * (1.0 - 0.25 * f32(k));
            lights += glow * b;
            warmth += glow * b * hash2(cell + 8.0);
        }
    }
    // the threads between the lights: thin ridges of a noise, where it is busy
    let ridge = 1.0 - abs(vnoise(geo * 1.6 + 5.0) * 2.0 - 1.0);
    let threads = pow(ridge, 22.0) * density * 0.5;
    let base_light = mix(vec3<f32>(1.0, 0.86, 0.62), CYAN, clamp(1.0 - warmth / max(lights, 0.001), 0.0, 1.0) * 0.6);
    let lit = mix(base_light, activity_color(heat_v), heat_v * 0.75);
    color += lit * (lights * 1.6 + threads);
    // a breath of colour over the busiest land, broken up by the noise
    let breathing = 0.94 + 0.06 * sin(t * 1.5 * motion);
    color += activity_color(heat_v) * pow(heat_v, 1.5) * (0.5 + 0.8 * rag) * inland_mask * breathing * 0.22;

    // the atmosphere inside the rim, in layers
    let edge_light = 1.0 - z;
    color += mix(VIOLET, CYAN, diffuse) * pow(edge_light, 3.0) * view.b.w * 0.6;
    color += BLUE * pow(edge_light, 7.0) * view.b.w * 0.9;
    color += CYAN * pow(edge_light, 14.0) * view.b.w * sun_side * 0.9;

    // a soft edge, one pixel wide
    let edge = 1.0 - smoothstep(1.0 - one_px, 1.0 + one_px, r);
    return vec4<f32>(mix(back, color, edge), 1.0);
}
