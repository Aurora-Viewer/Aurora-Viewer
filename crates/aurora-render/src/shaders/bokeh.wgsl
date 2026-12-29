// Original copyright notices of the code this file ports or follows, from the
// Alchemy sources (indra/):
//   [Alchemy] newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zanibar (highlight gain, spherical aberration)
//   [Alchemy] newview/app_settings/settings_alchemy.xml, the bokeh's options
//     no copyright line in its header
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Zanibar (the bokeh's settings and their defaults)
// Alchemy's changes to these sources: Copyright (C) Alchemy Viewer Project.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

// The discs of the depth of field: a small bright point out of focus is a disc
// of light. A lamp of the grid is hardly brighter than a white wall, so spread
// over its disc its light is lost. Alchemy has the option (its highlight gain:
// a bright sample of the blur's gather counts more), and this follows it for
// what the user gets. How it is drawn is Aurora's: a gather of 60 samples
// misses a lamp of a few pixels in most of its disc, which comes out as grain,
// so each point is drawn as a disc of its own, at half resolution, over the
// blurred image. And an image does not tell a lamp from a pale wall: the scene
// says what is a light (t_lights, object.wgsl `fs_lens_light`: what glows, is
// full bright or belongs to a light prim), so that neither has to be guessed by
// how bright it is. Only a glint is: the sun on water or metal, many times
// brighter than white. Four steps:
//   fs_points   the lights of each tile of half pixels, summed up as one point
//               (its light, middle, circle)
//   vs_far, vs_near, fs_disc   one disc per tile that has one, added up
//   fs_far, fs_near   the sum laid over the blurred fields
// The composite (dof.wgsl) then reads these fields in place of the blurred ones.
// (iris.wgsl is joined before this file.)

struct Bokeh {
    // the opening of the lens (iris.wgsl)
    iris: vec4<f32>,
    // x: how much more a bright point counts, y: the rim (-1 soft .. 1 bright),
    // z: half pixels per tile, w: pixels of the image for each of the window's
    look: vec4<f32>,
    // the lens's circle (iris.wgsl `lens_circle`): scale, near and far ends of the
    // focus, largest
    lens: vec4<f32>,
};

@group(0) @binding(0) var t_a: texture_2d<f32>;
@group(0) @binding(1) var t_b: texture_2d<f32>;
@group(0) @binding(2) var t_c: texture_2d<f32>;
@group(0) @binding(3) var t_full: texture_2d<f32>;
@group(0) @binding(4) var t_lights: texture_2d<f32>;
@group(0) @binding(5) var<uniform> bokeh: Bokeh;

// The light a disc takes: none under the first, all of it from the second, and
// a glint counts no more over the third.
const DIM: f32 = 0.08;
const LIT: f32 = 0.5;
const BRIGHT: f32 = 8.0;
// A lamp over a background as pale as itself is really far brighter: its disc is
// this many times as bright as what is around it, up to `LIFTED` times itself.
const LIFT: f32 = 1.6;
const LIFTED: f32 = 3.0;
// A glint is no lamp: the highlights count for this much of theirs.
const GLINT: f32 = 0.6;
// How far around a point it is looked at what it stands among (half pixels of the
// window): farther than its own blur, whose grain would show in the disc.
const AROUND: f32 = 100.0;
// How much the colour of a pixel beside a lamp, which holds none of its light,
// counts in the lamp's.
const BESIDE: f32 = 0.02;
// How far apart two colours of the same brightness are to be of two things.
const UNLIKE: f32 = 0.3;
// How much a disc hides what is behind it at most (`through`): 1 - e^-3.
const FULL: f32 = 3.0;

fn largest(c: vec3<f32>) -> f32 {
    return max(max(c.r, c.g), c.b);
}

@vertex
fn vs_whole(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((vi << 1u) & 2u) * 2.0 - 1.0, f32(vi & 2u) * 2.0 - 1.0, 0.0, 1.0);
}

struct Points {
    // their colour, and how much light they are: its sum over their pixels
    @location(0) color: vec4<f32>,
    // their middle (half pixels from the tile's corner), their circle (pixels
    // of the image, positive in front of the focus), how far they go around
    // their middle (half pixels), -1 less that where no light was found but
    // beside a lamp
    @location(1) place: vec4<f32>,
};

