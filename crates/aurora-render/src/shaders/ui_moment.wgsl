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
    // where the light on its edge looks, how near the pointer is, then the
    // surface's size (points)
    look: vec4<f32>,
    // what is drawn of the line and round it, and of the spark: the corners
    // (points)
    stage_box: vec4<f32>,
    spark_box: vec4<f32>,
}
@group(0) @binding(0) var<uniform> l: Locals;
// What the pixels of a frame share, worked out once for all of them
// (`fs_table`): a row for each sheet of the northern lights, along the line;
// then the light of the spark's trail, a texel for each step
@group(0) @binding(1) var table: texture_2d<f32>;
@group(0) @binding(2) var table_sampler: sampler;

// the surface wants linear colours
override LINEAR: bool = false;

const TABLE: f32 = 512.0;
const SHEETS: u32 = 3u;
const TRAIL: i32 = 30;

// a place of the surface, in points
fn placed(at: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(at / l.look.zw * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

// a corner of a square, from 0 to 1 (a strip of two triangles)
fn corner(i: u32) -> vec2<f32> {
    return vec2<f32>(f32(i & 1u), f32(i >> 1u));
}

@vertex
fn vs_table(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(corner(i) * 2.0 - 1.0, 0.0, 1.0);
}

@vertex
fn vs_stage(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return placed(mix(l.stage_box.xy, l.stage_box.zw, corner(i)));
}

@vertex
fn vs_spark(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return placed(mix(l.spark_box.xy, l.spark_box.zw, corner(i)));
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
// then violet.
struct Sheet {
    tall: f32,
    gain: f32,
    seed: f32,
    drift: f32,
    scale: f32,
}

fn sheet_of(k: u32) -> Sheet {
    switch k {
        case 0u: { return Sheet(0.14, 1.0, 1.0, 0.05, 1.0); }
        case 1u: { return Sheet(0.2, 0.55, 4.7, -0.035, 0.8); }
        default: { return Sheet(0.1, 0.55, 9.1, 0.06, 1.35); }
    }
}

// how far from the middle a ray of a pixel can leave the line
fn rays_reach() -> f32 {
    return l.stage.w + 0.09;
}

// What a sheet has where a ray leaves the line at `a`, the same all along
// the ray: its fold, its rays, how long they are, and how it is turned.
fn rays_at(k: u32, a: f32) -> vec4<f32> {
    let s = sheet_of(k);
    let time = l.scale.z;
    let turn = a * 13.0 * s.scale + s.seed * 5.0 + time * s.drift * 6.0 + 1.1 * sin(a * 5.0 + s.seed - time * s.drift * 4.0);
    // (some cards' sines go a little under -1, and pow of a negative base is
    // undefined)
    let fold = pow(max(0.5 + 0.5 * sin(turn), 0.0), 2.2);
    let rays = 0.55 * noise(vec2<f32>(a * 46.0 * s.scale + s.seed * 13.0 + time * s.drift * 9.0, time * 0.3 + s.seed))
        + 0.45 * noise(vec2<f32>(a * 105.0 * s.scale + time * s.drift * 14.0, time * 0.45 + s.seed * 2.0));
    let long = noise(vec2<f32>(a * 17.0 * s.scale + s.seed * 3.0 + time * s.drift * 3.0, time * 0.12 + s.seed));
    return vec4<f32>(fold, rays, long, sin(turn * 0.5));
}

@fragment
fn fs_table(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let row = u32(at.y);
    if row < SHEETS {
        return rays_at(row, (at.x / TABLE * 2.0 - 1.0) * rays_reach());
    }
    let f = floor(at.x) / f32(TRAIL - 1);
    if f > 1.0 {
        return vec4<f32>(0.0);
    }
    let w = 1.0 - f;
    return vec4<f32>(mix(vec3<f32>(1.0), aurora(0.18 + f * 0.75), smoothstep(0.0, 0.3, f)) * w * w, 0.0);
}

// The light of a sheet's colours at a pixel, and how much of it there is.
fn sheet(k: u32, x: f32, y: f32, along: f32) -> vec4<f32> {
    let s = sheet_of(k);
    let time = l.scale.z;
    // the rays spread a little as they rise, as seen from below; `a` is
    // where the ray at this pixel leaves the line
    let fan = x / (1.0 + 0.55 * y);
    let a = fan + 0.045 * sin(fan * 7.0 * s.scale + s.seed + time * s.drift * 5.0)
        + 0.036 * y * sin(y * 6.0 + s.seed * 2.0 + time * 0.25);
    let ray = textureSampleLevel(table, table_sampler, vec2<f32>(a / rays_reach() * 0.5 + 0.5, (f32(k) + 0.5) / f32(SHEETS + 1u)), 0.0);
    let fold = ray.x;
    let height = s.tall * (0.35 + 0.55 * fold + 0.75 * ray.z * (0.35 + 0.65 * fold)) * l.stage.x
        * (0.3 + 0.7 * smoothstep(0.0, 0.85, along)) + 0.0001;
    let up = y / height;
    // (nothing is left of it there)
    if up > 6.0 {
        return vec4<f32>(0.0);
    }
    // (a bright hem where it leaves the line)
    let amount = (0.1 + 1.25 * fold) * (0.45 + ray.y) * exp(-pow(up, 1.15) * 1.25) * (1.0 + 1.3 * exp(-y / 0.012)) * s.gain;
    let high = clamp(up / 2.1, 0.0, 1.0);
    let across = clamp(x / l.stage.w * 0.5 + 0.5 + 0.2 * ray.w, 0.0, 1.0);
    let low = mix(vec3<f32>(0.16, 0.95, 0.5), vec3<f32>(0.22, 0.92, 0.8), across);
    let top = mix(vec3<f32>(0.6, 0.3, 0.98), vec3<f32>(0.98, 0.4, 0.72), across);
    var colour = mix(mix(low, vec3<f32>(0.32, 0.5, 1.0), smoothstep(0.05, 0.5, high)), top, smoothstep(0.4, 0.95, high));
    // the gift's colours, one at the line and the other above
    colour = mix(colour, mix(l.first.rgb, l.second.rgb, smoothstep(0.05, 0.9, high)), l.shade.z * 0.86);
    return vec4<f32>(colour, 1.0) * amount;
}

// the northern lights: three sheets, one behind the other. They leave the
// line all along it, as bright as it is there, and nothing goes under it
fn curtain(x: f32, y: f32) -> vec4<f32> {
    let along = clamp(1.0 - abs(x) / (l.stage.w * (1.0 + 0.25 * y)), 0.0, 1.0);
    if along <= 0.0 || l.stage.x <= 0.0 {
        return vec4<f32>(0.0);
    }
    return (sheet(0u, x, y, along) + sheet(1u, x, y, along) + sheet(2u, x, y, along)) * smoothstep(0.0, 0.7, along);
}

// Light laid over what is there, with what it takes from it.
fn laid(added: vec3<f32>, cover: f32, shade: f32) -> vec4<f32> {
    let light = 1.0 - exp(-added * l.stage.z * 1.25);
    let a = 1.0 - (1.0 - shade) * (1.0 - clamp(cover * l.stage.z + max(light.r, max(light.g, light.b)) * 0.32, 0.0, 1.0));
    let c = light + vec3<f32>(0.02, 0.026, 0.062) * a;
    if !LINEAR {
        return vec4<f32>(c, a);
    }
    // the sRGB transfer function, which the surface applies back
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c < vec3<f32>(0.04045)), a);
}

// Specks of light floating up off the line: each wanders on its own, the
// near ones larger, softer and quicker than the far ones.
struct Speck {
    @builtin(position) position: vec4<f32>,
    // from its middle (points), and its size
    @location(0) away: vec2<f32>,
    @location(1) @interpolate(flat) size: f32,
    @location(2) @interpolate(flat) light: vec3<f32>,
}

// how far its light goes, for its size
const SPECK_REACH: f32 = 10.4;

@vertex
fn vs_speck(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32) -> Speck {
    let k = i32(n);
    let time = l.scale.z;
    let unit = l.scale.y;
    let near = lattice(vec2<i32>(k, 3));
    let life = time * (0.022 + 0.03 * near) + lattice(vec2<i32>(k, 2));
    let age = fract(life);
    // somewhere new each time it leaves the line
    let which = vec2<i32>(k, i32(floor(life)));
    let phase = lattice(which + vec2<i32>(100, 0)) * 6.2831853;
    let start = (lattice(which + vec2<i32>(200, 0)) * 2.0 - 1.0) * l.stage.w * 0.82;
    let sway = 0.016 * sin(time * 0.31 + phase) + 0.009 * sin(time * 0.73 + phase * 2.3);
    var at = vec2<f32>(start * (1.0 + 0.2 * age) + sway * (0.3 + age), -age * (0.17 + 0.2 * near) - 0.004 * sin(time * 0.57 + phase));
    // (they give way to the pointer a little, the near ones more)
    at += (l.centre.zw - l.centre.xy) / unit * -0.03 * near;
    let breath = 0.7 + 0.3 * sin(time * (0.5 + 0.6 * near) + phase * 3.0);
    let shown = smoothstep(0.0, 0.14, age) * (1.0 - smoothstep(0.55, 1.0, age)) * breath * (0.85 - 0.4 * near);
    var v: Speck;
    v.size = 1.0 + 1.9 * near * near;
    v.away = (corner(i) * 2.0 - 1.0) * v.size * SPECK_REACH;
    v.light = mix(vec3<f32>(1.0), aurora(lattice(which + vec2<i32>(400, 0))), 0.35) * shown * l.stage.x;
    v.position = placed(l.centre.xy + at * unit + v.away);
    return v;
}

@fragment
fn fs_speck(v: Speck) -> @location(0) vec4<f32> {
    let away = length(v.away) / v.size;
    // (its glow ends where its square does)
    let glow = max(exp(-away / 2.6) - exp(-SPECK_REACH / 2.6), 0.0);
    return laid(v.light * (exp(-away * away) + 0.16 * glow), 0.0, 0.0);
}

@fragment
fn fs_spark(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let px = position.xy / l.scale.x;
    let unit = l.scale.y;
    // the way it goes, as seen from here: from + s * (go + s * turn)
    let from_here = (l.flight.xy - px) / unit;
    let go = 2.0 * (l.bend.xy - l.flight.xy) / unit;
    let turn = (l.flight.xy - 2.0 * l.bend.xy + l.flight.zw) / unit;
    var light = vec3<f32>(0.0);
    for (var k = 0; k < TRAIL; k++) {
        let f = f32(k) / f32(TRAIL - 1);
        let s = l.bend.z - f * 0.34;
        if s < 0.0 {
            break;
        }
        let d = from_here + s * (go + s * turn);
        light += textureLoad(table, vec2<i32>(k, i32(SHEETS)), 0).rgb * (0.000035 / (dot(d, d) + 0.000028 + f * 0.00012));
    }
    light *= 0.115;
    let e = from_here + l.bend.z * (go + l.bend.z * turn);
    light += vec3<f32>(0.00006 / (dot(e, e) + 0.00003)) * 0.7;
    light += vec3<f32>(0.72, 0.86, 1.0) * 0.6 * exp(-abs(e.y) * 420.0) * exp(-abs(e.x) * 18.0);
    // (what little is left of it ends before its box does)
    let inside = min(px - l.spark_box.xy, l.spark_box.zw - px) / unit;
    return laid(light * l.bend.w * smoothstep(0.0, 0.08, min(inside.x, inside.y)), 0.0, 0.0);
}

@fragment
fn fs_stage(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let px = position.xy / l.scale.x;
    let unit = l.scale.y;
    let time = l.scale.z;
    let gain = l.scale.w;
    let rise = l.stage.x;
    let split = min(l.stage.y, 1.0);
    let half_line = l.stage.w;
    let u = (px - l.centre.xy) / unit;
    var light = vec3<f32>(0.0);
    var cover = 0.0;
    if rise > 0.001 {
        let y = -u.y;
        if y > 0.0 {
            let c = curtain(u.x, y);
            light += c.rgb * 0.48 * gain;
            // (they take from what is behind: on a white wall light alone
            // would not show)
            cover += (1.0 - exp(-c.a * 1.2)) * 0.5 * gain;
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
        // a thin rim a little outside it, only where the light falls, and
        // what it sheds
        if d > 0.0 && d < 63.0 {
            let away = (px - l.picture.xy) / half;
            let around = fract((atan2(away.y, away.x) - l.look.x) / 6.2831853 + 0.25);
            let rim = smoothstep(1.2, 1.9, d) * (1.0 - smoothstep(2.4, 3.1, d));
            let shed = exp(-max(d - 3.0, 0.0) / 9.0) * smoothstep(0.0, 2.0, d) * (0.2 + 0.32 * l.look.y);
            light += edge_light(around, vec3<f32>(0.0)) * (rim + shed) * l.shade.w;
        }
    }
    // the shade: cast by the line, deepest right under it, a little wider
    // than it (a long name is), with no edge of its own
    let w = half_line * mix(0.2, 1.05, rise);
    // (nothing is left of it at the sides of the box)
    let side = (l.stage_box.z - l.centre.x) / unit / w;
    let across = max(exp(-u.x * u.x / (w * w)) - exp(-side * side), 0.0) / (1.0 - exp(-side * side));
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
    return laid(light, cover, clamp(shade * l.stage.z, 0.0, 1.0));
}
