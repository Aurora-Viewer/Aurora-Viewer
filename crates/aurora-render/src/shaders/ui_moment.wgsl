// The light of a moment (ui_moment.rs): something a resident gave, opening
// on one line of light. Drawn inside the interface's pass, under its text
// and its buttons: the spark that brings the gift, the line it splits into,
// the northern lights standing on it, the shade the line casts under
// itself, and the light on the edge of the picture.
//
// Lengths are in units of `unit` points unless said otherwise. The colour is
// premultiplied and gamma-encoded, as egui-wgpu's (ui_kept.wgsl).

struct Locals {
    // the surface's pixels in a point, `unit`, seconds, brightness
    scale: vec4<f32>,
    // the middle of the line and the pointer, in points
    centre: vec4<f32>,
    // the spark's flight: from, to; then its bend and how far it is, its light
    flight: vec4<f32>,
    bend: vec4<f32>,
    // northern lights, split of the line, fade of it all, half the line
    stage: vec4<f32>,
    // how far down the shade is at its deepest, its strength, how much of
    // the gift's colours, the light on the picture's edge
    shade: vec4<f32>,
    first: vec4<f32>,
    second: vec4<f32>,
    // the picture: middle, half its side, its radius (points)
    picture: vec4<f32>,
}
@group(0) @binding(0) var<uniform> l: Locals;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn hash(q: vec2<f32>) -> f32 {
    var p = fract(q * vec2<f32>(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(i), hash(i + vec2<f32>(1.0, 0.0)), f.x),
        mix(hash(i + vec2<f32>(0.0, 1.0)), hash(i + vec2<f32>(1.0, 1.0)), f.x),
        f.y,
    );
}

fn cloud(q: vec2<f32>) -> f32 {
    var p = q;
    var v = 0.0;
    var a = 0.5;
    for (var i = 0; i < 4; i++) {
        v += a * noise(p);
        p = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * p;
        a *= 0.5;
    }
    return v;
}

// Aurora's own northern lights, green to pink; the gift's two colours over
// them
fn aurora(at: f32) -> vec3<f32> {
    let x = clamp(at, 0.0, 1.0);
    let green = vec3<f32>(0.29, 0.87, 0.5);
    let teal = vec3<f32>(0.37, 0.92, 0.83);
    let indigo = vec3<f32>(0.47, 0.52, 0.98);
    let violet = vec3<f32>(0.58, 0.36, 0.98);
    let pink = vec3<f32>(0.96, 0.45, 0.71);
    var own = mix(green, teal, clamp(x * 4.0, 0.0, 1.0));
    own = mix(own, indigo, clamp(x * 4.0 - 1.0, 0.0, 1.0));
    own = mix(own, violet, clamp(x * 4.0 - 2.0, 0.0, 1.0));
    own = mix(own, pink, clamp(x * 4.0 - 3.0, 0.0, 1.0));
    return mix(own, mix(l.first.rgb, l.second.rgb, smoothstep(0.1, 0.9, x)), l.shade.z * 0.86);
}

// where the spark is on its way (points)
fn way(t: f32) -> vec2<f32> {
    return mix(mix(l.flight.xy, l.bend.xy, t), mix(l.bend.xy, l.flight.zw, t), t);
}

// a curtain of northern lights standing on the line
fn curtain(x: f32, y: f32, time: f32) -> vec3<f32> {
    let half_line = l.stage.w;
    let f = cloud(vec2<f32>(x * 2.3 + time * 0.05, time * 0.04 + 2.0));
    let w = x + (f - 0.5) * 0.34;
    let side = 1.0 - smoothstep(half_line * 0.42, half_line * 1.02, abs(x));
    let height = (0.05 + 0.42 * pow(cloud(vec2<f32>(w * 3.4 - time * 0.05, 7.0)), 1.5)) * l.stage.x;
    let ray = pow(cloud(vec2<f32>(w * 19.0, time * 0.09 + y * 0.5)), 2.0) * 2.6 + 0.16;
    let up = exp(-y / max(height, 0.001) * 1.15) * (1.0 - smoothstep(height * 2.2, height * 3.2, y));
    return aurora(x / half_line * 0.46 + 0.5 + (f - 0.5) * 0.45 + y * 0.35) * ray * up * side;
}