// How much of the highlights' gain what is a light by `much` (0 to 1) has: the
// gain of as much less highlights. A share of the gain itself is still hundreds
// of times the light: what is hardly a light was as bright a disc as a lamp.
fn share(much: f32) -> f32 {
    return (pow(1.0 + bokeh.look.x, much) - 1.0) / bokeh.look.x;
}

// Whether the half pixel `px`, of circle `own` behind the focus, touches
// something well in front of it.
fn beside_nearer(px: vec2<i32>, own: f32) -> bool {
    let last = vec2<i32>(textureDimensions(t_a)) - 1;
    var nearest = own;
    for (var i = 0; i < 4; i++) {
        let way = select(vec2<i32>(0, 1), vec2<i32>(1, 0), i < 2) * (2 * (i & 1) - 1);
        nearest = max(nearest, textureLoad(t_a, clamp(px + way, vec2<i32>(0), last), 0).a);
    }
    return nearest > 0.6 * own;
}

// The place in t_lights, of the scene's own size, of the half pixel `px`.
fn in_scene(px: vec2<i32>) -> vec2<i32> {
    let share = (vec2<f32>(px) * 2.0 + 1.0) / vec2<f32>(textureDimensions(t_full));
    return vec2<i32>(share * vec2<f32>(textureDimensions(t_lights)));
}

// The scene's light in the four pixels of the half pixel `px`, or right beside
// them, as a thin one falls between the pixels of its mask: how much there is one,
// how bright the own light of an emissive face is, and 1 over the distance of the
// nearest, then of the nearest faint one (`fs_lens_light`).
fn lamp_at(px: vec2<i32>) -> vec4<f32> {
    let at = in_scene(px);
    let last = vec2<i32>(textureDimensions(t_lights)) - 1;
    var lamp = vec4<f32>(0.0);
    for (var i = 0; i < 9; i++) {
        let q = clamp(at + vec2<i32>(i % 3, i / 3) - 1, vec2<i32>(0), last);
        lamp = max(lamp, textureLoad(t_lights, q, 0));
    }
    return lamp;
}

// How much of the scene's light is in the pixel `px` of the image itself.
fn lamp_in(px: vec2<i32>) -> f32 {
    let share = (vec2<f32>(px) + 0.5) / vec2<f32>(textureDimensions(t_full));
    let lamp = textureLoad(t_lights, vec2<i32>(share * vec2<f32>(textureDimensions(t_lights))), 0);
    return max(lamp.r, smoothstep(DIM, LIT, lamp.g));
}

// Around the half pixel `at`: how bright it is, blurred (t_b), and how much of it
// is lights.
fn around_it(at: vec2<f32>) -> vec2<f32> {
    let last = vec2<i32>(textureDimensions(t_b)) - 1;
    let last_lit = vec2<i32>(textureDimensions(t_lights)) - 1;
    var sum = vec2<f32>(0.0);
    for (var i = 0; i < 16; i++) {
        let a = f32(i) * 2.39996323;
        let r = sqrt((f32(i) + 0.5) / 16.0) * AROUND * bokeh.look.w;
        let px = clamp(vec2<i32>(at + vec2<f32>(cos(a), sin(a)) * r), vec2<i32>(0), last);
        sum.x += clamp(largest(textureLoad(t_b, px, 0).rgb), 0.0, BRIGHT);
        let lamp = textureLoad(t_lights, min(in_scene(px), last_lit), 0);
        sum.y += max(lamp.r, smoothstep(DIM, LIT, lamp.g));
    }
    return max(sum / 16.0, vec2<f32>(1e-4, 0.0));
}

