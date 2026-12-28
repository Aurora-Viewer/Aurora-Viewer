// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   newview/app_settings/shaders/class1/deferred/cofF.glsl,
//   newview/pipeline.cpp, newview/pipeline.h
//     Copyright (C) 2007-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zanibar (shaped aperture, spherical aberration)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Depth of field. The circle of confusion follows Firestorm's
// (LLPipeline::renderDoF and deferred/cofF.glsl, LGPL 2.1, Copyright (C)
// Linden Research, Inc. and the Firestorm project): a thin lens of the
// camera's focal length and f-number focused at a distance, its blur disk
// measured in pixels of the image. The blur itself is Aurora's: at half
// resolution, the far field and the near field gathered apart (a gather
// that only takes samples whose own disk reaches the pixel, so a sharp
// subject never smears into the blurred background), the near field
// spread over what is behind it from a dilated tile map of its blur, then
// both laid over the sharp image at full resolution. The disk has the shape
// of the lens's opening and its rim (iris.wgsl, joined before this file), as
// Alchemy's; its small bright points are drawn apart (bokeh.wgsl).

@group(0) @binding(0) var t_a: texture_2d<f32>;
@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var t_b: texture_2d<f32>;
@group(0) @binding(3) var t_c: texture_2d<f32>;
@group(0) @binding(4) var samp: sampler;

struct Dof {
    inv_proj: mat4x4<f32>,
    // coc scale (pixels for (s - z) / z), focus distance (m), largest
    // blur (full-resolution pixels), samples of the gather
    lens: vec4<f32>,
    // full width, height, half width, height
    sizes: vec4<f32>,
    // tile width, height, debug view, a cut-out photo (cutout.rs: the
    // alpha holds what shows through)
    tiles: vec4<f32>,
    // focus peaking: colour, w 1 when on
    peak: vec4<f32>,
    // x: the far end of the sharp zone (m), lens.y its near end;
    // y: the image's pixels for each of the window's (1 in the window, 3
    // in a photo drawn at three times its rows). The circles too small to
    // be drawn are told in the window's pixels: told in the image's, a
    // photo blurred what its viewfinder had shown sharp;
    // z: the tiles around each one its near blur is looked for in;
    // w: the lens's rim (iris_light)
    band: vec4<f32>,
    // the lens's opening (iris_edge)
    iris: vec4<f32>,
};
@group(0) @binding(5) var<uniform> dof: Dof;

const TILE: i32 = 16;
const GOLDEN_ANGLE: f32 = 2.39996323;
// The circle told of a cut-out photo's empty pixels: as sharp as none, and
// no surface's (`coc_at` sees to it; a half float holds it exactly).
const EMPTY: f32 = -0.0009765625;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_dof(@builtin(vertex_index) vi: u32) -> Out {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: Out;
    o.clip = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, 1.0 - y);
    return o;
}

// Distance along the view axis of a depth value (reverse-Z, any projection).
fn view_depth(d: f32, uv: vec2<f32>) -> f32 {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let p = dof.inv_proj * ndc;
    if (abs(p.w) < 1e-9) {
        return 1e9;
    }
    return max(-p.z / p.w, 1e-3);
}

// Signed circle of confusion in full-resolution pixels: positive in front of
// the focus plane (cofF.glsl's calc_cof: |s - z| / z * f^2 / (N (s - f)),
// divided by the magnification and by a pixel's size at the focus distance).
// That is k (1/z - 1/s), k = scale * s the same at any focus: with a sharp
// zone from s to band.x (group focus), s is the zone's nearer end for a
// point in front of it, its farther end for one behind, z itself inside.
fn coc(z: f32) -> f32 {
    let s = clamp(z, dof.lens.y, max(dof.band.x, dof.lens.y));
    let c = dof.lens.x * dof.lens.y * (s - z) / (z * s);
    return clamp(c, -dof.lens.z, dof.lens.z);
}