fn lit(px: vec2<f32>) -> vec4<f32> {
    let unit = l.scale.y;
    let time = l.scale.z;
    let gain = l.scale.w;
    let rise = l.stage.x;
    let split = l.stage.y;
    let half_line = l.stage.w;
    let u = (px - l.centre.xy) / unit;
    var light = vec3<f32>(0.0);
    var cover = 0.0;
    if rise > 0.001 {
        let y = -u.y;
        if y > 0.0 {
            let c = curtain(u.x, y, time);
            light += c * 1.05 * gain;
            cover += 0.3 * max(c.r, max(c.g, c.b));
        } else {
            light += curtain(u.x, -y * 4.0, time) * 0.16 * exp(y * 16.0);
        }
        // dust lifting off the line
        for (var k = 0; k < 18; k++) {
            let f = f32(k);
            let speed = hash(vec2<f32>(f, 3.0));
            let age = fract(hash(vec2<f32>(f, 2.0)) + time * (0.018 + 0.03 * speed));
            var b = vec2<f32>((hash(vec2<f32>(f, 1.0)) - 0.5) * half_line * 1.7 + 0.02 * sin(time * 0.4 + f * 2.0), -age * 0.62);
            b += (l.centre.zw - l.centre.xy) / unit * -0.03 * hash(vec2<f32>(f, 5.0));
            let r = length(u - b);
            light += mix(vec3<f32>(1.0), aurora(fract(f * 0.17)), 0.4) * (0.0000065 / (r * r + 0.0000045)) * rise
                * smoothstep(0.0, 0.08, age) * (1.0 - age) * (0.6 + 0.4 * sin(time * 1.7 + f * 5.0)) * 0.6;
        }
    }
    if split > 0.0 {
        let reach = half_line * (1.0 - pow(1.0 - split, 3.0));
        let ax = abs(u.x) - reach;
        // the line itself, bright in its middle and gone at its ends
        let along = clamp(1.0 - abs(u.x) / max(reach, 0.0001), 0.0, 1.0);
        let thin = exp(-pow(u.y * unit / 0.95, 2.0));
        light += mix(aurora(0.5 + u.x / half_line * 0.46), vec3<f32>(1.0), smoothstep(0.35, 1.0, along) * 0.75) * thin * smoothstep(0.0, 0.5, along) * 0.95;
        if split < 1.0 {
            // the spark splits and runs both ways along it
            light += aurora(0.5 + u.x / half_line * 0.46) * exp(-abs(u.y) * 230.0) * exp(-max(-ax, 0.0) * 7.0) * step(ax, 0.0)
                * pow(1.0 - split, 1.4) * 1.7;
            light += vec3<f32>(0.00005 / (ax * ax + u.y * u.y * 3.0 + 0.00004)) * (1.0 - split) * 0.8;
            light += vec3<f32>(0.75, 0.72, 1.0) * exp(-u.x * u.x * 26.0) * exp(-abs(u.y) * (20.0 + 40.0 * split)) * pow(1.0 - split, 3.0) * 0.8;
        }
    }
    // the light that goes round the picture
    if l.shade.w > 0.001 {
        let q = abs(px - l.picture.xy) - vec2<f32>(l.picture.z - l.picture.w);
        let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - l.picture.w;
        let away = px - l.picture.xy;
        let turn = atan2(away.y, away.x) - time * 0.55;
        let lobe = pow(max(cos(turn), 0.0), 3.0) + 0.55 * pow(max(-cos(turn), 0.0), 5.0);
        let tone = aurora(0.5 + 0.5 * sin(turn));
        let edge = exp(-pow((d - 0.7) / 0.95, 2.0));
        light += mix(tone, vec3<f32>(1.0), lobe * 0.6) * edge * (0.25 + 0.95 * lobe) * l.shade.w;
        light += tone * exp(-max(d, 0.0) / 11.0) * step(0.0, d) * (0.06 + 0.26 * lobe) * l.shade.w;
    }
    if l.bend.w > 0.001 {
        for (var k = 0; k < 30; k++) {
            let f = f32(k) / 29.0;
            let s = l.bend.z - f * 0.34;
            if s < 0.0 {
                break;
            }
            let r = length(px - way(s)) / unit;
            let w = 1.0 - f;
            light += mix(vec3<f32>(1.0), aurora(0.18 + f * 0.75), smoothstep(0.0, 0.3, f)) * w * w
                * (0.000035 / (r * r + 0.000028 + f * 0.00012)) * 0.115 * l.bend.w;
        }
        let e = (px - way(l.bend.z)) / unit;
        let r = length(e);
        light += vec3<f32>(0.00006 / (r * r + 0.00003)) * 0.7 * l.bend.w;
        light += vec3<f32>(0.72, 0.86, 1.0) * l.bend.w * 0.6 * exp(-abs(e.y) * 420.0) * exp(-abs(e.x) * 18.0);
    }
    // the shade: cast by the line, deepest right under it, gone where the
    // line ends, with no edge of its own
    let w = half_line * mix(0.16, 0.76, rise);
    let across = exp(-pow(abs(u.x) / w, 2.0));
    var down = 0.0;
    if u.y > 0.0 {
        let d = max(u.y - l.shade.x * 0.45, 0.0) / (l.shade.x * 0.7);
        down = l.shade.y * exp(-d * d);
    } else {
        let d = u.y / 0.3;
        down = l.shade.y * 0.5 * exp(-d * d);
    }
    var shade = across * down * smoothstep(0.0, 0.35, rise);
    shade += (hash(px * 1.7 + time) - 0.5) / 160.0 * step(0.004, shade);
    let fade = l.stage.z;
    light = 1.0 - exp(-light * fade * 1.25);
    shade = clamp(shade * fade, 0.0, 1.0);
    let a = 1.0 - (1.0 - shade) * (1.0 - clamp(cover * fade + max(light.r, max(light.g, light.b)) * 0.32, 0.0, 1.0));
    return vec4<f32>(light + vec3<f32>(0.02, 0.026, 0.062) * a, a);
}

@fragment
fn fs_gamma(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return lit(at.xy / l.scale.x);
}

@fragment
fn fs_linear(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    // the sRGB transfer function, which the surface applies back
    let c = lit(at.xy / l.scale.x);
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c.rgb < vec3<f32>(0.04045)), c.a);
}