// t_a: the half-resolution image and its circles, t_b: its far field once
// blurred. t_full: the image itself.
@fragment
fn fs_points(@builtin(position) clip: vec4<f32>) -> Points {
    let tile = i32(bokeh.look.z);
    let base = vec2<i32>(clip.xy) * tile;
    let size = vec2<i32>(textureDimensions(t_a));
    let last = vec2<i32>(textureDimensions(t_full)) - 1;
    // behind the focus, then in front of it: the side with the most light is
    // kept, a tile of a few pixels rarely having both
    var color: array<vec3<f32>, 2>;
    var place: array<vec3<f32>, 2>;
    var light: array<f32, 2>;
    var most: array<f32, 2>;
    var wide: array<f32, 2>;
    var held: array<f32, 2>;
    var around = vec2<f32>(0.0);
    for (var i = 0; i < tile * tile; i++) {
        let at = vec2<i32>(i % tile, i / tile);
        let px = base + at;
        if (any(px >= size)) {
            continue;
        }
        let s = textureLoad(t_a, px, 0);
        // (written so that what is not a number is left out)
        if (!(largest(s.rgb) > DIM * 0.25 && s.r + s.g + s.b < 65504.0)) {
            continue;
        }
        // The circle of a light is its own: that of the image is the one of what is
        // behind a lamp of glass, or of what is before a lamp seen past its edge.
        // (Of a faint one alone, its own too; with another behind it, that one's.)
        let lamp = lamp_at(px);
        let near = select(lamp.w, lamp.z, lamp.z > 0.0);
        let marked = near > 0.0;
        let away = 1.0 / max(near, 1e-5);
        let own = select(s.a, lens_circle(away, bokeh.lens.x, bokeh.lens.y, bokeh.lens.z, bokeh.lens.w), marked);
        let circle = abs(own) / bokeh.look.w;
        if (!(circle > 1.5)) {
            continue;
        }
        if (marked) {
            if (s.a > own + max(1.5 * bokeh.look.w, 0.2 * abs(own))) {
                continue;
            }
        } else if (own < 0.0 && beside_nearer(px, own)) {
            // The pixels right past the outline of what is in front hold some of its
            // colour (antialiased) with the distance of what is behind it: a bright
            // hair or shoulder had a row of discs behind it.
            continue;
        }
        let side = select(0, 1, own > 0.0);
        if (around.x == 0.0) {
            around = around_it(vec2<f32>(base) + 0.5 * bokeh.look.z);
        }
        // (a full bright room or sky dome is no lamp: its discs, all over the
        // image, would add up to what is there already)
        let apart = 1.0 - smoothstep(0.45, 0.75, around.y);
        // (and a bright panel is as bright as it is drawn: a lamp alone among
        // pale things is not)
        let alone = 1.0 - smoothstep(0.05, 0.2, around.y);
        let blurred = smoothstep(1.5, 4.0, circle);
        // Its pixels of the image: a lamp of two or three is lost in the mean of
        // four, more or less as it falls between them.
        for (var j = 0; j < 4; j++) {
            // (its alpha is its glow: what glows without a face of its own, as
            // particles do, is in no mask)
            let here = min(px * 2 + vec2<i32>(j & 1, j >> 1u), last);
            let c = textureLoad(t_full, here, 0);
            let peak = largest(c.rgb);
            if (!(peak > DIM && c.r + c.g + c.b < 65504.0)) {
                continue;
            }
            // (its light, not how bright it is: a lamp between pixels has as much)
            let lit = min(peak, BRIGHT);
            // (faint glass is as much of a light: how faint is in its colour)
            let shines = max(smoothstep(0.05, 0.3, lamp.x), smoothstep(0.4, 0.8, lamp.y / peak));
            let known = max(shines, smoothstep(0.02, 0.1, c.a)) * apart * smoothstep(DIM, LIT, peak);
            let glint = GLINT * smoothstep(4.0, 10.0, min(peak, 64.0) / around.x) * smoothstep(1.0, 2.0, peak);
            let w = 0.25 * lit * blurred * share(max(known, glint));
            // Its colour is that of the lamp's own pixels. Those beside it are
            // looked at for the light of a thin one, which falls between the
            // pixels of its mask, but a bright sky there is none: a small amber
            // lamp before it had a disc of its blue.
            let in_mask = lamp_in(here);
            let its = max(max(in_mask, smoothstep(0.02, 0.1, c.a)), smoothstep(1.0, 2.0, peak / around.x));
            color[side] += c.rgb * (w / peak) * mix(BESIDE, 1.0, its);
            // (faint glass is a lamp as well, whatever is beside it)
            held[side] = max(held[side], select(its, 1.0, in_mask > 0.05));
            place[side] += vec3<f32>(vec2<f32>(at) + 0.5, own) * w;
            light[side] += w;
            wide[side] += dot(vec2<f32>(at) + 0.5, vec2<f32>(at) + 0.5) * w;
            if (w > 0.0) {
                most[side] = max(most[side], lit * mix(1.0, clamp(LIFT * around.x / lit, 1.0, LIFTED), known * alone));
            }
        }
    }
    let side = select(0, 1, light[1] > light[0]);
    let w = light[side];
    var o: Points;
    if (w > 0.0) {
        // their hue, as bright as the brightest: the others hold a part of a lamp
        o.color = vec4<f32>(color[side] * (most[side] / max(largest(color[side]), 1e-6)), w);
        let middle = place[side] / w;
        // (half the side of a square whose points are as far from its middle)
        let half_side = sqrt(max(wide[side] / w - dot(middle.xy, middle.xy), 0.0) * 1.5);
        // (negative where only what is beside a lamp was found: `disc` looks at the
        // lamp whether this is a part of it)
        o.place = vec4<f32>(middle, select(half_side, -1.0 - half_side, held[side] < 0.25));
    }
    return o;
}