fn coc_at(px: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(t_depth));
    let p = clamp(px, vec2<i32>(0), size - vec2<i32>(1));
    let d = textureLoad(t_depth, p, 0);
    let cutout = dof.tiles.w > 0.5;
    if (cutout && d <= 0.0) {
        // a cut-out photo's empty pixel: sharp, so that its black never
        // blurs into a subject behind the focus
        return EMPTY;
    }
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(size);
    let c = coc(view_depth(d, uv));
    // a surface with that circle or one a half float rounds to it: sharp
    // too, and not empty
    return select(c, 0.0, cutout && abs(c) < -2.0 * EMPTY);
}

// Half resolution: the circle of the nearest of four pixels (in
// full-resolution pixels: an edge belongs to what is in front, whose
// antialiased colour it holds), and the colour of those on its side of the
// focus, the blurrier counting more: a sharp edge never tints the blur
// around it.
@fragment
fn fs_setup(in: Out) -> @location(0) vec4<f32> {
    let base = vec2<i32>(in.clip.xy) * 2;
    let size = vec2<i32>(textureDimensions(t_a));
    var cols: array<vec3<f32>, 4>;
    var cocs: array<f32, 4>;
    var c = 0.0;
    for (var i = 0; i < 4; i++) {
        let px = clamp(base + vec2<i32>(i & 1, i >> 1u), vec2<i32>(0), size - vec2<i32>(1));
        cols[i] = textureLoad(t_a, px, 0).rgb;
        cocs[i] = coc_at(px);
        if (i == 0 || cocs[i] > c) {
            c = cocs[i];
        }
    }
    var rgb = vec3<f32>(0.0);
    var w = 0.0;
    for (var i = 0; i < 4; i++) {
        let side = select(max(-cocs[i], 0.0), max(cocs[i], 0.0), c > 0.0);
        let wk = side + 1e-3;
        rgb += cols[i] * wk;
        w += wk;
    }
    return vec4<f32>(rgb / w, c);
}

// Tiles of TILE x TILE half pixels: the largest near blur in each.
@fragment
fn fs_tiles(in: Out) -> @location(0) vec4<f32> {
    let base = vec2<i32>(in.clip.xy) * TILE;
    let size = vec2<i32>(textureDimensions(t_a));
    var m = 0.0;
    for (var y = 0; y < TILE; y++) {
        for (var x = 0; x < TILE; x++) {
            let px = base + vec2<i32>(x, y);
            if (px.x < size.x && px.y < size.y) {
                m = max(m, textureLoad(t_a, px, 0).a);
            }
        }
    }
    return vec4<f32>(m, 0.0, 0.0, 1.0);
}

// The near blur of the tile and of those around it that reach it: how far a
// blurred foreground reaches over what surrounds it. As many tiles away as
// the largest blur asks (the neighbours alone cut a circle over 16 pixels
// short), each counted only as far as its own blur goes: a small blur makes
// no pixel gather for nothing.
@fragment
fn fs_dilate(in: Out) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.clip.xy);
    let size = vec2<i32>(textureDimensions(t_a));
    let around = i32(dof.band.z);
    var m = 0.0;
    for (var y = -around; y <= around; y++) {
        for (var x = -around; x <= around; x++) {
            let q = p + vec2<i32>(x, y);
            if (any(q < vec2<i32>(0)) || any(q >= size)) {
                continue;
            }
            let near = textureLoad(t_a, q, 0).r;
            // the half pixels between the two tiles, less the half tile over
            // which the gather smooths this map
            let gap = (f32(max(abs(x), abs(y))) - 1.5) * f32(TILE);
            if (near * 0.5 > gap) {
                m = max(m, near);
            }
        }
    }
    return vec4<f32>(m, 0.0, 0.0, 1.0);
}

