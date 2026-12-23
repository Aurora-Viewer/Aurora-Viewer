// The pulses of the gifts (ui_pulse.rs): for each, a band of light goes
// down the resident's body, then spreads a little way around their feet,
// uncovering the grid things rez in (object.wgsl) as it passes.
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
const OUT: f32 = 3.4;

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

// The light of a pulse on a surface, in the look things rez in
// (`rez_hologram` in object.wgsl): the surface darkened, an even grid on it,
// down the body, then out around the feet. Alpha: how much of the surface is
// covered.
fn wave(s: Spot, first: vec3<f32>, second: vec3<f32>, time: f32) -> vec4<f32> {
    var light = vec4<f32>(0.0);
    if time < DOWN + 0.7 {
        let t = clamp(time / DOWN, 0.0, 1.0);
        let up = s.apart.z - mix(l.feet.w + 0.25, -0.15, t * t * (3.0 - 2.0 * t));
        let above = max(up, 0.0);
        let beside = 1.0 - smoothstep(0.65, 1.15, length(s.apart.xy));
        let there = smoothstep(0.0, 0.15, time) * (1.0 - smoothstep(DOWN, DOWN + 0.7, time)) * beside * smoothstep(-0.03, 0.02, up);
        let held = exp(-pow(above / 0.7, 2.0));
        let grid = max(lines(s, 0.2), 0.25 * scan(s, 0.1));
        let front = exp(-above / 0.03);
        light += vec4<f32>(first * (0.7 * grid + 0.04) * held + mix(first, vec3<f32>(1.0), 0.4) * front * 0.55, max(0.42 * held, max(grid * held, front) * 0.65)) * there;
    }
    let t = (time - DOWN * 0.88) / OUT;
    if t > 0.0 && t < 1.0 {
        let reach = l.screen.w * (1.0 - pow(1.0 - t, 1.5));
        let behind = reach - length(s.apart);
        let tone = mix(first, second, smoothstep(0.0, 0.8, t));
        let faint = 1.0 - smoothstep(0.45, 1.0, t);
        let held = smoothstep(-0.02, 0.03, behind) * exp(-pow(max(behind, 0.0) / 1.0, 2.0)) * faint;
        // (not back up the body it came down)
        let ours = 1.0 - (1.0 - smoothstep(0.55, 0.85, length(s.apart.xy))) * smoothstep(0.08, 0.3, s.apart.z);
        let grid = max(lines(s, 0.5), 0.12 * lines(s, 0.125));
        let climb = exp(-pow((behind - 0.45) * 3.0, 2.0));
        let front = exp(-abs(behind) / 0.03) * faint;
        light += vec4<f32>(tone * (grid * (0.55 + 0.7 * climb) + 0.05) * held, max(0.45, grid * 0.8) * held) * ours;
        light += vec4<f32>(mix(tone, vec3<f32>(1.0), 0.5) * front * 0.65, front * 0.4) * ours;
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
