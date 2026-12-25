// The pulses of the gifts (ui_pulse.rs): for each, one wave of light sweeps
// down the resident's body and on over the ground around their feet, its
// edge ragged like mist, uncovering the grid things rez in (object.wgsl).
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
    // x: they are the light of gifts, which winds around the resident on its
    // way (1; 0: waves alone), y the side it came from; w: seconds, for what
    // drifts; z, and w of `chest`: from a pixel of the surface to where the
    // jittered depth has it, in pixels
    wrap: vec4<f32>,
    // the middle of their chest, from their feet
    chest: vec4<f32>,
}
@group(0) @binding(0) var<uniform> l: Locals;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// how long it takes, from over their head to its end on the ground
const SWEEP: f32 = 2.8;
// and how far over the ground it goes (m), as a gift's light
const SWEEP_OUT: f32 = 1.4;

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
    // (a card may round the noise a little out of 0 to 1, and pow of a
    // negative base is undefined)
    let v = max(1.0 - abs(noise(bent * 2.3 - rise * 2.0) * 2.0 - 1.0), 0.0);
    let w = max(1.0 - abs(noise(bent * 4.9 + rise * 2.5 + 31.0) * 2.0 - 1.0), 0.0);
    m.wisps = pow(v, 9.0) + 0.5 * pow(w, 9.0) * smoothstep(0.3, 0.8, v);
    m.bare = smoothstep(0.32, 0.66, b + m.fine * 0.35);
    return m;
}

// The mist of a pixel, the same for every wave over it: worked out for the
// first that needs it.
var<private> still: Mist;
var<private> still_known: bool = false;
var<private> whirled: Mist;
var<private> whirled_known: bool = false;

fn mist_here(s: Spot) -> Mist {
    if !still_known {
        still = mist(s.p, l.wrap.w);
        still_known = true;
    }
    return still;
}

// the one the bands leave on the ground, whose whirl goes on in it
fn mist_whirled(s: Spot, from_axis: f32) -> Mist {
    if !whirled_known {
        let whirl = 1.5 * log(from_axis + 0.35) - l.wrap.w * 0.55;
        let c = cos(whirl);
        let n = sin(whirl);
        let q = vec3<f32>(s.apart.x * c - s.apart.y * n, s.apart.x * n + s.apart.y * c, s.apart.z);
        whirled = mist(q * vec3<f32>(1.25, 1.25, 1.0) + 5.0, l.wrap.w);
        whirled_known = true;
    }
    return whirled;
}

// The light of a pulse on a surface: a ragged edge of light that wisps
// trail from, uncovering in places the grid things rez in (`rez_hologram` in
// object.wgsl) on the darkened surface. Its way is one line, down the body
// and out from the feet, and it only ever slows down along it: it never
// stops at the feet. Alpha: how much of the surface is covered.
// `t`: how much of its time is over (0 to 1); `gone`: how far it is on its way.
fn wave(s: Spot, first: vec3<f32>, second: vec3<f32>, t: f32, gone: f32) -> vec4<f32> {
    if t >= 1.0 {
        return vec4<f32>(0.0);
    }
    let top = l.feet.w + 0.25;
    // how much of this is the body it goes down, and where on its way it is
    let body = (1.0 - smoothstep(0.7, 1.1, length(s.apart.xy))) * smoothstep(0.0, 0.25, s.apart.z);
    let ground = 1.0 - body;
    let at = top + mix(length(s.apart), -s.apart.z, body);
    // (its tongues go no farther ahead)
    if gone - at > 3.0 || gone - at < -1.1 {
        return vec4<f32>(0.0);
    }
    let m = mist_here(s);
    // more and more ragged on its way
    let bays = mix(0.35, clamp(0.35 + (gone - top) * 0.6, 0.35, 1.4), ground);
    let behind = gone - at + m.wide * bays + m.fine * mix(0.14, 0.3, ground);
    let inside = max(behind, 0.0);
    let tone = mix(first, second, clamp(smoothstep(0.35, 0.9, t) + m.wide * 0.8 * ground, 0.0, 1.0));
    // it goes out in places before others
    let faint = smoothstep(0.0, 0.05, t) * (1.0 - smoothstep(0.5, 1.0, t + m.wide * 0.35 * smoothstep(0.3, 0.6, t)));
    let held = smoothstep(-0.05, mix(0.1, 0.35, ground), behind) * exp(-pow(inside / mix(0.7, 1.2, ground), 2.0)) * faint;
    let small = max(lines(s, 0.2), 0.3 * scan(s, 0.1)) * 0.75;
    let large = max(lines(s, 0.5), 0.1 * lines(s, 0.125));
    let grid = select(large, small, body > 0.5) * mix(0.15, 1.0, m.bare);
    // (squared by hand: pow of a negative base is undefined)
    let above = (behind - 0.5) * 2.0;
    let climb = exp(-above * above);
    let edge = select(exp(behind / 0.05), exp(-inside / mix(0.04, mix(0.12, 0.3, ground), m.fine + 0.5)), behind > 0.0);
    let front = edge * mix(0.15, 0.75, m.bare) * faint * mix(0.6, 1.0, ground);
    let wisps = m.wisps * smoothstep(-0.05, 0.12, behind) * exp(-inside / mix(0.45, 0.8, ground)) * faint * mix(0.45, 1.0, ground);
    var light = vec4<f32>(tone * (grid * (0.5 + 0.55 * climb) + 0.06) * held, max(0.4 * mix(0.5, 1.0, m.bare), grid * 0.8) * held);
    light += vec4<f32>(mix(tone, vec3<f32>(1.0), 0.3) * (front * 0.7 + wisps), max(front, wisps) * 0.45);
    return light;
}

