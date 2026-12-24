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
    // (its last: half the height of the picture)
    first: vec4<f32>,
    second: vec4<f32>,
    // the picture: middle, half its width, its radius (points)
    picture: vec4<f32>,
    // where the light on its edge looks, how near the pointer is
    look: vec4<f32>,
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

// Whole numbers: `hash` of a large one rounds differently from one place of
// the shader to another, which cut the northern lights with seams once the
// viewer had run for some minutes.
fn lattice(p: vec2<i32>) -> f32 {
    let q = bitcast<vec2<u32>>(p) * vec2<u32>(1597334677u, 3812015801u);
    return f32(((q.x ^ q.y) * 1597334677u) >> 8u) / 16777215.0;
}

// soft from one value to the next, with no crease where they meet
fn noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    var f = fract(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(
        mix(lattice(i), lattice(i + vec2<i32>(1, 0)), f.x),
        mix(lattice(i + vec2<i32>(0, 1)), lattice(i + vec2<i32>(1, 1)), f.x),
        f.y,
    );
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

// The light round the picture: white where it looks (a quarter of the way
// round), its colours on both sides, another across, `rest` between them.
fn edge_light(around: f32, rest: vec3<f32>) -> vec3<f32> {
    var c = mix(rest, aurora(0.25), smoothstep(0.07, 0.16, around));
    c = mix(c, vec3<f32>(1.0), smoothstep(0.16, 0.25, around));
    c = mix(c, aurora(0.72), smoothstep(0.25, 0.34, around));
    c = mix(c, rest, smoothstep(0.34, 0.47, around));
    c = mix(c, aurora(0.95), smoothstep(0.58, 0.74, around));
    return mix(c, rest, smoothstep(0.74, 0.88, around));
}

// where the spark is on its way (points)
fn way(t: f32) -> vec2<f32> {
    return mix(mix(l.flight.xy, l.bend.xy, t), mix(l.bend.xy, l.flight.zw, t), t);
}

// One sheet of the northern lights, standing on the line. Where it turns
// edge-on to the eye its folds are bright, and dark between; fine rays stand
// in them, each as tall as its fold is bright, green at the line, then blue,
// then violet. `a` is where the ray at this pixel leaves the line. The light
// of its colours, and how much of it there is.
fn sheet(x: f32, y: f32, time: f32, tall: f32, gain: f32, seed: f32, drift: f32, scale: f32, along: f32) -> vec4<f32> {
    // the rays spread a little as they rise, as seen from below
    let fan = x / (1.0 + 0.55 * y);
    let a = fan + 0.045 * sin(fan * 7.0 * scale + seed + time * drift * 5.0) + 0.036 * y * sin(y * 6.0 + seed * 2.0 + time * 0.25);
    let turn = a * 13.0 * scale + seed * 5.0 + time * drift * 6.0 + 1.1 * sin(a * 5.0 + seed - time * drift * 4.0);
    let fold = pow(0.5 + 0.5 * sin(turn), 2.2);
    let rays = 0.55 * noise(vec2<f32>(a * 46.0 * scale + seed * 13.0 + time * drift * 9.0, time * 0.3 + seed))
        + 0.45 * noise(vec2<f32>(a * 105.0 * scale + time * drift * 14.0, time * 0.45 + seed * 2.0));
    let long = noise(vec2<f32>(a * 17.0 * scale + seed * 3.0 + time * drift * 3.0, time * 0.12 + seed));
    let height = tall * (0.35 + 0.55 * fold + 0.75 * long * (0.35 + 0.65 * fold)) * l.stage.x
        * (0.3 + 0.7 * smoothstep(0.0, 0.85, along)) + 0.0001;
    let up = y / height;
    // (a bright hem where it leaves the line)
    let amount = (0.1 + 1.25 * fold) * (0.45 + rays) * exp(-pow(up, 1.15) * 1.25) * (1.0 + 1.3 * exp(-y / 0.012)) * gain;
    let high = clamp(up / 2.1, 0.0, 1.0);
    let across = clamp(x / l.stage.w * 0.5 + 0.5 + 0.2 * sin(turn * 0.5), 0.0, 1.0);
    let low = mix(vec3<f32>(0.16, 0.95, 0.5), vec3<f32>(0.22, 0.92, 0.8), across);
    let top = mix(vec3<f32>(0.6, 0.3, 0.98), vec3<f32>(0.98, 0.4, 0.72), across);
    var colour = mix(mix(low, vec3<f32>(0.32, 0.5, 1.0), smoothstep(0.05, 0.5, high)), top, smoothstep(0.4, 0.95, high));
    // the gift's colours, one at the line and the other above
    colour = mix(colour, mix(l.first.rgb, l.second.rgb, smoothstep(0.05, 0.9, high)), l.shade.z * 0.86);
    return vec4<f32>(colour, 1.0) * amount;
}

// the northern lights: three sheets, one behind the other. They leave the
// line all along it, as bright as it is there, and nothing goes under it
fn curtain(x: f32, y: f32, time: f32) -> vec4<f32> {
    let along = clamp(1.0 - abs(x) / (l.stage.w * (1.0 + 0.25 * y)), 0.0, 1.0);
    if along <= 0.0 || l.stage.x <= 0.0 {
        return vec4<f32>(0.0);
    }
    return (sheet(x, y, time, 0.14, 1.0, 1.0, 0.05, 1.0, along)
        + sheet(x, y, time, 0.2, 0.55, 4.7, -0.035, 0.8, along)
        + sheet(x, y, time, 0.1, 0.55, 9.1, 0.06, 1.35, along)) * smoothstep(0.0, 0.7, along);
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
            light += c.rgb * 0.48 * gain;
            // (they take from what is behind: on a white wall light alone
            // would not show)
            cover += (1.0 - exp(-c.a * 1.2)) * 0.5 * gain;
        }
        // specks of light floating up off the line: each wanders on its own,
        // the near ones larger, softer and quicker than the far ones
        for (var k = 0; k < 18; k++) {
            let near = lattice(vec2<i32>(k, 3));
            let life = time * (0.022 + 0.03 * near) + lattice(vec2<i32>(k, 2));
            let age = fract(life);
            // somewhere new each time it leaves the line
            let which = vec2<i32>(k, i32(floor(life)));
            let phase = lattice(which + vec2<i32>(100, 0)) * 6.2831853;
            let start = (lattice(which + vec2<i32>(200, 0)) * 2.0 - 1.0) * half_line * 0.82;
            let sway = 0.016 * sin(time * 0.31 + phase) + 0.009 * sin(time * 0.73 + phase * 2.3);
            var at = vec2<f32>(start * (1.0 + 0.2 * age) + sway * (0.3 + age), -age * (0.17 + 0.2 * near) - 0.004 * sin(time * 0.57 + phase));
            // (they give way to the pointer a little, the near ones more)
            at += (l.centre.zw - l.centre.xy) / unit * -0.03 * near;
            let away = length(u - at) * unit;
            let size = 1.0 + 1.9 * near * near;
            let speck = exp(-away * away / (size * size)) + 0.16 * exp(-away / (size * 2.6));
            let breath = 0.7 + 0.3 * sin(time * (0.5 + 0.6 * near) + phase * 3.0);
            let shown = smoothstep(0.0, 0.14, age) * (1.0 - smoothstep(0.55, 1.0, age)) * breath * (0.85 - 0.4 * near);
            light += mix(vec3<f32>(1.0), aurora(lattice(which + vec2<i32>(400, 0))), 0.35) * speck * shown * rise;
        }
    }
    if split > 0.0 {
        let reach = half_line * (1.0 - pow(1.0 - split, 3.0));
        let ax = abs(u.x) - reach;
        // the line itself, bright in its middle and gone at its ends
        let along = clamp(1.0 - abs(u.x) / max(reach, 0.0001), 0.0, 1.0);
        // (one pixel of the surface, whichever row it falls on)
        let row = (floor(l.centre.y * l.scale.x) + 0.5) / l.scale.x;
        // (squared by hand: pow of a negative base is undefined)
        let off = (px.y - row) / 0.55;
        let thin = exp(-off * off);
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
        let half = vec2<f32>(l.picture.z, l.first.w);
        let q = abs(px - l.picture.xy) - half + l.picture.w;
        let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - l.picture.w;
        let away = (px - l.picture.xy) / half;
        let around = fract((atan2(away.y, away.x) - l.look.x) / 6.2831853 + 0.25);
        // a thin rim a little outside it, only where the light falls, and
        // what it sheds
        let rim = smoothstep(1.2, 1.9, d) * (1.0 - smoothstep(2.4, 3.1, d));
        light += edge_light(around, vec3<f32>(0.0)) * rim * l.shade.w;
        light += edge_light(around, vec3<f32>(0.0)) * exp(-max(d - 3.0, 0.0) / 9.0) * smoothstep(0.0, 2.0, d)
            * (0.2 + 0.32 * l.look.y) * l.shade.w;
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
    // the shade: cast by the line, deepest right under it, a little wider
    // than it (a long name is), with no edge of its own
    let w = half_line * mix(0.2, 1.05, rise);
    let across = exp(-pow(abs(u.x) / w, 2.0));
    var down = 0.0;
    if u.y > 0.0 {
        let d = max(u.y - l.shade.x * 0.45, 0.0) / (l.shade.x * 0.7);
        // (past the ends of the line nothing hides the step to the lighter
        // shade above it: it grows from there)
        let under = smoothstep(0.0, 0.4, 1.0 - abs(u.x) / half_line);
        down = l.shade.y * exp(-d * d) * mix(0.5 + 0.5 * smoothstep(0.0, 0.07, u.y), 1.0, under);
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