struct Disc {
    @builtin(position) clip: vec4<f32>,
    // from the disc's middle (half pixels)
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) light: vec4<f32>,
    // its radius (half pixels), its circle as the image has it, how much of
    // the lens's bright rim it shows, and half the width of its edge
    @location(2) @interpolate(flat) size: vec4<f32>,
};

// Whether two colours are of two things: how bright each is does not count.
fn unlike(a: vec3<f32>, b: vec3<f32>) -> bool {
    return largest(abs(a / max(largest(a), 1e-6) - b / max(largest(b), 1e-6))) > UNLIKE;
}

// t_a and t_b: the points and their places. t_c: the half-resolution image.
fn disc(vi: u32, tile_index: u32, side: f32) -> Disc {
    let tiles = textureDimensions(t_a);
    let tile = vec2<i32>(vec2<u32>(tile_index % tiles.x, tile_index / tiles.x));
    let color = textureLoad(t_a, tile, 0);
    let place = textureLoad(t_b, tile, 0);
    var o: Disc;
    if (color.a <= 0.0 || place.z * side <= 0.0) {
        // no disc: a square with no surface
        o.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return o;
    }
    let radius = max(abs(place.z) * 0.5, 0.5);
    let area = 3.14159265 * radius * radius * bokeh.iris.w;
    // Its light over its disc. Up to `FULL`, or a strong lamp's soft edge would
    // be a hard one: that much hides all but a twentieth of what is behind. Up
    // to that with the tiles around: a lamp on the border of four is one lamp,
    // and its disc must not change as it goes from one to the next.
    var around = 0.0;
    var most = 0.0;
    var apart = 0.0;
    // (of the lamps right beside a tile that holds none itself: one it is a part
    // of, and one it is not)
    let beside = place.w < 0.0;
    var kin = false;
    var stranger = false;
    for (var i = 0; i < 9; i++) {
        let other = tile + vec2<i32>(i % 3, i / 3) - 1;
        if (any(other < vec2<i32>(0)) || any(other >= vec2<i32>(tiles))) {
            continue;
        }
        let at = textureLoad(t_b, other, 0);
        if (at.z * side <= 0.0) {
            continue;
        }
        let light = textureLoad(t_a, other, 0);
        if (beside != (at.w < 0.0)) {
            let differs = unlike(light.rgb, color.rgb);
            kin = kin || !differs;
            stranger = stranger || differs;
            // what is beside this lamp and of another colour takes no part in it
            if (differs) {
                continue;
            }
        }
        let way = vec2<f32>(other - tile) * bokeh.look.z + at.xy - place.xy;
        around += light.a;
        apart += light.a * dot(way, way);
        most = max(most, largest(light.rgb));
    }
    if (beside && stranger && !kin) {
        o.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return o;
    }
    let spread = bokeh.look.x / area;
    let amount = spread * color.a * FULL / (spread * around + FULL);
    let corner = vec2<f32>(f32((0x32u >> vi) & 1u), f32((0x2cu >> vi) & 1u)) * 2.0 - 1.0;
    // The edge of a lamp's disc is as wide as the lamp. A lamp over several
    // tiles is several discs side by side: with an edge each as wide as its part
    // of it, they add up to one; with clean ones, they showed as many outlines.
    let edge = max(select(place.w, -1.0 - place.w, beside), 0.5);
    let at = corner * (radius + edge + 1.0);
    let half_size = vec2<f32>(textureDimensions(t_c));
    let uv = (vec2<f32>(tile) * bokeh.look.z + place.xy + at) / half_size;
    o.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.at = at;
    // (as bright as the lamp it holds an edge of; another one is no twice as
    // bright, or a dim lamp beside a strong one would be as strong)
    o.light = vec4<f32>(color.rgb * min(most / largest(color.rgb), 2.0), amount);
    // A lamp nearly as large as its disc is many of them side by side: its rim
    // is lost in their middle, where each had drawn its own.
    let large = sqrt(apart / max(around, 1e-6)) / radius;
    o.size = vec4<f32>(radius, place.z, 1.0 - smoothstep(0.12, 0.35, large), edge);
    return o;
}

