// The pulses of the gifts (ui_pulse.rs): for each, a band of light goes
// down the resident's body, then spreads a few metres around their feet,
// its edge ragged like mist, uncovering the grid things rez in (object.wgsl).
// Drawn over the finished view from the scene's depth, under the interface.

struct Wave {
    // its colour at the resident, and the seconds since it left (none: < 0)
    first: vec4<f32>,
    // its colour far from them
    second: vec4<f32>,
}

struct Locals {
    // from the depth's clip space to the world
    to_world: mat4x4<f32>,
    // their feet, and how tall they are
    feet: vec4<f32>,
    // the surface's size, the strength, how far a pulse goes
    screen: vec4<f32>,
    waves: array<Wave, 4>,
}
@group(0) @binding(0) var<uniform> l: Locals;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// how long it takes down the body, then over the world
const DOWN: f32 = 0.95;
const OUT: f32 = 4.5;

// A surface of the view: where it is from their feet, its place in the
// world, its normal, and how much of the world a pixel covers there.
struct Spot {
    apart: vec3<f32>,
    p: vec3<f32>,
    n: vec3<f32>,
    fw: vec3<f32>,
}

// The grid the world rezzes in (`rez_lines` in object.wgsl): lines `step`
// metres apart, a pixel wide, none along the axis a surface is square to,
// gone where they get closer than a few pixels.
fn lines(s: Spot, step: f32) -> f32 {
    let fw = max(s.fw / step, vec3<f32>(1e-5));
    let q = abs(fract(s.p / step - 0.5) - 0.5);
    let on = vec3<f32>(1.0) - smoothstep(fw * 0.5, fw * 1.5, q);
    let along = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.75), vec3<f32>(0.95), abs(s.n));
    let dense = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.12), vec3<f32>(0.35), fw);
    let w = on * along * dense;
    return max(w.x, max(w.y, w.z));
}

// Horizontal lines `step` apart, a pixel wide (`rez_scan` in object.wgsl).
fn scan(s: Spot, step: f32) -> f32 {
    let fw = max(s.fw.z / step, 1e-5);
    let q = abs(fract(s.p.z / step - 0.5) - 0.5);
    return (1.0 - smoothstep(fw * 0.5, fw * 1.5, q)) * (1.0 - smoothstep(0.12, 0.35, fw));
}

// Whole numbers, so that every pixel rounds a corner of the noise alike.
fn lattice(p: vec3<i32>) -> f32 {
    let q = bitcast<vec3<u32>>(p) * vec3<u32>(1597334677u, 3812015801u, 2798796415u);
    let h = (q.x ^ q.y ^ q.z) * 1597334677u;
    return f32((h ^ (h >> 15u)) >> 8u) / 16777215.0;
}

