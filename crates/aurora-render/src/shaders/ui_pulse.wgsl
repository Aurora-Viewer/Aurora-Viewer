// The pulses of the gifts (ui_pulse.rs): for each, a band of light goes
// down the resident's body, then spreads from their feet over the world,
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
const OUT: f32 = 9.0;

fn hash(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453);
}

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

// The light of a pulse on a surface. ui_pulse.rs knows when it ends.
fn wave(s: Spot, first: vec3<f32>, second: vec3<f32>, time: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    // down the body: sharp below, and above it the grid of someone rezzing
    if time < DOWN + 0.7 {
        let t = clamp(time / DOWN, 0.0, 1.0);
        let up = s.apart.z - mix(l.feet.w + 0.25, -0.15, t * t * (3.0 - 2.0 * t));
        let above = max(up, 0.0);
        let front = smoothstep(-0.07, 0.03, up);
        let beside = 1.0 - smoothstep(0.65, 1.15, length(s.apart.xy));
        let there = smoothstep(0.0, 0.15, time) * (1.0 - smoothstep(DOWN, DOWN + 0.7, time));
        let band = mix(first, vec3<f32>(1.0), 0.45 * exp(-above / 0.12)) * exp(-above / 0.3) * 0.85;
        let grid = first * lines(s, 0.0625) * exp(-above / 0.75) * 0.8;
        light += (band + grid) * front * beside * there;
    }
    // then over the world
    let t = (time - DOWN * 0.88) / OUT;
    if t > 0.0 && t < 1.0 {
        let reach = l.screen.w * (1.0 - pow(1.0 - t, 1.5));
        let behind = reach - length(s.apart);
        if behind > -1.2 && behind < 14.0 {
            let tone = mix(first, second, smoothstep(0.0, 0.8, t));
            let faint = pow(1.0 - t, 1.1);
            // its edge: a soft line of light
            let wide = mix(0.3, 1.1, smoothstep(0.0, 0.7, t));
            let edge = smoothstep(-0.2 * wide, 0.05 * wide, behind) * exp(-max(behind, 0.0) / wide);
            light += mix(tone, vec3<f32>(1.0), 0.35 * exp(-max(behind, 0.0) / (wide * 0.25))) * edge * 0.6 * faint;
            // the grid it uncovers, whose tiles light up one by one, each a
            // little sooner or later than its neighbours, then go out
            // (a tile is named by its middle, a little inside the surface,
            // so that a level floor on a boundary has one name)
            let tile = floor((s.p - s.n * 0.01) / 0.25);
            let middle = (tile + 0.5) * 0.25 - l.feet.xyz;
            let chance = hash(tile);
            let since = reach - length(middle) - (chance - 0.5) * 1.6;
            let small = 1.0 - smoothstep(0.1, 0.3, max(s.fw.x, max(s.fw.y, s.fw.z)) / 0.25);
            let lit = smoothstep(0.0, 0.15, since) * exp(-max(since, 0.0) / 0.9) * (0.1 + 0.9 * chance * chance * chance);
            light += tone * lit * small * 0.9 * faint;
            let trail = smoothstep(-0.05, 0.1, behind) * exp(-max(behind, 0.0) / mix(1.6, 3.4, t));
            let shimmer = 0.75 + 0.25 * sin(time * 5.0 + chance * 6.2831853);
            let grid = max(lines(s, 0.25) * shimmer, lines(s, 1.0));
            light += mix(tone, vec3<f32>(1.0), 0.25 * exp(-max(behind, 0.0) / 0.5)) * grid * trail * 0.85 * faint;
        }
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

fn shown(at: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let texel = clamp(vec2<i32>(at / l.screen.xy * size), vec2<i32>(0), vec2<i32>(size) - 1);
    let depth = depth_at(texel, size);
    // (reverse-Z: 0 is the sky)
    if depth <= 0.0 {
        return vec3<f32>(0.0);
    }
    var s: Spot;
    s.p = place(vec2<f32>(texel) + 0.5, depth, size);
    s.apart = s.p - l.feet.xyz;
    if length(s.apart) > l.screen.w + 1.5 {
        return vec3<f32>(0.0);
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
    var light = vec3<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let time = l.waves[k].first.w;
        if time >= 0.0 {
            light += wave(s, l.waves[k].first.rgb, l.waves[k].second.rgb, time);
        }
    }
    return clamp(light * l.screen.z, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_gamma(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(shown(at.xy), 0.0);
}

@fragment
fn fs_linear(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = shown(at.xy);
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c < vec3<f32>(0.04045)), 0.0);
}