// A wave alone: down the body and out, slower and slower.
fn sweep(s: Spot, first: vec3<f32>, second: vec3<f32>, time: f32) -> vec4<f32> {
    let t = time / SWEEP;
    let way = l.feet.w + 0.25 + SWEEP_OUT;
    return wave(s, first, second, t, way * (1.0 - pow(max(1.0 - t, 0.0), 2.2)));
}

// The light a gift winds around who receives it (gift_wrap.wgsl), where it
// falls: on them under each band, then over the ground, which it reaches as
// the bands do and where it whirls out in a mist, thinner and thinner. The
// wave goes with them, its edge at the head of the first.
fn embrace(s: Spot, first: vec3<f32>, second: vec3<f32>, time: f32) -> vec4<f32> {
    let tall = l.feet.w;
    let up = s.apart.z;
    let aside = s.apart.xy - wrap_axis(up, l.chest.xy, l.chest.z);
    let from_axis = length(aside);
    let high = l.chest.z / tall;
    let body = (1.0 - smoothstep(0.24, 0.4, from_axis / tall)) * smoothstep(0.0, 0.14, up) * (1.0 - smoothstep(tall, tall + 0.3, up));
    var light = vec4<f32>(0.0);
    if body > 0.0 {
        let angle = atan2(aside.y, aside.x);
        for (var k = 0u; k < WRAP_BANDS; k++) {
            let band = f32(k);
            let h = up / (tall * wrap_start(band, high));
            if h >= 1.0 {
                continue;
            }
            let u = wrap_at_height(h);
            let behind = (wrap_head(time, band) - u) / WRAP_LONG;
            let turn = (angle - wrap_angle(u, band, l.wrap.y)) / WRAP_TAU;
            // (across the band, which goes down at a slant)
            let d = (fract(turn + 0.5) - 0.5) * WRAP_TAU * max(from_axis, 0.1) * 0.5 / (0.058 * tall);
            let glow = wrap_shown(clamp(behind, 0.0, 1.0)) * exp(-d * d) * body * wrap_gathered(u) * wrap_dawn(time) * WRAP_BRIGHT;
            let tone = mix(first, second, smoothstep(0.1, 0.95, u * 0.62 + behind * 0.35));
            light += vec4<f32>(tone * glow * 0.4, glow * 0.16);
        }
    }
    let ground = (1.0 - body) * (1.0 - smoothstep(0.35, 0.9, abs(up)));
    let head = wrap_head(time, 0.0);
    let gone = 0.25 + tall * (1.0 - wrap_start(0.0, high) * wrap_height(head))
        + wrap_round(0.0) * tall * smoothstep(0.6, 1.1, head) + wrap_beyond(head);
    light += wave(s, first, second, time / WRAP_LASTS, gone) * mix(0.9, 0.7 * wrap_gathered(min(head, 1.0)) * wrap_dawn(time), body);
    // the flash, on what is around the place it touched
    let source = l.chest.xyz + vec3<f32>(cos(l.wrap.y), sin(l.wrap.y), 0.0) * 0.45;
    let ray = source - s.apart;
    let lit = wrap_flash(time) * exp(-dot(ray, ray) / (0.12 * tall * tall)) * (0.25 + 0.75 * max(dot(s.n, normalize(ray)), 0.0));
    light += vec4<f32>(mix(first, vec3<f32>(1.0), 0.25) * lit * 0.5, 0.0);
    let far = wrap_round(0.0) * tall + 0.15 + wrap_beyond(head);
    // (its tongues go no farther than that)
    if ground > 0.0 && head > 0.6 && from_axis < far + 0.9 {
        let m = mist_whirled(s, from_axis);
        let behind = far - from_axis + m.wide * 0.9 + m.fine * 0.3;
        let here = smoothstep(-0.25, 0.55, behind) * exp(-max(behind - 0.5, 0.0) / 0.95);
        let left = smoothstep(0.6, 0.95, head) * (1.0 - smoothstep(0.5, 0.98, time / WRAP_LASTS + m.wide * 0.25));
        let amount = 0.7 * here * left * ground * (0.12 + 0.42 * m.bare + 0.3 * m.wisps);
        let tone = mix(first, second, clamp(from_axis / 1.3 + m.wide * 0.9, 0.0, 1.0));
        light += vec4<f32>(tone * amount, amount * 0.45);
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
    // (the sky, on both sides of a hair, is far but somewhere: at 0 it has no
    // place, and what cards make of that differs)
    let after = max(depth_at(texel + by, size), 1e-7);
    let before = max(depth_at(texel - by, size), 1e-7);
    let middle = vec2<f32>(texel) + 0.5;
    if abs(after - depth) < abs(before - depth) {
        return place(middle + vec2<f32>(by), after, size) - p;
    }
    return p - place(middle - vec2<f32>(by), before, size);
}

fn shown(at: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let wanted = (at + vec2<f32>(l.wrap.z, l.chest.w)) / l.screen.xy * size;
    let texel = clamp(vec2<i32>(floor(wanted)), vec2<i32>(0), vec2<i32>(size) - 1);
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
    // on along the surface, from the middle of the texel to the pixel's: the
    // lines would shake with the jitter of temporal anti-aliasing, and come
    // in blocks where the scene is drawn smaller
    let on = clamp(wanted - vec2<f32>(texel) - 0.5, vec2<f32>(-0.5), vec2<f32>(0.5));
    s.p += right * on.x + down * on.y;
    s.apart = s.p - l.feet.xyz;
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
            let first = l.waves[k].first.rgb;
            let second = l.waves[k].second.rgb;
            if l.wrap.x > 0.0 {
                light += embrace(s, first, second, time);
            } else {
                light += sweep(s, first, second, time);
            }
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