@vertex
fn vs_far(@builtin(vertex_index) vi: u32, @builtin(instance_index) i: u32) -> Disc {
    return disc(vi, i, -1.0);
}

@vertex
fn vs_near(@builtin(vertex_index) vi: u32, @builtin(instance_index) i: u32) -> Disc {
    return disc(vi, i, 1.0);
}

// How much of a disc of circle `circle` the surface of circle `own` lets be seen
// (both pixels of the image, positive in front of the focus). What is well in
// front of the point hides it: a sharp subject, a wall half as blurred. What is
// itself blurred in front of the focus is laid over the far field later.
fn seen(own: f32, circle: f32) -> f32 {
    if (circle > 0.0) {
        return 1.0 - smoothstep(1.1, 1.6, own / circle);
    }
    return select(smoothstep(0.2, 0.6, own / circle), 1.0, own > 2.0 * bokeh.look.w);
}

@fragment
fn fs_disc(in: Disc) -> @location(0) vec4<f32> {
    let r = length(in.at);
    let edge = in.size.x * iris_edge(bokeh.iris, atan2(in.at.y, in.at.x));
    let inside = clamp((edge - r) / (2.0 * in.size.w) + 0.5, 0.0, 1.0);
    if (inside <= 0.0) {
        return vec4<f32>(0.0);
    }
    let u = min(r / edge, 1.0);
    let rim = bokeh.look.y;
    // a soft edge lets what is behind through; a bright one is a ring of light
    // on an even disc, a little darker inside
    let soft = mix(1.0, 1.0 - u * u, max(-rim, 0.0));
    let ring = 1.0 + max(rim, 0.0) * in.size.z * (1.6 * smoothstep(0.78, 0.96, u) - 0.5);
    let own = textureLoad(t_c, vec2<i32>(in.clip.xy), 0).a;
    let a = in.light.a * inside * soft * seen(own, in.size.y);
    return vec4<f32>(in.light.rgb * (ring * a), a);
}

// The sum of the discs (t_b) over a field, as one layer: their mean colour,
// hiding what is behind the more the more of them there are. So a disc is as
// bright as its lamp at most, and where two cross they are brighter than each.
struct Layer {
    light: vec3<f32>,
    through: f32,
};

fn layer(px: vec2<i32>) -> Layer {
    let sum = textureLoad(t_b, px, 0);
    let through = exp(-sum.a);
    return Layer(sum.rgb * ((1.0 - through) / max(sum.a, 1e-5)), through);
}

// t_a: the blurred far field (its alpha is how blurred it is: kept).
@fragment
fn fs_far(@builtin(position) clip: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(clip.xy);
    let far = textureLoad(t_a, px, 0);
    let discs = layer(px);
    return vec4<f32>(far.rgb * discs.through + discs.light, far.a);
}

// t_a: the blurred near field, premultiplied.
@fragment
fn fs_near(@builtin(position) clip: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(clip.xy);
    let near = textureLoad(t_a, px, 0);
    let discs = layer(px);
    return vec4<f32>(near.rgb * discs.through + discs.light, 1.0 - (1.0 - near.a) * discs.through);
}