fn noise(p: vec3<f32>) -> f32 {
    let i = vec3<i32>(floor(p));
    var f = fract(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let low = mix(
        mix(lattice(i), lattice(i + vec3<i32>(1, 0, 0)), f.x),
        mix(lattice(i + vec3<i32>(0, 1, 0)), lattice(i + vec3<i32>(1, 1, 0)), f.x),
        f.y,
    );
    let high = mix(
        mix(lattice(i + vec3<i32>(0, 0, 1)), lattice(i + vec3<i32>(1, 0, 1)), f.x),
        mix(lattice(i + vec3<i32>(0, 1, 1)), lattice(i + vec3<i32>(1, 1, 1)), f.x),
        f.y,
    );
    return mix(low, high, f.z);
}

// What makes a pulse uneven at a place of the world, drifting as it goes:
// how far its edge strays (about -0.5 to 0.5: wide bays, then small
// tongues), its wisps, and where the grid shows through.
struct Mist {
    wide: f32,
    fine: f32,
    wisps: f32,
    bare: f32,
}

fn mist(p: vec3<f32>, time: f32) -> Mist {
    let rise = vec3<f32>(0.11, -0.07, -0.22) * time;
    var m: Mist;
    let a = noise(p * 0.85 + rise);
    let b = noise(p * 2.1 - rise * 1.7 + 19.0);
    m.wide = a * 0.65 + b * 0.35 - 0.5;
    m.fine = noise(p * 5.3 + rise * 3.0 + 7.0) - 0.5;
    // thin veins where two bent noises cross their middle
    let bent = p + vec3<f32>(a, b, a + b - 1.0) * 0.9;
    let v = 1.0 - abs(noise(bent * 2.3 - rise * 2.0) * 2.0 - 1.0);
    let w = 1.0 - abs(noise(bent * 4.9 + rise * 2.5 + 31.0) * 2.0 - 1.0);
    m.wisps = pow(v, 9.0) + 0.5 * pow(w, 9.0) * smoothstep(0.3, 0.8, v);
    m.bare = smoothstep(0.32, 0.66, b + m.fine * 0.35);
    return m;
}

// The light of a pulse on a surface: a ragged edge of light that wisps
// trail from, uncovering in places the grid things rez in (`rez_hologram` in
// object.wgsl) on the darkened surface; down the body, then out around the
// feet. Alpha: how much of the surface is covered.
fn wave(s: Spot, first: vec3<f32>, second: vec3<f32>, time: f32) -> vec4<f32> {
    var light = vec4<f32>(0.0);
    let far = length(s.apart);
    let t = (time - DOWN * 0.88) / OUT;
    let reach = l.screen.w * (1.0 - pow(1.0 - clamp(t, 0.0, 1.0), 1.5));
    let on_body = time < DOWN + 0.7 && length(s.apart.xy) < 1.15;
    let on_ground = t > 0.0 && t < 1.0 && abs(reach - far) < 4.0;
    if !on_body && !on_ground {
        return light;
    }
    let m = mist(s.p, time);
    if on_body {
        let t = clamp(time / DOWN, 0.0, 1.0);
        let line = mix(l.feet.w + 0.3, -0.2, t * t * (3.0 - 2.0 * t));
        let up = s.apart.z - line + m.wide * 0.35 + m.fine * 0.14;
        let above = max(up, 0.0);
        let beside = 1.0 - smoothstep(0.65, 1.15, length(s.apart.xy));
        let there = smoothstep(0.0, 0.15, time) * (1.0 - smoothstep(DOWN, DOWN + 0.7, time)) * beside;
        let held = smoothstep(-0.05, 0.08, up) * exp(-pow(above / 0.65, 2.0));
        let grid = max(lines(s, 0.2), 0.3 * scan(s, 0.1)) * mix(0.2, 0.8, m.bare);
        let front = smoothstep(-0.06, 0.0, up) * exp(-above / mix(0.03, 0.12, m.fine + 0.5)) * mix(0.25, 0.7, m.bare);
        let wisps = m.wisps * smoothstep(-0.02, 0.1, up) * exp(-above / 0.45) * 0.45;
        light += vec4<f32>(first * (grid * held + 0.04 * held + wisps) + mix(first, vec3<f32>(1.0), 0.35) * front * 0.6, max(0.45 * held, max(grid * held, front) * 0.8)) * there;
    }
    if on_ground {
        // (still whole at the feet, more and more ragged on its way)
        let behind = reach - far + m.wide * min(reach * 0.8, 1.9) + m.fine * min(reach * 0.3, 0.45);
        let inside = max(behind, 0.0);
        let tone = mix(first, second, clamp(smoothstep(0.0, 0.8, t) + m.wide * 0.8, 0.0, 1.0));
        // (not back up the body it came down)
        let ours = 1.0 - (1.0 - smoothstep(0.55, 0.85, length(s.apart.xy))) * smoothstep(0.08, 0.3, s.apart.z);
        // it goes out in places before others
        let faint = 1.0 - smoothstep(0.4, 1.0, t + m.wide * 0.35 * smoothstep(0.2, 0.6, t));
        let held = smoothstep(-0.05, 0.4, behind) * exp(-pow(inside / 1.35, 2.0)) * faint;
        let grid = max(lines(s, 0.5), 0.1 * lines(s, 0.125)) * mix(0.12, 1.0, m.bare);
        let climb = exp(-pow((behind - 0.5) * 2.0, 2.0));
        let edge = select(exp(behind / 0.05), exp(-inside / mix(0.05, 0.3, m.fine + 0.5)), behind > 0.0);
        let front = edge * mix(0.12, 0.75, m.bare) * faint;
        let wisps = m.wisps * smoothstep(-0.05, 0.12, behind) * exp(-inside / 0.8) * faint;
        light += vec4<f32>(tone * (grid * (0.45 + 0.6 * climb) + 0.07) * held, max(0.38 * mix(0.5, 1.0, m.bare), grid * 0.8) * held) * ours;
        light += vec4<f32>(mix(tone, vec3<f32>(1.0), 0.3) * (front * 0.7 + wisps), max(front, wisps) * 0.45) * ours;
    }
    return light;
}

fn depth_at(texel: vec2<i32>, size: vec2<f32>) -> f32 {
    return textureLoad(scene_depth, clamp(texel, vec2<i32>(0), vec2<i32>(size) - 1), 0);
}

fn place(at: vec2<f32>, depth: f32, size: vec2<f32>) -> vec3<f32> {
    let uv = at / size;
    let world = l.to_world * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return world.xyz / world.w;
}

// From one texel to the next along an axis, on the side that is the same
// surface: the one whose depth differs least.
fn along(texel: vec2<i32>, by: vec2<i32>, depth: f32, p: vec3<f32>, size: vec2<f32>) -> vec3<f32> {
    let after = depth_at(texel + by, size);
    let before = depth_at(texel - by, size);
    let middle = vec2<f32>(texel) + 0.5;
    if abs(after - depth) < abs(before - depth) {
        return place(middle + vec2<f32>(by), after, size) - p;
    }
    return p - place(middle - vec2<f32>(by), before, size);
}

fn shown(at: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let texel = clamp(vec2<i32>(at / l.screen.xy * size), vec2<i32>(0), vec2<i32>(size) - 1);
    let depth = depth_at(texel, size);
    // (reverse-Z: 0 is the sky)
    if depth <= 0.0 {
        return vec4<f32>(0.0);
    }
    var s: Spot;
    s.p = place(vec2<f32>(texel) + 0.5, depth, size);
    s.apart = s.p - l.feet.xyz;
    if length(s.apart) > l.screen.w + 1.5 {
        return vec4<f32>(0.0);
    }
    let right = along(texel, vec2<i32>(1, 0), depth, s.p, size);
    let down = along(texel, vec2<i32>(0, 1), depth, s.p, size);
    // (a pixel of the screen, where the scene is drawn smaller or larger)
    let pixel = size / l.screen.xy;
    s.fw = abs(right) * pixel.x + abs(down) * pixel.y;
    let across = cross(right, down);
    s.n = across / max(length(across), 1e-12);
    // towards the camera, for the tiles' side of the surface
    let near = place(vec2<f32>(texel) + 0.5, 1.0, size) - s.p;
    s.n *= select(-1.0, 1.0, dot(s.n, near) >= 0.0);
    var light = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let time = l.waves[k].first.w;
        if time >= 0.0 {
            light += wave(s, l.waves[k].first.rgb, l.waves[k].second.rgb, time);
        }
    }
    return clamp(light * vec4<f32>(vec3<f32>(l.screen.z), 1.0), vec4<f32>(0.0), vec4<f32>(1.0));
}

@fragment
fn fs_gamma(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return shown(at.xy);
}

@fragment
fn fs_linear(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let found = shown(at.xy);
    let c = found.rgb;
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c < vec3<f32>(0.04045)), found.a);
}