fn noise(p: vec2<f32>) -> f32 {
    // interleaved gradient noise: the spiral turns from pixel to pixel
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

struct Fields {
    // what is behind the near field: the far field, its alpha how blurred it
    // is; a sharp pixel's own colour (0); under a blurred foreground, what
    // shows past its edge (0). Below 0, how empty a cut-out photo is there
    @location(0) far: vec4<f32>,
    // premultiplied
    @location(1) near: vec4<f32>,
};

// How much a surface in front of the focus, its circle `c` in pixels of the
// window, is drawn by its blur and no longer by its sharp image.
fn near_blurred(c: f32) -> f32 {
    let f = smoothstep(2.0, 4.0, c);
    return max(f, smoothstep(0.25, 0.6, f));
}

// How many times a surface's circle one in front of it has at least.
const NEARER: f32 = 1.05;

// How much what has the circle `c` is in front of a surface that has `c0`,
// itself in front of the focus. Told from a small difference on: taken for
// that surface, it is gathered over its smaller disk, and the light changed
// at once where the circle does.
fn in_front(c: f32, c0: f32) -> f32 {
    return smoothstep(NEARER, 1.3, c / c0);
}

// Half resolution: the far and near fields. Two disks (Vogel spirals) are
// gathered. The pixel's own, as large as its own circle: the far field behind
// the focus; in front of it, its surface and what shows past that surface's
// edge. Then the one of what is in front of the pixel, as large as the near
// blur around it. Gathered over the larger of the two, the far background
// showed through a surface before it, wherever a blurred foreground was near.
@fragment
fn fs_blur(in: Out) -> Fields {
    let half = dof.sizes.zw;
    let center = textureLoad(t_a, vec2<i32>(in.clip.xy), 0);
    let c0 = center.a * 0.5;
    // (the map holds whole tiles, more than the image unless its size is a
    // multiple of theirs: read at the pixel's own tile, not at its uv)
    let tile = textureSampleLevel(t_b, samp, in.clip.xy / (dof.tiles.xy * f32(TILE)), 0.0).r * 0.5;
    let px = dof.band.y;
    let own = abs(c0);
    let before = min(tile, dof.lens.z * 0.5);
    let blurred = near_blurred(center.a / px);
    let gather_far = c0 < 0.0 && own >= 0.5 * px;
    let gather_own = blurred > 0.0;
    // (what is in front of the pixel's own surface has a larger circle)
    let gather_near = before >= 0.5 * px && before > c0 * NEARER;
    var o: Fields;
    // alpha of the far field: how blurred it is here (the composite leaves
    // out what is sharp, so no sharp edge spreads with the upsampling)
    let cutout = dof.tiles.w > 0.5;
    let far_a = select(smoothstep(0.5, 1.5, -c0 / px), -1.0, cutout && center.a == EMPTY);
    if (!gather_far && !gather_own && !gather_near) {
        o.far = vec4<f32>(center.rgb, far_a);
        o.near = vec4<f32>(0.0);
        return o;
    }
    let n = i32(dof.lens.w);
    let turn = noise(in.clip.xy) * 6.2831853;
    // the pixel's own surface, or the far field
    var mine = vec3<f32>(0.0);
    var mine_w = 0.0;
    // what is well behind that surface, sharp or nearly, seen past its edge
    var back = vec3<f32>(0.0);
    var back_w = 0.0;
    var back_seen = 0.0;
    var back_empty = 0.0;
    // what is in front of it
    var near = vec3<f32>(0.0);
    var near_w = 0.0;
    var cover = 0.0;
    // (a near disk's rim is a pixel wide, half of it past its radius)
    let reach = before + 0.5;
    let area = reach * reach / f32(n);
    let last = vec2<i32>(half) - vec2<i32>(1);
    for (var i = 0; i < n; i++) {
        let out = sqrt((f32(i) + 0.5) / f32(n));
        let a = f32(i) * GOLDEN_ANGLE + turn;
        // The disk drawn in to the lens's opening. A pixel gathers what a point
        // sends it: seen from the pixel, the opening is turned half around.
        let dir = vec2<f32>(cos(a), sin(a)) * (out * iris_edge(dof.iris, a + 3.14159265));
        // whole texels: a filtered sample would blend a sharp edge's circle
        // with the background's and carry its colour into the blur
        if (gather_far) {
            let q = clamp(vec2<i32>(floor(in.clip.xy + dir * own)), vec2<i32>(0), last);
            let s = textureLoad(t_a, q, 0);
            // a sample counts when its own disk reaches this pixel
            let sf = max(-s.a * 0.5, 0.0);
            let wf = clamp(sf - out * own + 1.0, 0.0, 1.0) * iris_light(dof.band.w, min(out * own / max(sf, 0.5), 1.0));
            mine += s.rgb * wf;
            mine_w += wf;
        }
        if (gather_own) {
            let q = clamp(vec2<i32>(floor(in.clip.xy + dir * own)), vec2<i32>(0), last);
            let s = textureLoad(t_a, q, 0);
            let sn = max(s.a * 0.5, 0.0);
            // Told apart by their circles: a larger one is in front of this
            // surface (gathered below), a far smaller one well behind it. What
            // is between counts alike, whatever its circle: a narrow gap
            // between two surfaces was a dark crease.
            let front = in_front(sn, c0);
            let clear = 1.0 - smoothstep(0.1, 0.4, sn / c0);
            let w = 1.0 - front - clear;
            mine += s.rgb * w;
            mine_w += w;
            // the nearest counts the most, for the share seen of it all: what
            // is hidden right behind an edge looks like what is right past it
            let empty = cutout && s.a == EMPTY;
            let wb = select(clear * (1.0 - out) * (1.0 - out), 0.0, empty);
            back += s.rgb * wb;
            back_w += wb;
            back_seen += clear;
            back_empty += select(0.0, clear, empty);
        }
        if (gather_near) {
            let q = clamp(vec2<i32>(floor(in.clip.xy + dir * reach)), vec2<i32>(0), last);
            let s = textureLoad(t_a, q, 0);
            let sn = max(s.a * 0.5, 0.0);
            let wn = clamp(sn - out * reach + 0.5, 0.0, 1.0);
            // its light spread over its disk: the share that falls here (only
            // what is really out of focus covers what is behind it)
            var e = wn / max(sn * sn, 1.0) * smoothstep(1.0, 2.0, sn / px) * iris_light(dof.band.w, min(out * reach / max(sn, 0.5), 1.0));
            if (c0 > 0.0) {
                e *= in_front(sn, c0);
            }
            near += s.rgb * e;
            near_w += e;
            cover += e * area;
        }
    }
    o.far = vec4<f32>(select(center.rgb, mine / mine_w, gather_far && mine_w > 0.0), far_a);
    // The pixel's own surface, in front of the focus: its light over its
    // disk, less the part of the disk past its edge, where what is behind
    // shows. That is hidden here, and taken from what is seen around: the
    // foreground so fades across its silhouette as it does past it. Full up
    // to there, its outline was a line in the middle of its blur.
    var surface = vec4<f32>(0.0);
    if (gather_own) {
        let rgb = select(center.rgb, mine / mine_w, mine_w > 0.0);
        let past = select(rgb, back / back_w, back_w > 0.0);
        let seen = back_seen / f32(n);
        let empty = back_empty / f32(n);
        surface = vec4<f32>(rgb * (1.0 - seen) + past * (seen - empty), 1.0 - empty) * blurred;
        let hollow = back_empty / max(back_seen, 1e-4);
        o.far = vec4<f32>(past * (1.0 - hollow), -hollow);
    }
    // What is in front of it over it. Premultiplied: the bilinear upsampling
    // then never darkens its edge.
    let alpha = clamp(cover, 0.0, 1.0);
    let front = vec4<f32>(select(vec3<f32>(0.0), near / near_w, near_w > 0.0) * alpha, alpha);
    o.near = front + surface * (1.0 - alpha);
    return o;
}

// Focus peaking (the photo viewfinder's manual focus): where the image is
// sharp, its edges painted in the peaking colour, by the contrast of the
// sharp image around the pixel.
fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn peaking(col: vec3<f32>, sharp: vec3<f32>, px: vec2<i32>, c: f32) -> vec3<f32> {
    if (dof.peak.w < 0.5 || abs(c) >= 1.0) {
        return col;
    }
    let last = vec2<i32>(textureDimensions(t_a)) - vec2<i32>(1);
    let l = luma(textureLoad(t_a, clamp(px - vec2<i32>(1, 0), vec2<i32>(0), last), 0).rgb);
    let r = luma(textureLoad(t_a, clamp(px + vec2<i32>(1, 0), vec2<i32>(0), last), 0).rgb);
    let u = luma(textureLoad(t_a, clamp(px - vec2<i32>(0, 1), vec2<i32>(0), last), 0).rgb);
    let d = luma(textureLoad(t_a, clamp(px + vec2<i32>(0, 1), vec2<i32>(0), last), 0).rgb);
    let g = length(vec2<f32>(r - l, d - u)) / (luma(sharp) + 0.05);
    let edge = smoothstep(0.3, 0.7, g) * (1.0 - smoothstep(0.5, 1.0, abs(c)));
    return mix(col, dof.peak.rgb * max(1.5, luma(col) * 1.5), edge);
}

// Full resolution: the sharp image, the far field where the pixel is
// behind the focus, then the near field over both.
@fragment
fn fs_composite(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let sharp = textureLoad(t_a, px, 0);
    let c = coc_at(px);
    // the far field around: a bilinear filter that leaves out its sharp texels
    let half_size = vec2<i32>(textureDimensions(t_b));
    let hp = in.uv * vec2<f32>(half_size) - 0.5;
    let h0 = vec2<i32>(floor(hp));
    let fr = hp - floor(hp);
    var far = vec3<f32>(0.0);
    var far_w = 0.0;
    for (var i = 0; i < 4; i++) {
        let o = vec2<i32>(i & 1, i >> 1u);
        let q = clamp(h0 + o, vec2<i32>(0), half_size - vec2<i32>(1));
        let s = textureLoad(t_b, q, 0);
        let bw = select(1.0 - fr.x, fr.x, o.x == 1) * select(1.0 - fr.y, fr.y, o.y == 1);
        far += s.rgb * bw * max(s.a, 0.0);
        far_w += bw * max(s.a, 0.0);
    }
    // four bilinear taps around: the gather's grain smoothed out, and what is
    // behind where it leaves some uncovered
    let texel = 1.0 / vec2<f32>(half_size);
    var near = vec4<f32>(0.0);
    var behind = vec4<f32>(0.0);
    var behind_w = 1e-5;
    for (var i = 0; i < 4; i++) {
        let o = vec2<f32>(select(-0.75, 0.75, (i & 1) == 1), select(-0.75, 0.75, (i >> 1u) == 1));
        let s = textureSampleLevel(t_c, samp, in.uv + o * texel, 0.0);
        near += 0.25 * s;
        behind += textureSampleLevel(t_b, samp, in.uv + o * texel, 0.0) * (1.0 - s.a);
        behind_w += 1.0 - s.a;
    }
    var col = sharp.rgb;
    if (far_w > 1e-4) {
        col = mix(sharp.rgb, far / far_w, smoothstep(1.0, 3.0, -c / dof.band.y));
    }
    // the near field over both, spread over its surroundings. A blurred
    // foreground's own sharp image is no longer there: where the near field
    // does not cover it whole, at its silhouette, what is behind it shows
    let left = 1.0 - near.a;
    var blurred = near_blurred(c / dof.band.y);
    if (near.a > 0.02 && left > 0.02) {
        // the pixel right past the silhouette too: antialiased, it holds some
        // of the foreground's colour
        let beside = max(max(coc_at(px - vec2<i32>(1, 0)), coc_at(px + vec2<i32>(1, 0))),
            max(coc_at(px - vec2<i32>(0, 1)), coc_at(px + vec2<i32>(0, 1))));
        blurred = max(blurred, near_blurred(beside / dof.band.y));
    }
    let past = min(max(blurred - near.a, 0.0), left);
    behind /= behind_w;
    col = near.rgb + behind.rgb * past + col * (left - past);
    col = peaking(col, sharp.rgb, px, c);
    if (dof.tiles.z > 0.5) {
        // debug: near in red, far in blue, sharp in grey
        let k = clamp(abs(c) / max(dof.lens.z, 1.0), 0.0, 1.0);
        let g = dot(sharp.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        col = select(vec3<f32>(g * (1.0 - k), g * (1.0 - k), g * (1.0 - k) + k), vec3<f32>(g * (1.0 - k) + k, g * (1.0 - k), g * (1.0 - k)), c > 0.0);
    }
    // a cut-out photo: a blurred foreground covers the empty pixels around
    // it as much as it hides what would be behind them, and lets through
    // itself, at its silhouette, the emptiness behind it
    let alpha = select(sharp.a, sharp.a * (left - past) + max(-behind.a, 0.0) * past, dof.tiles.w > 0.5);
    return vec4<f32>(col, alpha);
}
