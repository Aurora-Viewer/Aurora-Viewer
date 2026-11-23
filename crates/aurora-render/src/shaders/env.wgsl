// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/deferredUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     Copyright (c) 2018 Sascha Willems
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class1/deferred/pbrterrainUtilF.glsl
//     Copyright (C) 2023, Linden Research, Inc.
//     Copyright © 2015 Inigo Quilez
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl,
//   newview/app_settings/shaders/class1/deferred/cloudsF.glsl,
//   newview/app_settings/shaders/class3/deferred/hazeF.glsl,
//   newview/lldrawpoolterrain.cpp, newview/lldrawpoolterrain.h,
//   newview/lldrawpoolwater.cpp, newview/lldrawpoolwater.h,
//   newview/lldrawpoolwlsky.cpp, newview/lldrawpoolwlsky.h,
//   newview/llsurfacepatch.cpp, newview/llsurfacepatch.h,
//   newview/llterrainpaintmap.cpp, newview/llterrainpaintmap.h,
//   newview/llvosky.cpp, newview/llvosky.h, newview/llvowlsky.cpp,
//   newview/llvowlsky.h,
//   newview/app_settings/shaders/class1/deferred/moonF.glsl,
//   newview/app_settings/shaders/class1/deferred/pbrterrainF.glsl,
//   newview/app_settings/shaders/class1/deferred/pbrterrainV.glsl,
//   newview/pipeline.cpp, newview/pipeline.h,
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class1/deferred/skyF.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl,
//   newview/app_settings/shaders/class1/deferred/starsF.glsl,
//   newview/app_settings/shaders/class1/deferred/sunDiscF.glsl,
//   newview/app_settings/shaders/class1/deferred/terrainF.glsl,
//   newview/app_settings/shaders/class1/deferred/terrainV.glsl,
//   newview/app_settings/shaders/class1/deferred/textureUtilV.glsl,
//   newview/app_settings/shaders/class3/environment/waterF.glsl,
//   newview/app_settings/shaders/class1/environment/waterV.glsl
//     Copyright (C) 2005-2024, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// The triplanar mapping of the PBR terrain follows, through Firestorm's
// pbrterrainUtilF.glsl, Inigo Quilez' example shader
// (https://www.shadertoy.com/view/MtsGWH), MIT License:
//
// Copyright (C) 2015 Inigo Quilez
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

// Sky, terrain and water. Concatenated after common.wgsl and object.wgsl.
//
// Water wave layering and fresnel follow the Second Life viewer's water
// shaders (class3/environment/waterF.glsl, class1/environment/waterV.glsl),
// Copyright (C) Linden Research, Inc., LGPL 2.1.

// ------------------------------------------------------------------- sky

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vi: u32) -> SkyOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var out: SkyOut;
    let p = vec2<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0);
    // reverse-Z: far plane is 0
    out.clip = vec4<f32>(p, 0.0, 1.0);
    out.ndc = p;
    return out;
}

// ------------------------------------------------------------- night sky
//
// The stars of stars.rs: a catalogue sorted into the cells of a cube map,
// each star listed in every cell its point reaches, so that a pixel reads
// its own cell only. `frame.sky_stars` turns the region's directions into
// the catalogue's frame.

const STAR_FACE_CELLS: u32 = 24u;   // stars.rs FACE_CELLS
const STAR_CELL_TABLE: u32 = 3460u; // stars.rs CELL_TABLE
const STAR_MARGIN: f32 = 0.025;     // stars.rs MARGIN (radians)
// a cell holds about 6 stars, up to a few dozen in the Milky Way
const STAR_MAX_PER_CELL: u32 = 96u;
// The real stars' glow, the eye's scattering around a bright point, for the
// stars brighter than STAR_GLOW_MIN (stars.rs flux, about magnitude 3.5):
// a Gaussian whose peak grows with the star's light (STAR_GLOW_PEAK per
// unit) and whose width grows with it too (STAR_GLOW_SIGMA pixels at
// STAR_GLOW_MIN, x (flux / STAR_GLOW_MIN)^0.3: Capella about 4.5, Sirius
// 6.5), so that a brighter star looks larger, as on a photograph of the
// sky. Cut, with a fade, at STAR_GLOW_REACH pixels.
const STAR_GLOW_MIN: f32 = 0.5;
const STAR_GLOW_PEAK: f32 = 0.017;
const STAR_GLOW_SIGMA: f32 = 2.0;
const STAR_GLOW_REACH: f32 = 24.0;
// Extinction of the real sky per airmass (natural log, red, green, blue):
// the blue goes first (Rayleigh scattering), so low stars turn orange as
// they dim, as the setting sun does. The green is the former grey value.
const STAR_EXTINCTION: vec3<f32> = vec3<f32>(0.19, 0.3, 0.48);
// the Milky Way's light at its brightest, and the size of its points
// (sigma, pixels)
const MW_GLOW: f32 = 0.12;
const MW_GRAIN_SIGMA: f32 = 0.6;
// the band's light left as a haze, the rest in points; points per lattice
// cell at the band's brightest; the floor of the points' mean (see milky_way)
const MW_HAZE: f32 = 0.45;
const MW_POINTS: f32 = 2.0;
const MW_POINT_MEAN_MIN: f32 = 0.6;

struct GpuStar {
    pos: vec4<f32>,   // unit direction, light (real: summed over the point; Legacy: peak)
    color: vec4<f32>, // linear colour, point size (pixels)
};

// The Milky Way map (stars.rs MILKY_WAY_*): galactic longitude -180° to
// 180° across, latitude -MW_REACH to +MW_REACH down.
const MW_WIDTH: u32 = 2048u;
const MW_HEIGHT: u32 = 512u;
const MW_REACH: f32 = 0.785398163; // 45°

struct StarSky {
    cells: array<u32, 6920>, // 2 * STAR_CELL_TABLE: real sky, then the Legacy Viewer's
    stars: array<GpuStar>,
};

@group(0) @binding(24) var<storage, read> star_sky: StarSky;
// The Milky Way map (stars.rs milky_way_texels), MW_WIDTH x MW_HEIGHT, one
// packed texel per element (mw_texel)
@group(0) @binding(25) var milky_way_map: texture_2d<u32>;

// stars.rs cell_of
fn star_cell(q: vec3<f32>) -> u32 {
    let a = abs(q);
    var face: u32;
    var uv: vec2<f32>;
    var m: f32;
    if (a.x >= a.y && a.x >= a.z) {
        face = select(1u, 0u, q.x >= 0.0);
        uv = q.yz;
        m = a.x;
    } else if (a.y >= a.z) {
        face = select(3u, 2u, q.y >= 0.0);
        uv = q.xz;
        m = a.y;
    } else {
        face = select(5u, 4u, q.z >= 0.0);
        uv = q.xy;
        m = a.z;
    }
    let n = f32(STAR_FACE_CELLS);
    let c = vec2<u32>(clamp(floor((uv / max(m, 1e-20) * 0.5 + 0.5) * n), vec2<f32>(0.0), vec2<f32>(n - 1.0)));
    return face * STAR_FACE_CELLS * STAR_FACE_CELLS + c.y * STAR_FACE_CELLS + c.x;
}

// Pixel size of this pass: `frame.sky_star_pass` when set (the water and
// mirror reflections draw into smaller targets than `frame.screen`), else
// `frame.screen`.
fn sky_pass_pixel() -> vec2<f32> {
    if (frame.sky_star_pass.x > 0.0) {
        return frame.sky_star_pass.zw;
    }
    return frame.screen.zw;
}

fn sky_ray(ndc: vec2<f32>) -> vec3<f32> {
    let w = frame.inv_view_proj_rot * vec4<f32>(ndc, 0.5, 1.0);
    return normalize(w.xyz / w.w);
}

// How the region direction changes over one pixel of this pass, across and
// down, at `ndc`: the pixel's own footprint, so stars keep a round shape of
// the same size in pixels anywhere in the view and in off-centre photo
// tiles.
struct SkyFootprint {
    across: vec3<f32>,
    down: vec3<f32>,
};

fn sky_footprint(ndc: vec2<f32>, dir: vec3<f32>) -> SkyFootprint {
    let step = 2.0 * sky_pass_pixel();
    var f: SkyFootprint;
    f.across = sky_ray(ndc + vec2<f32>(step.x, 0.0)) - dir;
    f.down = sky_ray(ndc + vec2<f32>(0.0, step.y)) - dir;
    return f;
}

fn hash3(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453);
}

// PCG hash of a lattice point (Jarzynski and Olano 2020, pcg3d): integer
// only, so it stays random far from the origin, unlike a sine hash.
fn pcg3(v0: vec3<u32>) -> vec3<u32> {
    var v = v0 * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3<u32>(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

// One texel of the Milky Way map: glow (square root of the light), grain
// (stars of V 6.5 to 9.5 per texel, x 16) and B-V colour (x 100), 0..255.
fn mw_texel(x: i32, y: i32) -> vec3<f32> {
    let xi = (x + i32(MW_WIDTH)) % i32(MW_WIDTH);
    let yi = clamp(y, 0, i32(MW_HEIGHT) - 1);
    let t = textureLoad(milky_way_map, vec2<i32>(xi, yi), 0).x;
    return vec3<f32>(f32(t & 255u), f32((t >> 8u) & 255u), f32((t >> 16u) & 255u));
}

// The map between texel centres (`uv` in texels, centres on the integers).
fn mw_bilinear(uv: vec2<f32>) -> vec3<f32> {
    let i = vec2<i32>(floor(uv));
    let f = uv - floor(uv);
    return mix(mix(mw_texel(i.x, i.y), mw_texel(i.x + 1, i.y), f.x), mix(mw_texel(i.x, i.y + 1), mw_texel(i.x + 1, i.y + 1), f.x), f.y);
}

// The chance that a lattice cell holds a point, from the map's light and its
// counted stars there.
fn mw_occupancy(t: vec3<f32>) -> f32 {
    let glow = (t.x / 255.0) * (t.x / 255.0);
    return 1.0 - exp(-(glow * MW_POINTS + t.y / 16.0 / 4.0));
}

// The Milky Way at catalogue direction `q` (J2000 equatorial), linear,
// from the map of the real stars too faint for the naked eye (stars.rs,
// Tycho-2): their glow, with its clouds and dark lanes, and their grain,
// faint points scattered as densely as the counted stars, fixed in the
// sky. `ax`, `ay`: the pixel's footprint across and down (catalogue
// frame), `pixel` its angle (radians).
fn milky_way(q: vec3<f32>, ax: vec3<f32>, ay: vec3<f32>, pixel: f32) -> vec3<f32> {
    // J2000 equatorial to galactic (IAU 1958, Hipparcos values; the same
    // rows as scripts/generate-star-catalog.py)
    let m0 = vec3<f32>(-0.0548756, -0.8734371, -0.4838350);
    let m1 = vec3<f32>(0.4941094, -0.4448296, 0.7469822);
    let m2 = vec3<f32>(-0.8676661, -0.1980764, 0.4559838);
    let g = vec3<f32>(dot(m0, q), dot(m1, q), dot(m2, q));
    let b = asin(clamp(g.z, -1.0, 1.0));
    if (abs(b) >= MW_REACH) {
        return vec3<f32>(0.0);
    }
    let l = atan2(g.y, g.x);
    // texel coordinates, centres on the integers
    let uv = vec2<f32>((l / 6.28318531 + 0.5) * f32(MW_WIDTH), (b / MW_REACH * 0.5 + 0.5) * f32(MW_HEIGHT)) - 0.5;
    let t = mw_bilinear(uv);
    if (t.x + t.y < 0.5) {
        return vec3<f32>(0.0);
    }
    let glow = (t.x / 255.0) * (t.x / 255.0);
    // dust reddens the light towards the centre; the eye sees little colour
    let warm = clamp((t.z / 100.0 - 0.45) / 0.9, 0.0, 1.0);
    let tint = mix(vec3<f32>(0.82, 0.88, 1.0), vec3<f32>(1.0, 0.87, 0.70), warm);
    let light = tint * glow * MW_GLOW;

    // The band is made of stars: part of its light stays a haze (the stars
    // too faint to tell apart), the rest is gathered into faint points on a
    // lattice fixed in the sky, two cells per texel each way, each holding a
    // star or none, as many as the map's light and its counted stars say at
    // the cell's centre (so every pixel that sees a point agrees whether it
    // is there). The points keep the band's mean light; where a pixel covers
    // more than a cell (wide views, reflection probes) they would shimmer,
    // and give way to that mean.
    let cell = MW_REACH * 2.0 / f32(MW_HEIGHT * 2u);
    let sparkle = 1.0 - smoothstep(0.8 * cell, 1.6 * cell, pixel);
    if (sparkle <= 0.0) {
        return light;
    }
    // the chance here, for the field's expected mean below
    let p = mw_occupancy(t);
    // the pixel's footprint along longitude (east) and latitude (north),
    // and back: a point's offset in pixels
    let east = vec3<f32>(-sin(l), cos(l), 0.0);
    let north = vec3<f32>(-sin(b) * cos(l), -sin(b) * sin(l), cos(b));
    let gx = vec3<f32>(dot(m0, ax), dot(m1, ax), dot(m2, ax));
    let gy = vec3<f32>(dot(m0, ay), dot(m1, ay), dot(m2, ay));
    let j = mat2x2<f32>(vec2<f32>(dot(east, gx), dot(north, gx)), vec2<f32>(dot(east, gy), dot(north, gy)));
    let det = j[0].x * j[1].y - j[1].x * j[0].y;
    if (abs(det) < 1e-20) {
        return light;
    }
    let inv = mat2x2<f32>(vec2<f32>(j[1].y, -j[0].y), vec2<f32>(-j[1].x, j[0].x)) * (1.0 / det);
    let c = uv * 2.0 + 0.5; // cell coordinates
    // the pixel's cell and its eight neighbours: a point of any other cell
    // is at least a cell away, where each point has faded to nothing
    // (`reach`), so none is cut off as the sky turns
    let base = vec2<i32>(floor(c)) - 1;
    let reach = cell * max(cos(b), 0.1) / max(pixel, 1e-9);
    var field = vec3<f32>(0.0);
    for (var k = 0; k < 9; k++) {
        let ci = base + vec2<i32>(k % 3, k / 3);
        let h = pcg3(vec3<u32>(u32((ci.x + i32(MW_WIDTH * 2u)) % i32(MW_WIDTH * 2u)), u32(ci.y + 4), 0x5717u));
        let r = vec3<f32>(h & vec3<u32>(0xffffu)) / 65535.0;
        // the cell's centre is at c = ci + 0.5, so uv = ci / 2
        if (r.z >= mw_occupancy(mw_bilinear(vec2<f32>(ci) * 0.5))) {
            continue;
        }
        let d = (vec2<f32>(ci) + r.xy - c) * vec2<f32>(cell * cos(b), cell);
        let px = inv * d;
        let r2 = dot(px, px) / (MW_GRAIN_SIGMA * MW_GRAIN_SIGMA);
        let fade = 1.0 - smoothstep(0.5 * reach, reach, sqrt(dot(px, px)));
        if (r2 < 9.0 && fade > 0.0) {
            // brightness: the faint ones the more numerous (star counts
            // grow about 2.5 times a magnitude over three magnitudes), mean 1
            let u = mix(0.0316, 1.0, f32(h.z >> 16u) / 65535.0);
            let w = 0.518 * pow(u, -0.6);
            // a little colour of its own, bluer or redder than the band
            let hue = f32((h.x >> 16u) & 255u) / 255.0 - 0.5;
            field += w * fade * exp(-0.5 * r2) * (vec3<f32>(1.0) + vec3<f32>(0.12, 0.0, -0.12) * hue);
        }
    }
    // the field's mean over a pixel: occupied cells per pixel times a
    // point's area (within its fade, about). The points are scaled by it, but
    // never by less than a floor, so that zooming in shows separate points
    // rather than ever brighter ones; the light the floor holds back stays as
    // haze, so the band keeps its mean light at every zoom.
    let cells = pixel * pixel / (cell * cell * max(cos(b), 0.1));
    let kept = 0.75 * reach / MW_GRAIN_SIGMA;
    let area = 6.2831853 * MW_GRAIN_SIGMA * MW_GRAIN_SIGMA * (1.0 - exp(-0.5 * kept * kept));
    let expected = p * area * cells;
    let mean = max(expected, MW_POINT_MEAN_MIN);
    let points = mix(vec3<f32>(1.0), field / mean + vec3<f32>(1.0 - expected / mean), sparkle);
    return light * (MW_HAZE + (1.0 - MW_HAZE) * points);
}

// Stars and Milky Way in region direction `d` (unit), linear, before the
// clouds' cover. `background` is the sky's own linear colour there: in the
// real sky a bright sky drowns them (twilight shows the brightest first,
// daylight none), where the Legacy Viewer adds its stars whatever the sky.
// LLDrawPoolWLSky::renderStarsDeferred passes the sky's star_brightness / 500, which starsF.glsl turns into
// smoothstep(0, 0.9, ...) * 32 on the star texture's alpha: full brightness
// from about 100, dimmer only below. The same curve, without the 32 times
// overdrive.
//
// `points`: draw the stars' points (else the Milky Way only, the points being
// drawn after the anti-aliasing, `fs_star_composite`); `milky`: draw the
// Milky Way; `scale`: the size of a star's pixel in this pass's pixels (1;
// more on a display of more than 1080 lines, `star_scale`).
fn sky_stars(d: vec3<f32>, background: vec3<f32>, foot: SkyFootprint, points: bool) -> vec3<f32> {
    return sky_star_light(d, background, foot, points, true, 1.0);
}

fn sky_star_light(d: vec3<f32>, background: vec3<f32>, foot: SkyFootprint, points: bool, milky: bool, scale: f32) -> vec3<f32> {
    let catalogue = frame.sky_stars[0].w;
    let gain = min(smoothstep(0.0, 0.9, frame.sky_misc.w / 500.0) * 8.0, 1.0);
    if (catalogue < 0.0 || gain <= 0.0 || d.z <= 0.0) {
        return vec3<f32>(0.0);
    }
    let q = vec3<f32>(dot(frame.sky_stars[0].xyz, d), dot(frame.sky_stars[1].xyz, d), dot(frame.sky_stars[2].xyz, d));
    let legacy = catalogue > 0.5;
    // atmospheric extinction: stars dim, redden and vanish towards the
    // horizon
    let airmass = 1.0 / (d.z + 0.025);
    let extinction = select(exp(-STAR_EXTINCTION * (airmass - 1.0)), vec3<f32>(1.0), legacy);
    let glow = dot(background, vec3<f32>(0.2126, 0.7152, 0.0722)) / 0.045;
    let glow2 = glow * glow;
    let glare = select(1.0 / (1.0 + glow2 * glow2), 1.0, legacy);
    // daylight, or right on the horizon: nothing would show (the red, the
    // last to go)
    if (gain * extinction.x * glare < 0.003) {
        return vec3<f32>(0.0);
    }
    // how low the direction is, for the scintillation: strong near the
    // horizon, slight overhead
    let low = 1.0 - clamp(d.z * 2.0, 0.0, 1.0);
    // the pixel's footprint in the catalogue's frame
    let ax = vec3<f32>(dot(frame.sky_stars[0].xyz, foot.across), dot(frame.sky_stars[1].xyz, foot.across), dot(frame.sky_stars[2].xyz, foot.across));
    let ay = vec3<f32>(dot(frame.sky_stars[0].xyz, foot.down), dot(frame.sky_stars[1].xyz, foot.down), dot(frame.sky_stars[2].xyz, foot.down));
    let ax2 = max(dot(ax, ax), 1e-14);
    let ay2 = max(dot(ay, ay), 1e-14);
    let pixel = sqrt(max(ax2, ay2));
    let t = frame.camera_pos.w;
    let cell = select(0u, STAR_CELL_TABLE, legacy) + star_cell(q);
    let first = star_sky.cells[cell];
    let last = select(first, min(star_sky.cells[cell + 1u], first + STAR_MAX_PER_CELL), points);
    // the real stars' sizes in star pixels (`scale` of this pass's)
    let inv_s2 = 1.0 / (scale * scale);
    var sum = vec3<f32>(0.0);
    for (var i = first; i < last; i++) {
        let s = star_sky.stars[i];
        // the star's offset from this pixel, in this pass's pixels
        let off = s.pos.xyz - q;
        let px = dot(off, ax) / ax2;
        let py = dot(off, ay) / ay2;
        let seed = hash3(floor(s.pos.xyz * 4096.0));
        if (legacy) {
            // the Legacy Viewer's stars: a peak intensity and a size in the
            // sky (stars.rs legacy_sigma), at least 0.75 px wide
            let sigma = max(s.color.w / pixel, 0.75);
            let r2 = (px * px + py * py) / (sigma * sigma);
            // stars are listed in the cells within STAR_MARGIN only: on
            // coarse targets (reflection probes) the widest points are cut
            // there
            let reach = STAR_MARGIN / (pixel * sigma);
            let reach2 = reach * reach;
            // a soft glow four times wider
            if (s.pos.w > 0.3 && r2 < min(144.0, reach2)) {
                sum += s.color.rgb * (s.pos.w - 0.3) * 0.05 * exp(-0.5 * r2 / 16.0);
            }
            if (r2 < min(9.0, reach2)) {
                // they flicker (starsF.glsl twinkle)
                let wave = sin(t * (2.3 + 3.1 * seed) + seed * 40.0) * sin(t * (0.9 + 1.3 * seed) + seed * 17.0);
                sum += s.color.rgb * s.pos.w * exp(-0.5 * r2) * (1.0 + 0.4 * wave);
            }
            continue;
        }
        // The real stars: `s.pos.w` is the point's whole light, spread over
        // a sharp core and, for the bright ones, a glow (squared distances
        // in star pixels; the cells list a star within STAR_MARGIN only).
        let rr = (px * px + py * py) * inv_s2;
        let reach = STAR_MARGIN / (pixel * scale);
        let reach2 = reach * reach;
        // The core, a Gaussian of the star's size widened by the pixel's own
        // square (its variance 1/12 each way): a point narrower than a pixel
        // keeps the same light wherever it falls between pixel centres, so
        // the faint stars do not shimmer as the sky turns.
        let v = s.color.w * s.color.w + inv_s2 / 12.0;
        if (rr < min(9.0 * v, reach2)) {
            // scintillation: slow and slight overhead, stronger low down,
            // where the bright stars flash in colour (each colour bent its
            // own way by the air)
            let phase = vec3<f32>(0.0, 1.3, 2.6) * low;
            let wave = sin(t * (2.3 + 3.1 * seed) + seed * 40.0 + phase) * sin(t * (0.9 + 1.3 * seed) + seed * 17.0 + phase * 0.7);
            let depth = mix(0.05, 0.35, low);
            sum += s.color.rgb * s.pos.w * exp(-0.5 * rr / v) / (6.2831853 * v) * (vec3<f32>(1.0) + depth * wave);
        }
        if (s.pos.w > STAR_GLOW_MIN) {
            let sg = STAR_GLOW_SIGMA * pow(s.pos.w / STAR_GLOW_MIN, 0.3);
            let edge = min(min(reach, STAR_GLOW_REACH), 3.0 * sg);
            if (rr < edge * edge) {
                let fade = 1.0 - smoothstep(0.6 * edge, edge, sqrt(rr));
                // fades in from STAR_GLOW_MIN, so no star's glow pops on
                let weight = STAR_GLOW_PEAK * (s.pos.w - STAR_GLOW_MIN);
                sum += s.color.rgb * weight * exp(-0.5 * rr / (sg * sg)) * fade;
            }
        }
    }
    // Preferences › "Star brightness" (1 for the Legacy Viewer's stars)
    var col = sum * max(frame.sky_stars[2].w, 0.0);
    if (milky && frame.sky_stars[1].w > 0.0) {
        col += milky_way(q, ax, ay, pixel) * frame.sky_stars[1].w;
    }
    return col * gain * extinction * glare;
}

// Whether the main view's sky pass leaves the real stars' points to
// `fs_star_composite` (renderer.rs sets bit 1 of features.w on the main
// view's frame only; under water the sky pass keeps them, seen through the
// water's fog).
fn stars_after_resolve() -> bool {
    return (frame.features.w & 2u) != 0u && frame.sky_stars[0].w > -0.5 && frame.sky_stars[0].w < 0.5 && !camera_underwater();
}

// Texel of a heavenly body's texture in direction `dir`, as stored: rgb in the
// texture's sRGB, not premultiplied, a its alpha (0 outside the quad).
// `radius` is LLHeavenBody's disc radius (SUN_DISK_RADIUS 0.5, the moon 0.9
// of it). LLVOSky::updateHeavenlyBodyGeometry lays the quad at
// HEAVENLY_BODY_DIST with half sides HEAVENLY_BODY_DIST x 0.1 x radius x
// scale, wider and taller towards the horizon: as tangents, 0.1 x radius x
// scale x (1 + 0.3 (1 - z)) across and (1 + 0.2 (1 - z)) up.
fn body_disc(dir: vec3<f32>, body: vec3<f32>, radius: f32, scale: f32, slot: u32) -> vec4<f32> {
    let b = normalize(body);
    let low = 1.0 - b.z;
    let half_size = vec2<f32>(1.0 + low * 0.3, 1.0 + low * 0.2) * (0.1 * radius * scale);
    let mu = dot(dir, b);
    if (mu < 0.0) {
        return vec4<f32>(0.0);
    }
    var right = cross(b, vec3<f32>(0.0, 0.0, 1.0));
    if (dot(right, right) < 1e-6) {
        right = vec3<f32>(1.0, 0.0, 0.0);
    }
    right = normalize(right);
    let up = cross(right, b);
    let p = dir / mu - b;
    let uv = vec2<f32>(dot(p, right), -dot(p, up)) / half_size * 0.5 + vec2<f32>(0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return vec4<f32>(0.0);
    }
    return sample_tex_level(slot, uv, 0.0);
}

// Rainbow and 22° halo, port of skyF.glsl's rainbow() and halo22() (Second
// Life viewer, Copyright (C) Linden Research, Inc., LGPL 2.1). `d` is the
// cosine between the view and the light. The textures hold Second Life's
// coordinates, whose v runs up the image: sampled at 1 - v, with the repeat
// wrap the GL texture had.
fn sky_rainbow(d: f32) -> vec3<f32> {
    let moisture = frame.sky_optics.x;
    let slot = frame.sky_optics_tex.x;
    if (slot == 0u || moisture <= 0.0) {
        return vec3<f32>(0.0);
    }
    // the colors sit at v 0.175..0.25 (view nearly opposite the light);
    // above 0.25 the interior is stretched over the rest of the texture
    var v = clamp(-0.575 - d, 0.0, 1.0);
    v = clamp(v, 0.0, 0.25) + max(0.0, v - 0.25) * 4.2857;
    let rad = (frame.sky_optics.y - 5.0) / 1024.0;
    let t = sample_tex_level(slot, vec2<f32>(rad + 0.5, 1.0 - v), 0.0).rgb;
    return pow(t, vec3<f32>(1.8)) * moisture;
}

fn sky_halo(d: f32) -> vec3<f32> {
    let ice = frame.sky_optics.z;
    let slot = frame.sky_optics_tex.y;
    if (slot == 0u || ice <= 0.0) {
        return vec3<f32>(0.0);
    }
    let c = clamp(d, 0.1, 1.0);
    let v = sqrt(clamp(1.0 - c * c, 0.0, 1.0));
    return sample_tex_level(slot, vec2<f32>(0.0, 1.0 - v), 0.0).rgb * ice;
}

// The sky seen along a ray whose own footprint is not known (bent by the
// water, reflected): the size of the view's middle pixel, laid at right
// angles to the ray. The middle pixel's own axes would lie along a ray far
// from the view and draw its stars as dashes.
fn sky_full(dir: vec3<f32>) -> vec3<f32> {
    let centre = sky_ray(vec2<f32>(0.0));
    let middle = sky_footprint(vec2<f32>(0.0), centre);
    let d = normalize(dir);
    let side = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(d.z) > 0.9);
    let u = normalize(cross(side, d));
    var foot: SkyFootprint;
    foot.across = u * length(middle.across);
    foot.down = cross(d, u) * length(middle.down);
    return sky_full_at(dir, foot, true);
}

// `star_points`: false when the real stars' points are drawn after the
// anti-aliasing instead (the main view's sky pass, `stars_after_resolve`).
fn sky_full_at(dir: vec3<f32>, foot: SkyFootprint, star_points: bool) -> vec3<f32> {
    let d = normalize(dir);
    if (frame.studio_aurora[0].w > 0.0) {
        let c = studio_sky_color(d);
        return c + sky_stars(d, c, foot, star_points) * studio_star_horizon(d);
    }
    let a = atmos_eval(d, false);
    // skyF.glsl: added to the haze color before its x 2, under the clouds
    let haze = a.color + sky_rainbow(a.light_dot) + sky_halo(a.light_dot);
    var c = clamp(haze * 2.0, vec3<f32>(0.0), vec3<f32>(5.0));
    // Sun then moon over the haze, under the clouds, like
    // LLDrawPoolWLSky::renderHeavenlyBodies (lldrawpoolwlsky.cpp): plain alpha
    // blending (BT_ALPHA) of the texel as stored, in the same space as the
    // haze, so softenLightF's srgb_to_linear x sky_hdr_scale below applies to
    // both. sunDiscF.glsl draws the texel as it is; moonF.glsl scales its rgb
    // by the moon brightness, fades its alpha near the horizon and discards
    // alpha <= 2/255. Premultiplying in linear and adding the sun x 6 (moon at
    // 90 % opacity) blew soft halos out to a white disc with stepped rings and
    // a visible quad (#2782).
    let sd = normalize(frame.sky_sun.xyz);
    if (frame.tex_slots.y != 0u) {
        let s = body_disc(d, sd, 0.5, frame.sky_sun.w, frame.tex_slots.y);
        c = mix(c, s.rgb, s.a);
    }
    if (frame.tex_slots.z != 0u) {
        let md = normalize(frame.sky_moon.xyz);
        let m = body_disc(d, md, 0.45, frame.sky_moon.w, frame.tex_slots.z);
        if (m.a > 2.0 / 255.0) {
            let fade = select(1.0, clamp(md.z * md.z * 4.0, 0.0, 1.0), md.z > 0.0);
            c = mix(c, m.rgb * frame.sky_misc.z, m.a * fade);
        }
    }
    let hidden = sky_bodies_hidden(d);
    // (frame.features.w bit 0: the main view's clouds are composited over the
    // sky by the volumetric layer, clouds.rs; the Legacy layer is skipped)
    var clouds = vec4<f32>(0.0);
    if ((frame.features.w & 1u) == 0u) {
        clouds = sky_clouds(d);
    }
    c = mix(c, clouds.rgb, clouds.a);
    var col = srgb_to_linear(c) * frame.sky_cloud_pd2.w;
    let cover = 1.0 - clouds.a;
    // stars and Milky Way (above) behind the clouds and the sun and moon; the
    // aurora, in the atmosphere, behind the clouds only
    col += (sky_stars(d, col, foot, star_points) * (1.0 - hidden) + aurora_sky(d)) * cover;
    if (frame.tex_slots.y == 0u) {
        let mu = dot(d, sd);
        let disk = smoothstep(0.99955, 0.9997, mu) * clamp(sd.z * 10.0 + 1.0, 0.0, 1.0);
        col += frame.sun_color.rgb * disk * 6.0 * cover;
    }
    return col;
}

// The studio sky's stars fade out just above its horizon.
fn studio_star_horizon(d: vec3<f32>) -> f32 {
    return smoothstep(0.01, 0.08, d.z);
}

// How much the sun and moon textures hide the stars at `d` (0 to 1).
fn sky_bodies_hidden(d: vec3<f32>) -> f32 {
    var hidden = 0.0;
    if (frame.tex_slots.y != 0u) {
        // the Legacy Viewer's sun quad writes depth and hides every star
        // behind it, even where it is clear: here only as much as it covers
        hidden = body_disc(d, normalize(frame.sky_sun.xyz), 0.5, frame.sky_sun.w, frame.tex_slots.y).a;
    }
    if (frame.tex_slots.z != 0u) {
        // SL-14113: the moon's kept texels write depth, the stars behind
        // them are hidden
        if (body_disc(d, normalize(frame.sky_moon.xyz), 0.45, frame.sky_moon.w, frame.tex_slots.z).a > 2.0 / 255.0) {
            hidden = 1.0;
        }
    }
    return hidden;
}

// ------------------------------------------- stars after the anti-aliasing
//
// The real stars' points drawn over the resolved image, at the display's
// size, after TAA or FSR and before the depth of field, the glow, the bloom
// and the tone mapping (star_composite.rs): drawn into the scene, a point of
// a pixel or less was smeared by the temporal resolve and, with FSR, drawn
// at the render size then upscaled and sharpened. The sky pass keeps the
// Milky Way and leaves them out (`stars_after_resolve`). Hidden where the
// prepass depth has a surface, behind the clouds, the sun and the moon, and
// drowned by a bright pixel (the resolved colour, which holds the sky, the
// moonlight and the lights), as in the sky pass.

struct StarComposite {
    // the pass's camera without the TAA / FSR jitter (the resolved image
    // has none), for positions relative to the eye
    inv_view_proj_rot: mat4x4<f32>,
    // width, height, 1/w, 1/h of the pass
    size: vec4<f32>,
    // x: a star pixel in pass pixels (star_composite.rs `star_scale`)
    misc: vec4<f32>,
};

@group(3) @binding(40) var sc_color: texture_2d<f32>;
// the scene's opaque depth at the render size (the prepass): the same in
// every anti-aliasing mode (FSR's own depth holds the blended faces too)
@group(3) @binding(41) var sc_depth: texture_depth_2d;
// the scene at the render size before the blended faces (renderer.rs
// `scene_copy`) and after them (before the anti-aliasing)
@group(3) @binding(44) var sc_before: texture_2d<f32>;
@group(3) @binding(45) var sc_after: texture_2d<f32>;
// the volumetric clouds' image (clouds.rs; transmittance in alpha, below 0
// where it has no sample), or a clear 1 x 1 one
@group(3) @binding(42) var sc_clouds: texture_2d<f32>;
@group(3) @binding(43) var<uniform> sc: StarComposite;

fn sc_ray(ndc: vec2<f32>) -> vec3<f32> {
    let w = sc.inv_view_proj_rot * vec4<f32>(ndc, 0.5, 1.0);
    return normalize(w.xyz / w.w);
}

// The volumetric clouds' transmittance at `uv`, bilinear over the texels
// that hold a sample (clouds.wgsl bilinear_samples); clear where none does.
fn sc_cloud_transmittance(uv: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(sc_clouds));
    let p = uv * vec2<f32>(dims) - 0.5;
    let i = vec2<i32>(floor(p));
    let f = p - floor(p);
    var sum = 0.0;
    var weight = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k % 2, k / 2);
        let t = textureLoad(sc_clouds, clamp(i + o, vec2<i32>(0), dims - 1), 0).a;
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        if (t >= 0.0) {
            sum += w * t;
            weight += w;
        }
    }
    return select(1.0, sum / weight, weight > 1e-4);
}

// How much of the light behind a render pixel its blended faces let
// through, from the pixel before them `b` and after them `a` (linear). A face
// blends `a = (1 - alpha) b + alpha s` with a colour `s` of its own: never
// below `(1 - alpha) b`, so a channel it darkened bounds what passes; and a
// face that turns the sky's hue (a leaf over the night) is taken as opaque.
// Faint glass that only lightens keeps the stars, a leaf hides them, tinted
// glass dims them by its tint.
fn sc_blend_transmittance(b: vec3<f32>, a: vec3<f32>) -> f32 {
    let e = 1e-4;
    let ratio = (a + e) / (b + e);
    let darkened = clamp(min(ratio.x, min(ratio.y, ratio.z)), 0.0, 1.0);
    let hue = dot(normalize(a + e), normalize(b + e));
    return min(darkened, smoothstep(0.85, 0.98, hue));
}

@fragment
fn fs_star_composite(in: SkyOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let c = textureLoad(sc_color, px, 0);
    if (!stars_after_resolve()) {
        return c;
    }
    // the four render pixels around this one: sky in all of them (reverse-Z,
    // the sky at 0), so that the jittered render's edges do not flicker the
    // stars beside a silhouette; and how much their blended faces pass,
    // bilinear
    let dims = vec2<i32>(textureDimensions(sc_depth));
    let p = in.clip.xy * sc.size.zw * vec2<f32>(dims) - 0.5;
    let i = vec2<i32>(floor(p));
    let f = p - floor(p);
    var passed = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k % 2, k / 2);
        let q = clamp(i + o, vec2<i32>(0), dims - 1);
        if (textureLoad(sc_depth, q, 0) > 0.0) {
            return c;
        }
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        passed += w * sc_blend_transmittance(textureLoad(sc_before, q, 0).rgb, textureLoad(sc_after, q, 0).rgb);
    }
    if (passed <= 0.0) {
        return c;
    }
    let dir = sc_ray(in.ndc);
    var foot: SkyFootprint;
    foot.across = sc_ray(in.ndc + vec2<f32>(2.0 * sc.size.z, 0.0)) - dir;
    foot.down = sc_ray(in.ndc + vec2<f32>(0.0, 2.0 * sc.size.w)) - dir;
    var seen = passed;
    if (frame.studio_aurora[0].w > 0.0) {
        seen *= studio_star_horizon(dir);
    } else {
        seen *= 1.0 - sky_bodies_hidden(dir);
        if ((frame.features.w & 1u) != 0u) {
            seen *= sc_cloud_transmittance(in.clip.xy * sc.size.zw);
        } else {
            seen *= 1.0 - sky_clouds(dir).a;
        }
    }
    if (seen <= 0.0) {
        return c;
    }
    let stars = sky_star_light(dir, c.rgb, foot, true, false, sc.misc.x);
    return vec4<f32>(c.rgb + stars * seen, c.a);
}

// The volumetric clouds' weather map (clouds.rs), drawn when the sky's cloud
// parameters or the cloud texture change, never per frame. One tile of the
// map is one repeat of the cloud texture, as the Legacy layer's `alpha1`
// (sky_clouds) cuts its coverage from it: the same two taps (the texture,
// and the texture 16 times smaller as detail), the same cover shift from
// `cloud_shadow`. The scroll and the placement are applied by the trace.
// R: coverage, G: the share of the continuous sheet (0 for heaps, 1 for an
// overcast sky; the trace closes the sheet's gaps with it), B: the detail
// tap, which varies the cloud tops, A: unused.
const CLOUD_WEATHER_SIZE: f32 = 512.0;
const HEAP_KNEE: f32 = 0.4;
const HEAP_SLOPE: f32 = 0.2;

@fragment
fn fs_cloud_weather(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if (frame.tex_slots.x == 0u) {
        return vec4<f32>(0.0);
    }
    let uv = pos.xy / CLOUD_WEATHER_SIZE;
    let pd2 = frame.sky_cloud_pd2.xyz;
    let density = 2.0 * (frame.sky_sunlight.w - 0.25);
    let n1 = cloud_noise(uv) - 0.5;
    let detail = cloud_noise(uv * 8.0);
    let fine = n1 + (detail - 0.5) * pd2.z * 0.35;
    let wc0 = smoothstep(-0.05, 0.45, fine + density);
    // Two coverage channels (Haggstrom 2018): separate heaps from `wc0`, and
    // as the sky's cover passes one half a continuous sheet `wc1` whose own
    // light and dark patches (thin and thick places) give it structure.
    let gc = smoothstep(0.0, 1.0, saturate((frame.sky_sunlight.w - 0.1) / 0.56));
    let wc1 = 0.55 + 0.45 * smoothstep(-0.25, 0.25, fine);
    let sheet = saturate((gc - 0.5) * 2.0);
    // Until the sheet takes over the heaps never close up: above HEAP_KNEE
    // their cover rises at a fifth of the pace and tops out at 0.52 (a full
    // cover makes a slab of them), the gaps stay and fair heaps are untouched.
    let heaps = mix(min(wc0, HEAP_KNEE) + max(wc0 - HEAP_KNEE, 0.0) * HEAP_SLOPE, wc0, sheet);
    return vec4<f32>(mix(heaps, wc1, sheet), sheet, detail, 0.0);
}

// Aurora Weather: the northern lights, at night (aurora_map.rs). Their
// curtains are drawn each frame into a map of the sky (aurora_map.wgsl):
// soft folded sheets, rayed in places, brightest at a green lower edge, the
// colours chosen toward the top (frame.aurora.w). Here only its look-up, whatever
// sees the sky (the view, the water, the probes). Columns: azimuth from
// north, clockwise, with one more on each side (the clamping sampler then
// wraps); rows: elevation, `(pi / 2) * v * v`.
const AURORA_MAP_WIDTH: f32 = 2050.0;
@group(0) @binding(37) var aurora_map: texture_2d<f32>;

fn aurora_sky(d: vec3<f32>) -> vec3<f32> {
    let a = frame.aurora;
    if (a.x <= 0.001 || d.z <= 0.0) { return vec3<f32>(0.0); }
    // night only: from the sun a little under the horizon (aurora_map.rs
    // `night`, which draws the map on the same terms)
    let night = 1.0 - smoothstep(-0.2, 0.0, normalize(frame.sky_sun.xyz).z);
    if (night <= 0.0) { return vec3<f32>(0.0); }
    // (straight up has no azimuth)
    let az = atan2(d.x, select(d.y, 1.0, all(abs(d.xy) < vec2<f32>(1e-6))));
    let col = fract(az / (2.0 * PI)) * (AURORA_MAP_WIDTH - 2.0) + 1.0;
    let row = sqrt(asin(min(d.z, 1.0)) / (0.5 * PI));
    let light = textureSampleLevel(aurora_map, lin_clamp, vec2<f32>(col / AURORA_MAP_WIDTH, row), 0.0).rgb;
    // through the haze at the horizon
    return light * a.x * night * smoothstep(0.0, 0.03, d.z);
}

// The lightning lights the clouds where it struck: brightest toward it, at
// the height of the cloud base seen from here (low for a far strike, high
// for a near one), spreading over the sky, a faint flash all round.
fn lightning_glow(dir: vec3<f32>) -> vec3<f32> {
    let l = frame.lightning;
    if (l.w <= 0.001) { return vec3<f32>(0.0); }
    let flat_len = length(dir.xy);
    let toward = select(0.0, max(dot(dir.xy / max(flat_len, 1e-4), l.xy), 0.0), flat_len > 1e-4);
    let around = pow(toward, 3.0);
    // (squared by hand: pow of a negative base is undefined in SPIR-V and MSL)
    let dz = (dir.z - l.z) / 0.3;
    let height = exp(-dz * dz);
    let above = smoothstep(-0.05, 0.08, dir.z);
    return vec3<f32>(0.78, 0.82, 1.0) * l.w * above * (around * height * 1.6 + 0.15);
}

fn sky_pixel(in: SkyOut) -> vec4<f32> {
    // from the camera, not region positions minus the camera: those rounded
    // differently each frame and the sky shook as it moved (#1059)
    let dir = sky_ray(in.ndc);
    // Under the rim of the dome a probe's capture has no sky: LLVOWLSky::calcPhi
    // ends the dome at pi/8 from its apex, and LLDrawPoolWLSky::renderDome
    // lowers it by the dome offset (about 5.4 degrees under the horizon by
    // default). The Legacy Viewer's captures draw the water there; Aurora's have
    // no water pass, so this stands in for the open sea around the terrain: the
    // sky in the mirror, by a Fresnel term. Haze here lit the sides of everything
    // outdoors; black left a band the Legacy Viewer does not have.
    if ((frame_light_mode_z() & PROBE_CAPTURE_DOME) != 0u) {
        let rim_up = 0.92387953 - frame.sky_misc.x;
        let d = normalize(dir);
        if (d.z < rim_up / sqrt(0.14644661 + rim_up * rim_up)) {
            let fresnel = 0.02 + 0.98 * pow(1.0 - min(abs(d.z), 1.0), 5.0);
            return vec4<f32>(sky_color(vec3<f32>(d.x, d.y, abs(d.z))) * fresnel, 1.0);
        }
    }
    var col = sky_full_at(dir, sky_footprint(in.ndc, dir), !stars_after_resolve());
    col += lightning_glow(dir);
    if (camera_underwater()) {
        let wf = water_fog_view(dir * 512.0, frame.water_normal.w);
        col = col * wf.transmission + wf.color;
    }
    return vec4<f32>(col, 1.0);
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    return sky_pixel(in);
}

@fragment
fn fs_sky_g(in: SkyOut) -> GOut {
    var o: GOut;
    o.color = sky_pixel(in);
    o.gbuf = vec4<f32>(0.5, 0.5, 1.0, 0.0);
    o.albedo = vec4<f32>(0.0);
    return o;
}

// --------------------------------------------------------------- terrain

// Classic terrain (four detail textures). The PBR terrain has its own
// stage (TerrainPbrOut, vs_terrain_pbr, fs_terrain_pbr): one shader each, so
// that textured regions keep the cost of the classic one (its varyings,
// implicit-gradient samples and registers).
struct TerrainOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) comp: f32,
    @location(4) @interpolate(flat) record: u32,
};

struct TerrainPbrOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) comp: f32,
    @location(4) @interpolate(flat) record: u32,
    @location(5) region_pos: vec3<f32>,
    @location(6) tangent0: vec4<f32>,
    @location(7) tangent1: vec4<f32>,
    @location(8) tangent2: vec4<f32>,
    @location(9) tangent3: vec4<f32>,
    @location(10) blend_noise: f32,
};

// textureUtilV.glsl terrain_tangent_space_transform, applied per vertex
// before interpolation, as pbrterrainV.glsl does for each of the four layers.
fn terrain_transform_tangent(rec: DrawRecord, n: vec3<f32>, raw: vec4<f32>) -> vec4<f32> {
    let scale_sign = sign(rec.uv_st.xy);
    var weights = vec2<f32>(cos(rec.params.x), sin(rec.params.x)) * scale_sign;
    weights.x += 1.0 - abs(sign(sign(weights.x) + 0.5 * sign(weights.y)));
    weights.y = -weights.y;
    let t = weights.x * raw.xyz + weights.y * raw.w * cross(n, raw.xyz);
    return vec4<f32>(normalize(t), raw.w * scale_sign.x * scale_sign.y);
}

@vertex
fn vs_terrain(in: VsIn) -> TerrainOut {
    let rec = records[in.instance];
    // The position of vs_depth, operation for operation: the depth prepass
    // draws the terrain with it, and without multisampling the scene pass
    // tests the terrain against that very depth. Computed in region
    // coordinates here, the depth differed by a rounding and patches of
    // terrain were rejected, showing the sky.
    let model = eye_model(rec, in);
    let ep = model * vec4<f32>(vertex_position(rec, in), 1.0);
    var out: TerrainOut;
    out.clip = eye_clip(rec, ep);
    // (lighting, shadows and fog keep region coordinates)
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.normal = vertex_normal(rec, in);
    // region metres; the composition in uv.x (world/terrain.rs build_chunk)
    out.uv = in.pos.xy;
    out.comp = in.uv.x;
    out.record = in.instance;
    return out;
}

@vertex
fn vs_terrain_pbr(in: VsIn) -> TerrainPbrOut {
    let rec = records[in.instance];
    // the position of vs_terrain, operation for operation (same prepass)
    let model = eye_model(rec, in);
    let ep = model * vec4<f32>(vertex_position(rec, in), 1.0);
    var out: TerrainPbrOut;
    out.clip = eye_clip(rec, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.normal = vertex_normal(rec, in);
    let raw = vec4<f32>(terrain_tangent(in.weights), in.normal.w);
    out.tangent0 = terrain_transform_tangent(records[rec.tex.x], out.normal, raw);
    out.tangent1 = terrain_transform_tangent(records[rec.tex.y], out.normal, raw);
    out.tangent2 = terrain_transform_tangent(records[rec.tex.z], out.normal, raw);
    out.tangent3 = terrain_transform_tangent(records[rec.tex.w], out.normal, raw);
    out.uv = in.pos.xy;
    out.region_pos = in.pos;
    out.comp = in.uv.x;
    out.blend_noise = in.uv.y;
    out.record = in.instance;
    return out;
}

// IMG_ALPHA_GRAD (skins/default/textures/alpha_gradient.tga, Second Life
// viewer, Copyright (C) Linden Research, Inc., LGPL 2.1): 256 x 1 alpha
// ramp from 255 down to 0, slightly eased at both ends. Four 8-bit texels
// per word, first texel in the low byte.
const TERRAIN_ALPHA_RAMP: array<u32, 64> = array<u32, 64>(
    0xfdfdfeffu, 0xfbfbfbfcu, 0xf9f9fafau, 0xf6f6f7f7u, 0xf3f4f4f5u, 0xf0f1f1f2u, 0xedeeeeefu, 0xeaeaebecu,
    0xe6e7e7e8u, 0xe3e3e4e5u, 0xdfe0e1e2u, 0xdbdcdddfu, 0xd7d9d9dau, 0xd3d5d5d7u, 0xcfd0d2d3u, 0xcbcccdcfu,
    0xc7c8c9cau, 0xc2c3c5c6u, 0xbebfc0c1u, 0xb9babbbdu, 0xb5b6b7b9u, 0xb0b1b2b4u, 0xabacaeafu, 0xa7a8a9abu,
    0xa2a4a4a6u, 0x9d9ea0a1u, 0x989a9b9cu, 0x94959697u, 0x8f8f9193u, 0x8a8a8c8du, 0x84868788u, 0x80818283u,
    0x7b7b7d7eu, 0x7676787au, 0x70727374u, 0x6c6c6f6fu, 0x6768696au, 0x62636466u, 0x5d5e5f61u, 0x585a5b5cu,
    0x53545657u, 0x4f505152u, 0x4a4c4d4eu, 0x45474849u, 0x41424344u, 0x3d3d3f3fu, 0x38393a3bu, 0x34353537u,
    0x2f303232u, 0x2c2c2e2fu, 0x2728292bu, 0x23242527u, 0x20212223u, 0x1d1e1e1fu, 0x19191b1cu, 0x15161718u,
    0x12131415u, 0x0f101111u, 0x0c0d0d0fu, 0x090a0a0bu, 0x06070909u, 0x04050506u, 0x02020303u, 0x00010101u,
);

fn terrain_ramp_texel(i: u32) -> f32 {
    return f32((TERRAIN_ALPHA_RAMP[i >> 2u] >> ((i & 3u) * 8u)) & 0xffu) / 255.0;
}

// texture(alpha_ramp, vec2(u, ..)).a with the ramp's GL_LINEAR filtering
// and TAM_CLAMP addressing (texel centers at (i + 0.5) / 256).
fn terrain_ramp(u: f32) -> f32 {
    let x = clamp(u * 256.0 - 0.5, 0.0, 255.0);
    let i = u32(x);
    return mix(terrain_ramp_texel(i), terrain_ramp_texel(min(i + 1u, 255u)), x - f32(i));
}

// terrainF.glsl / terrainV.glsl layer weights for the composition value c
// in [0, 3]: mix(mix(d3, d2, R(c - 2)), mix(d1, d0, R(c)), R(c - 1)) with R
// the alpha ramp, written as one weight per detail texture.
fn terrain_weights(c: f32) -> vec4<f32> {
    let a1 = terrain_ramp(c);
    let a2 = terrain_ramp(c - 2.0);
    let af = terrain_ramp(c - 1.0);
    return vec4<f32>(af * a1, af * (1.0 - a1), (1.0 - af) * a2, (1.0 - af) * (1.0 - a2));
}

// LLDrawPoolTerrain binds IMG_ALPHA_GRAD_2D, not the one-dimensional ramp
// used by the old approximation above. Slot 6 is reserved by TextureTable.
// Its decoded image is top-down; LLSurfacePatch::eval supplies GL coordinates.
fn terrain_noise_weights(c: f32, noise: f32, dx: vec2<f32>, dy: vec2<f32>, clamp_sampler: sampler) -> vec4<f32> {
    let ramp_loc = tex_loc.values[6u];
    let uv = vec2<f32>(c, 1.0 - noise);
    let gx = dx * vec2<f32>(1.0, -1.0);
    let gy = dy * vec2<f32>(1.0, -1.0);
    let a = textureSampleGrad(tex_pages[texture_page_index(ramp_loc)], clamp_sampler, uv, ramp_loc & 0xffffu, gx, gy).r;
    let b = textureSampleGrad(tex_pages[texture_page_index(ramp_loc)], clamp_sampler, uv - vec2<f32>(2.0, 0.0), ramp_loc & 0xffffu, gx, gy).r;
    let f = textureSampleGrad(tex_pages[texture_page_index(ramp_loc)], clamp_sampler, uv - vec2<f32>(1.0, 0.0), ramp_loc & 0xffffu, gx, gy).r;
    return vec4<f32>(f * a, f * (1.0 - a), (1.0 - f) * b, (1.0 - f) * (1.0 - b));
}

fn terrain_mix_weights(in: TerrainPbrOut, dx: vec3<f32>, dy: vec3<f32>, blend_dx: vec2<f32>, blend_dy: vec2<f32>, clamp_sampler: sampler) -> vec4<f32> {
    let rec = records[in.record];
    if (rec.flags.z != 0u) {
        // LLTerrainPaintMap stores slots 2..4 in linear RGB; slot 1 is the
        // remainder. No height/noise threshold is applied to a paintmap.
        let slot = rec.flags.z;
        let loc = tex_loc.values[slot];
        // Clamp each mip level at region edges; detail maps use repeat.
        let uv = in.region_pos.xy / rec.mat_uv.xy;
        var other = max(textureSampleGrad(tex_pages[texture_page_index(loc)], clamp_sampler, uv, loc & 0xffffu, dx.xy / rec.mat_uv.xy, dy.xy / rec.mat_uv.xy).rgb, vec3<f32>(0.0));
        other /= max(1.0, dot(other, vec3<f32>(1.0)));
        return vec4<f32>(max(0.0, 1.0 - dot(other, vec3<f32>(1.0))), other);
    }
    let weights = max(terrain_noise_weights(clamp(in.comp, 0.0, 3.0), in.blend_noise, blend_dx, blend_dy, clamp_sampler) - vec4<f32>(0.1), vec4<f32>(0.0));
    return weights / dot(weights, vec4<f32>(1.0));
}

// LLDrawPoolTerrain::renderFullShaderPBR and pbrterrainUtilF.glsl:
// 8 m repeats, triplanar sharpness 8, material cutoff .1, plane cutoff .01.
// Shared material records keep the ordinary bindless texture table and make
// terrain edits independent of the chunk geometry. Explicit gradients let
// zero-weight layers/planes leave without sampling any maps.
struct TerrainMaterial {
    color: vec4<f32>,
    orm: vec3<f32>,
    normal: vec3<f32>,
    emissive: vec3<f32>,
    cutoff: f32,
};

fn terrain_uv(p: vec2<f32>, rec: DrawRecord) -> vec2<f32> {
    let v = p * rec.uv_st.xy;
    let c = cos(rec.params.x);
    let s = sin(rec.params.x);
    // terrain_texture_transform flips V before and after KHR's rotation.
    return vec2<f32>(c*v.x-s*v.y, s*v.x+c*v.y);
}

fn terrain_sample(slot: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    let loc = tex_loc.values[slot];
    return textureSampleGrad(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, dx, dy);
}

fn terrain_layer(rec: DrawRecord, p: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, n: vec3<f32>, tangent: vec4<f32>, planes: vec3<f32>, alpha_only: bool) -> TerrainMaterial {
    var result = TerrainMaterial(vec4<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), rec.params.w);
    let tangent_sign = tangent.w;
    for (var axis = 0u; axis < 3u; axis++) {
        if (planes[axis] <= 0.0) { continue; }
        var uv = p.xy;
        var ux = dx.xy;
        var uy = dy.xy;
        if (axis == 0u) {
            let sign = select(-1.0, 1.0, n.x >= 0.0);
            uv = p.yz * vec2<f32>(sign, 1.0);
            ux = dx.yz * vec2<f32>(sign, 1.0);
            uy = dy.yz * vec2<f32>(sign, 1.0);
        } else if (axis == 1u) {
            let sign = select(1.0, -1.0, n.y >= 0.0);
            uv = p.xz * vec2<f32>(sign, 1.0);
            ux = dx.xz * vec2<f32>(sign, 1.0);
            uy = dy.xz * vec2<f32>(sign, 1.0);
        }
        let gl_tc = terrain_uv(uv, rec) + vec2<f32>(rec.uv_st.z, -rec.uv_st.w);
        let gl_tx = terrain_uv(ux, rec);
        let gl_ty = terrain_uv(uy, rec);
        // LLImageRaw is bottom-up; our decoded JPEG2000 rows are top-down.
        // Convert the completed GL transform, including offset and gradients.
        let tc = vec2<f32>(gl_tc.x, 1.0 - gl_tc.y);
        let tx = gl_tx * vec2<f32>(1.0, -1.0);
        let ty = gl_ty * vec2<f32>(1.0, -1.0);
        let color = terrain_sample(rec.tex.x, tc, tx, ty);
        result.color += vec4<f32>(srgb_to_linear(color.rgb), color.a) * rec.base_color * planes[axis];
        if (alpha_only) { continue; }
        let orm = terrain_sample(rec.tex.z, tc, tx, ty).rgb * vec3<f32>(1.0, rec.params.z, rec.params.y);
        let emission = srgb_to_linear(terrain_sample(rec.tex.w, tc, tx, ty).rgb) * rec.emissive.rgb;
        var mapped = vec3<f32>(0.0, 0.0, 1.0);
        if (rec.tex.y != 1u) {
            mapped = terrain_sample(rec.tex.y, tc, tx, ty).rgb * 2.0 - vec3<f32>(1.0);
        }
        // pbrterrainUtilF.glsl's axial normal orientation. Blend tangent-space
        // samples first, then apply the material's transformed Mikk basis once.
        mapped = vec3<f32>(mapped.xy * select(1.0, -1.0, n[axis] < 0.0), mapped.z);
        if (axis == 0u) { mapped = vec3<f32>(vec2<f32>(-mapped.y, mapped.x) * tangent_sign, mapped.z); }
        if (axis == 1u) { mapped = vec3<f32>(-mapped.xy, mapped.z); }
        result.orm += orm * planes[axis];
        result.normal += mapped * planes[axis];
        result.emissive += emission * planes[axis];
    }
    if (!alpha_only) {
        // MikkTSpace leaves T interpolated here; renormalizing it or deriving
        // it from N changes relief on curved terrain (pbrterrainF.glsl).
        let t = tangent.xyz;
        let b = tangent_sign * cross(n, t);
        result.normal = normalize(t * result.normal.x + b * result.normal.y + n * result.normal.z);
    }
    return result;
}

fn terrain_material(in: TerrainPbrOut, dx: vec3<f32>, dy: vec3<f32>, blend_dx: vec2<f32>, blend_dy: vec2<f32>, alpha_only: bool, clamp_sampler: sampler) -> TerrainMaterial {
    let rec = records[in.record];
    let n = normalize(in.normal);
    let tangents = array<vec4<f32>, 4>(in.tangent0, in.tangent1, in.tangent2, in.tangent3);
    var result = TerrainMaterial(vec4<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    let weights = terrain_mix_weights(in, dx, dy, blend_dx, blend_dy, clamp_sampler);
    var planes = pow(abs(n), vec3<f32>(8.0));
    planes /= dot(planes, vec3<f32>(1.0));
    planes = max(planes - vec3<f32>(0.01), vec3<f32>(0.0));
    planes /= dot(planes, vec3<f32>(1.0));
    for (var layer = 0u; layer < 4u; layer++) {
        if (weights[layer] <= 0.0) { continue; }
        let layer_record = records[rec.tex[layer]];
        let tangent = tangents[layer];
        let sample = terrain_layer(layer_record, in.region_pos, dx, dy, n, tangent, planes, alpha_only);
        result.color += sample.color * weights[layer];
        result.orm += sample.orm * weights[layer];
        result.normal += sample.normal * weights[layer];
        result.emissive += sample.emissive * weights[layer];
        result.cutoff += sample.cutoff * weights[layer];
    }
    result.normal = normalize(result.normal + n * 0.000001);
    return result;
}

fn terrain_color(in: TerrainOut) -> vec3<f32> {
    let rec = records[in.record];
    // uv is region-space meters; detail textures repeat every uv_st.x meters
    let tc = in.uv / max(rec.uv_st.x, 0.1);
    let t0 = sample_tex(rec.tex.x, tc).rgb;
    let t1 = sample_tex(rec.tex.y, tc).rgb;
    let t2 = sample_tex(rec.tex.z, tc).rgb;
    let t3 = sample_tex(rec.tex.w, tc).rgb;
    let w = terrain_weights(clamp(in.comp, 0.0, 3.0));
    let w0 = w.x;
    let w1 = w.y;
    let w2 = w.z;
    let w3 = w.w;
    var albedo = srgb_to_linear(t0 * w0 + t1 * w1 + t2 * w2 + t3 * w3);
    if (rec.tex.x == 0u && rec.tex.y == 0u) {
        // no detail textures: flat palette (sand, grass, earth, rock)
        let p0 = vec3<f32>(0.62, 0.55, 0.40);
        let p1 = vec3<f32>(0.20, 0.32, 0.14);
        let p2 = vec3<f32>(0.30, 0.25, 0.18);
        let p3 = vec3<f32>(0.42, 0.42, 0.44);
        albedo = srgb_to_linear(p0 * w0 + p1 * w1 + p2 * w2 + p3 * w3) * 1.6;
    }
    var wet=0.0;
    if(water_fx_on(1024u)) {
        let level=water_fx_bed(in.world_pos.xy).y;
        wet=(1.0-smoothstep(0.05,0.45,in.world_pos.z-level))*smoothstep(-2.0,-0.1,in.world_pos.z-level);
        albedo*=1.0-wet*0.32;
    }
    g_albedo = albedo;
    let n = normalize(in.normal);
    let v = normalize(frame.camera_pos.xyz - in.world_pos);
    let dist = distance(in.world_pos, frame.camera_pos.xyz);
    let sh = sun_shadow(in.world_pos, n, dist, in.clip.xy);
    var wet_light=vec3<f32>(0.0);
    if(wet>0.0) {
        let l=normalize(frame.sun_dir.xyz);let half_vec=normalize(l+v);
        let nv=max(dot(n,v),0.001);let nl=max(dot(n,l),0.0);
        let fresnel=0.02037+0.97963*pow(1.0-nv,5.0);
        let glint=d_ggx(max(dot(n,half_vec),0.0),0.08)*v_smith(nv,nl,0.08)*nl*0.02;
        wet_light=(sky_color(reflect(-v,n))*fresnel*0.25+frame.sun_color.rgb*sun_glass*min(glint,2.0)*select(sh, shadow_lift(sh), is_classic_sky()))*wet;
    }
    if (is_classic_sky()) {
        let a = ll_atmos(in.world_pos - frame.camera_pos.xyz);
        // (ll_classic_diffuse, its local lights kept aside for water_scene_lit;
        // a classic sky's `sh` is not lifted: `sun_shadow` leaves that to
        // `classic_shadowed`, so the caustics lift it here)
        let local = ll_local_diffuse(albedo, n, in.world_pos, in.clip.xy);
        let hazed = ll_haze(ll_classic_sun_ambient(albedo, n, sh, in.clip.xy, a) * ll_final_scale() + local + wet_light + albedo*water_caustic_light(in.world_pos,n)*shadow_lift(sh), a);
        var color=water_scene_lit(hazed,local*a.atten,in.world_pos);
        if(water_fogs_source(in.world_pos)){color=apply_fog(color,in.world_pos);}
        else{color=weather_fog(color,in.world_pos);}
        return light_tiles_checked(debug_view(color, in.world_pos, n, dist, in.clip.xy), in.world_pos, in.clip.xy);
    }
    let col = shade_pbr(albedo, 0.0, mix(0.92,0.4,wet), mix(0.92,0.4,wet), 1.0, n, v, in.world_pos, sh, in.clip.xy, true) + wet_light + albedo*water_caustic_light(in.world_pos,n)*sh;
    return light_tiles_checked(debug_view(apply_fog(water_scene_lit(col, shade_pbr_local, in.world_pos), in.world_pos), in.world_pos, n, dist, in.clip.xy), in.world_pos, in.clip.xy);
}

fn terrain_pbr_shaded(in: TerrainPbrOut) -> Shaded {
    let dx = dpdx(in.region_pos);
    let dy = dpdy(in.region_pos);
    let blend_dx = dpdx(vec2<f32>(in.comp, in.blend_noise));
    let blend_dy = dpdy(vec2<f32>(in.comp, in.blend_noise));
    let geo = normalize(in.normal);
    let material = terrain_material(in, dx, dy, blend_dx, blend_dy, false, lin_clamp);
    surface_occlusion = normal_map_occlusion(geo, material.normal, in.world_pos, 1.0 / in.clip.w);
    screen_share = 1.0;
    contact_share = 1.0;
    // The shading only on the branch that keeps the fragment, the discard on
    // the other (see fs_terrain). `!(a < cutoff)` keeps a NaN alpha, as before.
    var out: Shaded;
    if (!(material.color.a < material.cutoff)) {
        let n = material.normal;
        let v = normalize(frame.camera_pos.xyz - in.world_pos);
        let dist = distance(in.world_pos, frame.camera_pos.xyz);
        let sh = sun_shadow(in.world_pos, geo, dist, in.clip.xy);
        let metal = clamp(material.orm.b, 0.0, 1.0);
        // pbrterrainF.glsl writes the material's ORM unchanged. Broadening its
        // roughness from normal derivatives washes out terrain relief.
        let rough = clamp(material.orm.g, 0.03, 1.0);
        let ao = select(1.0, material.orm.r, frame_sky_ll().z > 0.5);
        // pbrterrainF.glsl writes its emissive only with HAS_EMISSIVE
        let emissive = select(material.emissive, vec3<f32>(0.0), deferred_emissive_off());
        var color: vec3<f32>;
        if (is_classic_sky()) {
            let a = ll_atmos(in.world_pos - frame.camera_pos.xyz);
            let local = ll_classic_pbr_local(material.color.rgb, metal, rough, n, v, in.world_pos, in.clip.xy);
            color = (ll_classic_pbr(material.color.rgb, metal, rough, rough, ao, n, v, in.world_pos, sh, in.clip.xy, a)
                + emissive) * ll_final_scale() + local;
            // (the caustics lift the classic sky's shadow themselves, as above)
            color = ll_haze(color + material.color.rgb * water_caustic_light(in.world_pos, n) * shadow_lift(sh), a);
            if (water_fogs_source(in.world_pos)) {
                color = apply_fog(water_scene_lit(color, (local + emissive * ll_final_scale()) * a.atten, in.world_pos), in.world_pos);
            } else {
                color = weather_fog(color, in.world_pos);
            }
        } else {
            color = shade_pbr(material.color.rgb, metal, rough, rough, ao, n, v, in.world_pos, sh, in.clip.xy, false) + emissive;
            let own = shade_pbr_local + emissive;
            color += material.color.rgb * water_caustic_light(in.world_pos, n) * sh;
            color = apply_fog(water_scene_lit(color, own, in.world_pos), in.world_pos);
        }
        color = debug_view(color, in.world_pos, n, dist, in.clip.xy);
        g_albedo = material.color.rgb;
        out = Shaded(vec4<f32>(light_tiles_checked(color, in.world_pos, in.clip.xy), 1.0), n, rough, metal);
    } else {
        discard;
    }
    return out;
}

@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    // The shading only on the branch that keeps the fragment, the discard
    // on the other: with the discard after it, Apple's shader compiler on
    // M3 and later (AGX G15/G16) aborts while emitting this pipeline.
    var out = vec4<f32>(0.0);
    if (!reflection_clip(in.world_pos)) {
        out = vec4<f32>(terrain_color(in), 1.0);
    } else {
        discard;
    }
    return out;
}

@fragment
fn fs_terrain_g(in: TerrainOut) -> GOut {
    var o: GOut;
    o.color = vec4<f32>(terrain_color(in), 1.0);
    o.gbuf = vec4<f32>(oct_encode(normalize(in.normal)), 1.0, 0.0);
    o.albedo = vec4<f32>(g_albedo, 1.0);
    return o;
}

@fragment
fn fs_terrain_pbr(in: TerrainPbrOut) -> @location(0) vec4<f32> {
    let shaded = terrain_pbr_shaded(in);
    if (reflection_clip(in.world_pos)) {
        discard;
    }
    return shaded.color;
}

@fragment
fn fs_terrain_pbr_g(in: TerrainPbrOut) -> GOut {
    var o: GOut;
    let shaded = terrain_pbr_shaded(in);
    o.color = shaded.color;
    o.gbuf = gbuffer(shaded);
    o.albedo = vec4<f32>(g_albedo, 1.0);
    return o;
}

// Match the main terrain mask before writing either single-sample depth or
// MSAA depth. Alpha-only sampling skips ORM, normal and emissive maps.
fn terrain_depth_mask(in: TerrainPbrOut) {
    let dx = dpdx(in.region_pos);
    let dy = dpdy(in.region_pos);
    let blend_dx = dpdx(vec2<f32>(in.comp, in.blend_noise));
    let blend_dy = dpdy(vec2<f32>(in.comp, in.blend_noise));
    if ((records[in.record].flags.x & FLAG_ALPHA_MASK) != 0u) {
        let material = terrain_material(in, dx, dy, blend_dx, blend_dy, true, lin_clamp);
        if (material.color.a < material.cutoff) { discard; }
    }
}

// Terrain shadow casters (the renderer's `shadow_terrain` pipeline, when not
// drawn depth only): vs_shadow's placement plus the terrain's inputs, so
// that the other casters keep vs_shadow / fs_shadow without them.
struct TerrainShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(1) @interpolate(flat) record: u32,
    @location(2) world_pos: vec3<f32>,
    @location(3) normal: vec3<f32>,
    @location(4) region_pos: vec3<f32>,
    @location(5) comp: f32,
    @location(6) blend_noise: f32,
};

@vertex
fn vs_shadow_terrain(in: VsIn) -> TerrainShadowOut {
    let rec = records[in.instance];
    let wp = skinned_model(rec, in) * vec4<f32>(vertex_position(rec, in), 1.0);
    var out: TerrainShadowOut;
    out.clip = shadow_params.vp * wp;
    out.record = in.instance;
    out.world_pos = wp.xyz;
    out.normal = vertex_normal(rec, in);
    out.region_pos = in.pos;
    out.comp = in.uv.x;
    out.blend_noise = in.uv.y;
    return out;
}

// Sun cascades and projector shadows use the same region coordinates,
// composition and triplanar alpha as colour, depth and picking. Derivatives
// precede the material branch so neighbouring fragments can use other modes.
fn terrain_shadow_mask(in: TerrainShadowOut) {
    let dx = dpdx(in.region_pos);
    let dy = dpdy(in.region_pos);
    let blend_dx = dpdx(vec2<f32>(in.comp, in.blend_noise));
    let blend_dy = dpdy(vec2<f32>(in.comp, in.blend_noise));
    if ((records[in.record].flags.x & (FLAG_TERRAIN | FLAG_PBR | FLAG_ALPHA_MASK)) == (FLAG_TERRAIN | FLAG_PBR | FLAG_ALPHA_MASK)) {
        var surface: TerrainPbrOut;
        surface.normal = in.normal;
        surface.region_pos = in.region_pos;
        surface.comp = in.comp;
        surface.blend_noise = in.blend_noise;
        surface.record = in.record;
        let material = terrain_material(surface, dx, dy, blend_dx, blend_dy, true, shadow_clamp);
        if (material.color.a < material.cutoff) { discard; }
    }
}

@fragment
fn fs_shadow_terrain(in: TerrainShadowOut) {
    terrain_shadow_mask(in);
    portal_clip(records[in.record], in.world_pos);
}

// Masked PBR terrain only: the other terrain is drawn by vs_depth.
@fragment
fn fs_terrain_depth(in: TerrainPbrOut) {
    terrain_depth_mask(in);
}

@fragment
fn fs_terrain_depth_normal(in: TerrainPbrOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    terrain_depth_mask(in);
    // the terrain stays put: the camera's motion alone
    let ep = curve_eye(vec4<f32>(in.world_pos - frame.eye.xyz, 1.0));
    return depth_normal(in.normal, front, frame.motion_vp * ep, frame.motion_prev_vp * ep, 0.0);
}

// Picking gives the region metres as the surface coordinates of a hit (the
// vertex uv holds the composition): classic and opaque PBR terrain.
@fragment
fn fs_terrain_pick(in: TerrainOut) -> @location(0) vec4<u32> {
    return vec4<u32>(in.record + 1u, bitcast<u32>(in.clip.z), bitcast<u32>(in.uv.x), bitcast<u32>(in.uv.y));
}

// Masked PBR terrain: its holes are no targets.
@fragment
fn fs_terrain_pick_mask(in: TerrainPbrOut) -> @location(0) vec4<u32> {
    terrain_depth_mask(in);
    return vec4<u32>(in.record + 1u, bitcast<u32>(in.clip.z), bitcast<u32>(in.uv.x), bitcast<u32>(in.uv.y));
}

// ----------------------------------------------------------------- water

struct WaterOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) level: f32,
};

fn water_vertex(in: VsIn) -> WaterOut {
    let rec = records[in.instance];
    var wp = rec.model * vec4<f32>(in.pos, 1.0);
    var wave = vec3<f32>(0.0);
    if(water_fx_on(1u) || water_fx_on(16u)){wave=water_fx_wave(wp.xy,wp.z);}
    // Huge void tiles cannot resolve waves. Fade their geometry to avoid aliasing.
    let tile = max(length(rec.model[0].xyz),length(rec.model[1].xyz));
    let geometry = 1.0-smoothstep(70.0,140.0,tile);
    let near = 1.0-smoothstep(80.0,160.0,distance(wp.xyz,frame.camera_pos.xyz));
    wp = vec4<f32>(wp.xyz+wave*geometry*near,1.0);
    var out: WaterOut;
    out.clip = world_clip(wp.xyz);
    out.world_pos = wp.xyz;
    out.level = (rec.model * vec4<f32>(in.pos,1.0)).z;
    return out;
}

@vertex
fn vs_water(in:VsIn)->WaterOut { return water_vertex(in); }

@vertex
fn vs_water_unclipped(in:VsIn)->WaterOut {
    var out=water_vertex(in);
    // Preserve XY/W and perspective interpolation of the actual surface.
    // Only raster depth changes; the fragment restores its physical depth.
    out.clip.z=out.clip.w*0.5;
    return out;
}

fn analytic_wave(p: vec2<f32>, t: f32) -> vec3<f32> {
    var g = vec2<f32>(0.0);
    let dirs = array<vec2<f32>, 4>(
        vec2<f32>(0.8, 0.6), vec2<f32>(-0.6, 0.8), vec2<f32>(0.3, -0.95), vec2<f32>(-0.9, -0.35));
    let freqs = array<f32, 4>(0.35, 0.6, 1.3, 2.1);
    let amps = array<f32, 4>(0.12, 0.07, 0.035, 0.02);
    let speeds = array<f32, 4>(0.9, 1.3, 1.9, 2.6);
    for (var i = 0; i < 4; i++) {
        let ph = dot(dirs[i], p) * freqs[i] + t * speeds[i];
        g += dirs[i] * cos(ph) * freqs[i] * amps[i];
    }
    return normalize(vec3<f32>(-g.x, -g.y, 1.0));
}

// Reuse opaque depth/color: no second scene render or GPU/CPU synchronization.
// The water fog a point of the scene copy already holds (apply_fog).
fn water_source_fog(source:vec3<f32>)->WaterFog {
    if(!water_fogs_source(source)){return WaterFog(vec3<f32>(0.0),vec3<f32>(1.0));}
    return water_fog_view(source-frame.camera_pos.xyz,water_source_density());
}

// Rays cover the same 200 m at every quality, with finer steps at high quality.
// Missing/offscreen geometry falls back to the environment, as with water SSR.
fn water_scene_ray(origin:vec3<f32>,direction:vec3<f32>,level:f32,above:bool)->vec4<f32> {
    let steps=12u+water_fx.counts.w*6u;
    let growth=pow(2000.0,1.0/f32(steps));
    var t=0.1*growth;var previous=0.0;
    for(var i=0u;i<steps;i++) {
        let p=origin+direction*t;
        let clip=world_clip(p);
        if(clip.w<=0.01){break;}
        let ndc=clip.xyz/clip.w;
        let uv=vec2<f32>(ndc.x*0.5+0.5,0.5-ndc.y*0.5);
        if(any(uv<vec2<f32>(0.001)) || any(uv>vec2<f32>(0.999))){break;}
        let depth=scene_depth_at(uv);
        if(depth>0.0 && depth>ndc.z) {
            let hit=world_from_depth(uv,depth);
            let gap=distance(hit,frame.camera_pos.xyz)-distance(p,frame.camera_pos.xyz);
            if(abs(gap)<max(t-previous,0.15)*1.5) {
                var lo=previous;var hi=t;var hit_uv=uv;
                for(var k=0u;k<4u;k++) {
                    let mid=(lo+hi)*0.5;
                    let c=world_clip(origin+direction*mid);
                    let q=c.xyz/c.w;
                    let u=vec2<f32>(q.x*0.5+0.5,0.5-q.y*0.5);
                    if(scene_depth_at(u)>q.z){hi=mid;hit_uv=u;}else{lo=mid;}
                }
                let source=world_from_depth(hit_uv,scene_depth_at(hit_uv));
                if(select(source.z>level+0.04,source.z<level-0.04,above)){return vec4<f32>(0.0);}
                // Terrain has a continuous bathymetric fallback below. Sparse
                // screen-space hits must not paint alternating bright/dark bands.
                if(!above && source.z<water_fx_bed(source.xy).x+0.35){return vec4<f32>(0.0);}
                let source_fog=water_source_fog(source);
                let sampled=textureSampleLevel(scene_tex,lin_clamp,hit_uv,0.0).rgb;
                // The source was already fogged in the opaque pass. Recover its
                // incident radiance before applying the actual surface path once.
                var color=max(sampled-source_fog.color,vec3<f32>(0.0))/max(source_fog.transmission,vec3<f32>(0.05));
                if(!above) {
                    let reflected_fog=water_fog_segment(source-origin,frame.water_normal.w,max(level-origin.z,0.0),max(level-source.z,0.0));
                    color=color*reflected_fog.transmission+reflected_fog.color;
                }
                let edge=min(min(hit_uv.x,1.0-hit_uv.x),min(hit_uv.y,1.0-hit_uv.y));
                let confidence=smoothstep(0.0,0.035,edge)*smoothstep(0.03,0.12,max(max(source_fog.transmission.r,source_fog.transmission.g),source_fog.transmission.b));
                return vec4<f32>(color,confidence);
            }
        }
        previous=t;t*=growth;
    }
    return vec4<f32>(0.0);
}

fn water_bottom_reflection(surface:vec3<f32>,direction:vec3<f32>,level:f32)->vec3<f32> {
    // Approximate the rough, multiple-bounce floor lobe continuously when a
    // micro-normal sends the single reflected ray back toward the underside.
    let floor_ray=normalize(vec3<f32>(direction.xy,-sqrt(direction.z*direction.z+0.0144)));
    var t=clamp((water_fx_bed(surface.xy).x-surface.z)/floor_ray.z,0.05,200.0);
    for(var i=0u;i<2u;i++) {
        let p=surface+floor_ray*t;
        t=clamp((water_fx_bed(p.xy).x-surface.z)/floor_ray.z,0.05,200.0);
    }
    let bottom=surface+floor_ray*t;
    let c=world_clip(bottom);
    if(c.w<=0.01){return frame.water_fog.rgb;}
    // Outside the image, extend blurred bottom radiance rather than inventing
    // sharp offscreen geometry or falling through to black gaps between SSR hits.
    let uv=clamp(vec2<f32>(c.x/c.w*0.5+0.5,0.5-c.y/c.w*0.5),vec2<f32>(0.015),vec2<f32>(0.985));
    let depth=scene_depth_at(uv);
    if(depth<=0.0){return frame.water_fog.rgb;}
    let source=world_from_depth(uv,depth);
    if(source.z>level-0.03){return frame.water_fog.rgb;}
    let sampled=(textureSampleLevel(scene_tex,lin_clamp,uv,0.0).rgb
        +textureSampleLevel(scene_tex,lin_clamp,uv+vec2<f32>(0.006,0.0),0.0).rgb
        +textureSampleLevel(scene_tex,lin_clamp,uv-vec2<f32>(0.006,0.0),0.0).rgb
        +textureSampleLevel(scene_tex,lin_clamp,uv+vec2<f32>(0.0,0.006),0.0).rgb
        +textureSampleLevel(scene_tex,lin_clamp,uv-vec2<f32>(0.0,0.006),0.0).rgb)*0.2;
    let source_fog=water_source_fog(source);
    let incoming=max(sampled-source_fog.color,vec3<f32>(0.0))/max(source_fog.transmission,vec3<f32>(0.05));
    let fog=water_fog_segment(floor_ray*t,frame.water_normal.w,0.0,max(level-bottom.z,0.0));
    return incoming*fog.transmission+fog.color;
}

// Exterior geometry has its own wider view: refracted rays commonly reach
// objects outside the main image. Two depth-guided steps correct near parallax.
fn water_exterior(surface:vec3<f32>,direction:vec3<f32>)->vec4<f32> {
    var point=surface+direction*200.0;
    var uv=vec2<f32>(0.5);
    for(var i=0u;i<3u;i++) {
        // the capture is drawn on the curved planet: bend the point to find
        // it, and take the bend back from what its depth gives
        let clip=frame.water_air_vp*vec4<f32>(apply_curvature(point,frame.curvature),1.0);
        if(clip.w<=0.0001){return vec4<f32>(0.0);}
        uv=clip.xy/clip.w*vec2<f32>(0.5,-0.5)+0.5;
        if(any(uv<vec2<f32>(0.001)) || any(uv>vec2<f32>(0.999))){return vec4<f32>(0.0);}
        let size=vec2<i32>(textureDimensions(water_air_depth));
        let depth=textureLoad(water_air_depth,vec2<i32>(uv*vec2<f32>(size)),0);
        if(depth<=0.0){break;}
        let world=frame.water_air_inv_vp*vec4<f32>(uv*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0),depth,1.0);
        let source=remove_curvature(world.xyz/world.w,frame.curvature);
        let along=dot(source-surface,direction);
        if(along<=0.0){return vec4<f32>(0.0);}
        point=surface+direction*along;
    }
    let edge=min(min(uv.x,1.0-uv.x),min(uv.y,1.0-uv.y));
    return vec4<f32>(textureSampleLevel(water_air_color,lin_clamp,uv,0.0).rgb,smoothstep(0.0,0.025,edge));
}

fn water_dielectric(cos_i:f32)->f32 {
    let eta=1.333;
    let sin_t2=eta*eta*(1.0-cos_i*cos_i);
    if(sin_t2>=1.0){return 1.0;}
    let cos_t=sqrt(max(1.0-sin_t2,0.0));
    let rs=(eta*cos_i-cos_t)/max(eta*cos_i+cos_t,0.001);
    let rp=(cos_i-eta*cos_t)/max(cos_i+eta*cos_t,0.001);
    return (rs*rs+rp*rp)*0.5;
}

fn water_underside(surface:vec3<f32>,level:f32,incident:vec3<f32>,normal:vec3<f32>)->vec3<f32> {
    let fog=water_fog_segment(surface-frame.camera_pos.xyz,frame.water_normal.w,max(camera_water_level()-frame.camera_pos.z,0.0),0.0);
    if(!water_fx_on(512u)) {
        // The disabled/master-off path keeps inexpensive baseline transparency.
        let clip=world_clip(surface);
        let ndc=clip.xy/clip.w;
        let uv=vec2<f32>(ndc.x*0.5+0.5,0.5-ndc.y*0.5);
        var distorted=clamp(uv+normal.xy*0.008,vec2<f32>(0.001),vec2<f32>(0.999));
        var depth=scene_depth_at(distorted);
        if(depth>0.0 && world_from_depth(distorted,depth).z<level-0.04){distorted=uv;depth=scene_depth_at(uv);}
        var color=sky_full(incident);
        if(depth>0.0) {
            let source=world_from_depth(distorted,depth);
            let source_fog=water_source_fog(source);
            let sampled=textureSampleLevel(scene_tex,lin_clamp,distorted,0.0).rgb;
            color=max(sampled-source_fog.color,vec3<f32>(0.0))/max(source_fog.transmission,vec3<f32>(0.05));
        }
        return color*fog.transmission+fog.color;
    }
    let eta=1.333;
    let cos_i=clamp(dot(-normal,-incident),0.0,1.0);
    var reflected=frame.water_fog.rgb;
    var transmitted=vec3<f32>(0.0);
    let reflectance=water_dielectric(cos_i);
    if(reflectance<1.0) {
        let direction=refract(incident,-normal,eta);
        transmitted=sky_full(direction);
        var hit=vec4<f32>(0.0);
        if(frame_water_air().x>0.5){hit=water_exterior(surface,direction);}
        else {hit=water_scene_ray(surface+direction*0.025,direction,level,true);}
        transmitted=mix(transmitted,hit.rgb,hit.a);
    }
    if(reflectance>0.04) {
        let direction=reflect(incident,normal);
        reflected=water_bottom_reflection(surface,direction,level);
        let hit=water_scene_ray(surface+direction*0.025,direction,level,false);
        reflected=mix(reflected,hit.rgb,hit.a);
    }
    return mix(transmitted,reflected,reflectance)*fog.transmission+fog.color;
}

// A unit vector, or straight up when `v` has no length: a normal scale of
// 0 (a valid EEP value) leaves the waves flat, and normalize(0) gives NaN,
// which turned the whole surface white or black.
fn water_unit(v: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    if (!(l > 1e-6)) { return vec3<f32>(0.0, 0.0, 1.0); }
    return v / l;
}

// pbrPunctual (deferredUtil.glsl) for the water: metallic 1, so no diffuse;
// returns clamp(nl x specContrib, 0, 10), before the light, shadow and haze.
fn legacy_water_punctual(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, roughness: f32, specular: vec3<f32>) -> vec3<f32> {
    let perceptual = max(roughness, 8.0 / 255.0);
    let a = perceptual * perceptual;
    let reflectance90 = clamp(max(max(specular.r, specular.g), specular.b) * 25.0, 0.0, 1.0);
    let h = normalize(l + v);
    let nl = clamp(dot(n, l), 0.001, 1.0);
    let nv = clamp(abs(dot(n, v)), 0.001, 1.0);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let vh = clamp(dot(v, h), 0.0, 1.0);
    let f = specular + (vec3<f32>(reflectance90) - specular) * pow(1.0 - vh, 5.0);
    let a2 = a * a;
    let g = 2.0 * nl / (nl + sqrt(a2 + (1.0 - a2) * nl * nl)) * (2.0 * nv / (nv + sqrt(a2 + (1.0 - a2) * nv * nv)));
    let dd = (nh * a2 - nh) * nh + 1.0;
    let d = a2 / (PI * dd * dd);
    return clamp(nl * (f * g * d / (4.0 * nl * nv)), vec3<f32>(0.0), vec3<f32>(10.0));
}

// The sun glint under which its shadow is not looked up (water_pixel):
// 1 / 255 / 1000 of the white the surface is capped at.
const WATER_GLINT_FLOOR: f32 = 0.0000039;

fn water_pixel(in: WaterOut) -> vec4<f32> {
    if(water_excluded(in.world_pos)){discard;}
    if(water_fx_on(1u) || water_fx_on(16u)) {
        let depth=water_interface_depth(in.clip.w);
        // Single-sample interface coverage must also retain MSAA edge samples.
        let tolerance=0.6*(abs(dpdx(depth))+abs(dpdy(depth)))+0.000001;
        let first=textureLoad(water_interface,vec2<i32>(in.clip.xy),0);
        if(depth+tolerance<first){discard;}
    }
    let uv = screen_uv(in.clip.xy);
    let t = frame.camera_pos.w * 0.5;
    let rel = in.world_pos - frame.camera_pos.xyz;
    let dist = length(rel);
    let view_vec = rel / max(dist, 1e-4);

    // SL wave layers (big wave + two little waves) from the normal map
    var v = in.world_pos.xy;
    v.x += (cos(v.x * 0.08) + sin(v.y * 0.02)) * 6.0;
    let w1d = frame.water_waves.xy;
    let w2d = frame.water_waves.zw;
    let big = v * 0.04 + w1d * t * 0.055;
    let little1 = v * vec2<f32>(0.45, 0.9) + w2d * t * 0.13;
    let little2 = v * vec2<f32>(0.1, 0.2) + w1d * t * 0.1;
    let slot = frame.tex_slots.w;
    var wave1 = sample_tex(slot, big).xyz * 2.0 - vec3<f32>(1.0);
    var wave2 = sample_tex(slot, little1).xyz * 2.0 - vec3<f32>(1.0);
    var wave3 = sample_tex(slot, little2).xyz * 2.0 - vec3<f32>(1.0);
    if (slot == 0u) {
        wave1 = analytic_wave(in.world_pos.xy, t * 2.0);
        wave2 = wave1;
        wave3 = wave1;
    }
    var wavef = (wave1 + wave2 * 0.4 + wave3 * 0.6) * 0.5;
    // rain prototype: the puddles' rings in the waves themselves, so they
    // bend the reflection and the refraction and ride the waves
    let rain_footprint = max(length(dpdx(in.world_pos.xy)), length(dpdy(in.world_pos.xy)));
    let rain = rain_on_water(in.world_pos, rain_footprint, view_vec.z);
    wavef = vec3<f32>(wavef.xy + rain.xy, wavef.z);
    var n = wavef * frame.water_normal.xyz;
    n.z *= 2.0;
    let footprint=max(length(dpdx(in.world_pos.xy)),length(dpdy(in.world_pos.xy)));
    // The terrain and the water's own level under this point, and the swell
    // at it: read once, for the wake, the normal and the foam below.
    var bed=vec2<f32>(0.0);
    if((water_fx.counts.z&31u)!=0u){bed=water_fx_bed(in.world_pos.xy);}
    var swell=WaterSwell(vec3<f32>(0.0),vec2<f32>(0.0),0.0);
    if((water_fx.counts.z&9u)!=0u){swell=water_swell(in.world_pos.xy,frame.camera_pos.w,water_fx.counts.w);}
    let wake=water_wake_at(in.world_pos.xy,in.level,bed.y);
    let furrow=1.0-smoothstep(0.003,0.035,-wake.z)*0.7;
    if(water_fx_on(1u)) {
        let micro=water_micro(in.world_pos.xy,frame.camera_pos.w,water_fx.counts.w,footprint);
        let detail=clamp(length(frame.water_normal.xy)*0.35,0.5,1.5);
        // the rain's slope keeps its own strength: scaled with the waves
        // (x 0.18), a downpour hardly showed on enhanced water
        n=normalize(vec3<f32>((n.xy*0.18-micro.xy*detail)*furrow+rain.xy*0.3,1.0)+water_fx_normal(in.world_pos.xy,in.level,wake.xy,swell.gradient,bed.x));
    } else { n=water_unit(n+water_fx_normal(in.world_pos.xy,in.level,wake.xy,swell.gradient,bed.x)); }
    // waterF.glsl: the reflection follows the waves scaled by the EEP normal
    // scale (wave_ibl), the sun glint the unscaled waves flattened with
    // distance (enhanced water off). With a normal scale of 0, wave_ibl is
    // normalize(0), NaN on the GPU, and what follows depends on the driver:
    // NaN through mix/max, or a probe lookup giving 0. We take the latter:
    // the water keeps its refraction and fog and loses its reflection,
    // which is what the reported region shows in the Legacy Viewer (a flat,
    // dark sea) and what its creator chose. That rule holds with enhanced
    // water on too: its own normals would otherwise mirror the sky.
    // legacy_water: no enhanced effect at all (the master switch off gives
    // no flag; bit 1 alone is only its Waves option)
    let legacy_water = water_fx.counts.z == 0u;
    var wave_ibl = wavef * frame.water_normal.xyz;
    wave_ibl.z *= 2.0;
    let legacy_reflects = length(wave_ibl) > 1e-6;
    var legacy_glint_n = n;
    if (legacy_water) {
        let vdu = clamp(-view_vec.z * 2.0, 0.0, 1.0);
        let up_bias = max(dist, 32.0) / 32.0 * (1.0 - vdu);
        legacy_glint_n = water_unit(water_unit(wavef) + vec3<f32>(0.0, 0.0, up_bias));
    }

    // Below water, transmit the world through the moving Snell window and
    // reflect the submerged scene at grazing angles. The sky itself is unchanged.
    let geometric=cross(dpdx(in.world_pos),dpdy(in.world_pos));
    let up=geometric*select(-1.0,1.0,geometric.z>=0.0);
    let below=dot(frame.camera_pos.xyz-in.world_pos,up)<0.0;
    if(below) {
        return vec4<f32>(water_underside(in.world_pos,in.level,view_vec,n),1.0);
    }

    let d0 = scene_depth_at(uv);
    // The foam of enhanced water, how much of it: here, while the terrain
    // and the swell it shares with the normal are at hand (kept any longer,
    // they weigh on the whole shader, the plain water included), and before
    // the sun's shadow, looked up only where the glint or the foam shows it.
    var foam = 0.0;
    if((water_fx.counts.z &14u)!=0u) {
        let p=in.world_pos.xy;let depth=max(in.level-bed.x,0.0);
        // Shore depth always comes from terrain, never an avatar or submerged
        // mesh in the opaque depth. Contact refinement is masked below.
        foam=smoothstep(0.3,0.95,water_fx_foam(p))*0.55;
        if(water_fx_on(2u) && depth<2.0) {
            // Travel along the depth gradient: the front approaches every coast orientation.
            let phase=depth*3.4+frame.camera_pos.w*1.25+water_fx_noise(p*0.32)*1.1;
            let breaker=pow(max(sin(phase),0.0),4.0);
            let runup=0.12+0.28*sin(frame.camera_pos.w*0.6+water_fx_noise(p*0.15));
            let front=exp(-pow((depth-0.18-runup)*5.0,2.0));
            foam=max(foam,front*breaker*0.95);
            foam=max(foam,breaker*exp(-pow((depth-0.7)*2.8,2.0))*0.65);
        }
        if(water_fx_on(4u) && d0>0.0) {
            // the obstacles' field is read only where something stands
            // behind the surface
            let contact=water_fx_sample(p).w;
            if(contact>0.02) {
                let hit=world_from_depth(uv,d0);
                let ground=water_fx_bed(hit.xy).x;
                let clearance=in.level-hit.z;
                // The visible intersection refines the proxy to the actual mesh silhouette.
                let obstacle=smoothstep(0.18,0.55,hit.z-ground);
                foam+=obstacle*(1.0-smoothstep(0.03,0.42,clearance))*smoothstep(-0.08,0.03,clearance)*0.45*contact;
            }
        }
        // crests: the wind patches are worked out only where the swell
        // folds enough to whiten (the first smoothstep is 0 under 0.08)
        if(water_fx_on(8u) && swell.compression>0.08) {
            let windpatch=water_fx_noise(p*0.22-frame.camera_pos.w*0.04);
            foam+=smoothstep(0.08,0.2,swell.compression)*smoothstep(0.45,0.8,windpatch)*0.6;
        }
        // Fine breaking filaments already have a narrow, resolved footprint.
        // Applying the coarse accumulation threshold twice erased slow swimmers.
        // The torn pattern is the costly part: one for both, and none where
        // neither the field (under 0.08) nor a wake has foam to tear.
        var wake_foam=0.0;
        if(water_fx_on(4u)){wake_foam=smoothstep(0.018,0.18,wake.w);}
        if(foam>=0.08 || wake_foam>0.0) {
            let pattern=water_foam_pattern(p,footprint);
            foam=water_foam_coverage(foam,pattern)+wake_foam*water_foam_coverage(1.0,pattern)*0.55;
        } else {
            foam=0.0;
        }
        foam=clamp(foam,0.0,1.0)*smoothstep(0.0,0.06,depth);
    }

    // fresnel (calculateFresnelFactors)
    let fs = frame.water_params.y;
    let fo = frame.water_params.z;
    var df3 = max(vec3<f32>(0.0), vec3<f32>(
        dot(view_vec, wave1), dot(view_vec, (wave2 + wave3) * 0.5), dot(view_vec, wave3)) * fs + vec3<f32>(fo));
    df3 *= df3;
    let df2 = max(vec2<f32>(0.0), vec2<f32>(df3.x + df3.y + df3.z, dot(view_vec, water_unit(wavef)) * fs + fo));

    // refraction of the scene behind the surface
    let dmod = sqrt(dist);
    let waver = wavef * 3.0;
    let ref_scale = 0.018;
    var distortion=waver.xy*ref_scale/max(dmod,1.0)*2.0;
    if(water_fx_on(1u) || water_fx_on(16u)){distortion=n.xy*0.08/max(dmod,1.0);}
    var distort2=clamp(uv+distortion,vec2<f32>(0.0),vec2<f32>(0.999));
    let surf_dist = dist;
    var refr_dist = 1e5;
    if (d0 > 0.0) {
        refr_dist = distance(world_from_depth(uv, d0), frame.camera_pos.xyz);
    }
    // shoreline: no distortion where the water is shallow
    let fade = clamp((refr_dist - surf_dist) / 10.0, 0.0, 1.0);
    if(water_fx_on(1u) || water_fx_on(16u)) {
        let water_path=clamp(refr_dist-surf_dist,0.0,30.0);
        distort2=clamp(uv+n.xy*min(water_path*0.018,0.16)/max(dmod*0.5,1.0),vec2<f32>(0.0),vec2<f32>(0.999));
    }
    distort2 = mix(uv, distort2, min(1.0, fade * 10.0));
    var d1 = scene_depth_at(distort2);
    var ref_pos = frame.camera_pos.xyz + view_vec * 1e5;
    if (d1 > 0.0) {
        ref_pos = world_from_depth(distort2, d1);
    }
    if (distance(ref_pos, frame.camera_pos.xyz) < surf_dist - 0.05) {
        // the distorted sample is in front of the water: don't refract it.
        // The depth goes back to the pixel's own with it: kept, the depth of
        // what stands in front (a leaf, a cliff's edge) left the void behind
        // deep water without its fog below, and the bare sky showed as white
        // ripples along everything standing over the sea.
        distort2 = uv;
        d1 = d0;
        ref_pos = frame.camera_pos.xyz + view_vec * refr_dist;
    }
    var fb = textureSampleLevel(scene_tex, lin_clamp, distort2, 0.0).rgb;
    // Fog of the water volume between the surface and the refracted point.
    if (water_fx_on(256u)) {
        let source_fog=water_source_fog(ref_pos);
        fb=max(fb-source_fog.color,vec3<f32>(0.0))/max(source_fog.transmission,vec3<f32>(0.05));
        let volume=water_fog_segment(ref_pos-in.world_pos,frame.water_normal.w,0.0,max(in.level-ref_pos.z,0.0));
        fb=fb*volume.transmission+volume.color;
    } else if (d1 <= 0.0) {
        // Legacy fog: what lies under the water holds its own already, each
        // layer by its own depth (water_fogs_source; waterF.glsl adds none
        // to its screen copy). Only where nothing was drawn behind the
        // surface (the void, the sky under the horizon) does the water take
        // its fog here, to its far end.
        let wf = water_fog_view(ref_pos - frame.camera_pos.xyz, frame.water_fog.w);
        fb = fb * wf.transmission + wf.color;
    }

    // reflection: planar texture, screen-space rays, or the sky
    var r = reflect(view_vec, normalize(mix(vec3<f32>(0.0, 0.0, 1.0), n, 0.6)));
    // the direction the sky and the probes are read along: kept above the
    // horizon for Aurora's softened normal; along wave_ibl's ray as it is,
    // as doProbeSample reads it. A steep facet then reflects the probe's
    // lower half, not the sky flipped up, which put a second sun on the
    // water beside the glint (the Legacy Viewer shows one)
    var sky_dir = vec3<f32>(r.x, r.y, abs(r.z));
    if (legacy_water && legacy_reflects) {
        r = reflect(view_vec, normalize(wave_ibl));
        sky_dir = r;
    }
    var radiance = vec3<f32>(0.0);
    if (frame_misc().z > 0.5) {
        // the planar reflection stands for the sky and the probes: neither
        // is read under it
        let ruv = clamp(uv + n.xy * 0.035 / max(dmod * 0.25, 1.0), vec2<f32>(0.001), vec2<f32>(0.999));
        radiance = textureSampleLevel(water_refl_tex, lin_clamp, ruv, 0.0).rgb;
    } else {
        radiance = sky_color(vec3<f32>(sky_dir.x, sky_dir.y, abs(sky_dir.z)));
        if (probes_on()) {
            // without a planar reflection the water reflects its probes
            // as blurred as the EEP asks (doProbeSample: lod = (1 - gloss) x
            // max lod, gloss = 1 - blur_multiplier): a sharp sun disc and haze
            // at lod 0 whitened the surface
            let lod = clamp(frame.water_params.w, 0.0, 1.0) * probe_max_lod();
            let s = sample_probes_water(in.world_pos, in.clip.xy, sky_dir, lod);
            if (s.w > 0.0) {
                radiance = s.rgb;
            }
        }
        if (frame_misc().y > 0.5) {
            let hit = ssr_trace(in.world_pos + vec3<f32>(0.0, 0.0, 0.02), r, select(40,16 + i32(water_fx.counts.w) * 12,water_fx.counts.z!=0u));
            radiance = mix(radiance, hit.rgb, hit.a);
        }
    }
    // a downpour's rough surface takes the colour and contrast out of the
    // reflection
    radiance = rain_dull(radiance, rain.z * 0.3);
    if (!water_fx_on(512u)) { radiance *= df2.y; }
    if (!legacy_reflects) { radiance = vec3<f32>(0.0); }

    // sun glint (punctual light, roughness = blur multiplier)
    let l = normalize(frame.sun_dir.xyz);
    let vv = -view_vec;
    let h = normalize(l + vv);
    var rough=clamp(frame.water_params.w,0.02,1.0);
    if(water_fx_on(1u)){rough=clamp(rough*0.65+footprint*0.06,0.035,0.25);}
    rough=mix(rough,0.055,smoothstep(0.004,0.045,-wake.z)*0.65);
    let gn = select(n, legacy_glint_n, legacy_water);
    // waterF.glsl: punctual = clamp(nl x (diffPunc + specPunc), 0, 10) x
    // sunlit_linear x shadow x atten, metallic 1 (no diffuse), roughness the
    // blur multiplier, F0 the `specular` uniform (LLDrawPoolWater: the
    // light's colour normalized, x (1.5 + 6 x its horizontal part squared),
    // made linear). The sun colour used to multiply the highlight before the
    // clamp: its faint tail became a second, larger sun beside the reflected
    // one (the Legacy Viewer shows one).
    let light_rgb = frame.sky_obj_light.rgb;
    let light_hue = select(vec3<f32>(0.0), light_rgb / max(length(light_rgb), 1e-6), dot(light_rgb, light_rgb) > 0.0);
    let spec_color = srgb_to_linear(light_hue * (1.5 + 6.0 * dot(l.xy, l.xy)));
    let perceptual = select(rough, frame.water_params.w, legacy_water);
    let atm = ll_atmos(in.world_pos - frame.camera_pos.xyz);
    // calcAtmosphericVarsLinear: sunlit made linear only on a sky with a
    // probe ambiance, then x sky_sunlight_scale (1.5)
    let sunlit_linear = select(srgb_to_linear(atm.sunlit), atm.sunlit, frame_sky_ll().x > 0.5) * 1.5;
    let glint_lit = legacy_water_punctual(gn, vv, l, perceptual, spec_color) * sunlit_linear * atm.atten;
    // The sun's shadow, the costliest lookup of the surface, only where
    // something shows it: the glint, a narrow lobe that is next to nothing
    // over most of the water (under WATER_GLINT_FLOOR, a thousandth of the
    // smallest step an 8-bit image can show), or the foam.
    var shadow = 1.0;
    if (foam > 0.0 || max(glint_lit.r, max(glint_lit.g, glint_lit.b)) > WATER_GLINT_FLOOR) {
        shadow = shadow_lift(shadow_factor(in.world_pos, vec3<f32>(0.0, 0.0, 1.0), dist));
    }
    let punctual = glint_lit * shadow;

    var reflectance = min(1.0,df2.x);
    var glint = punctual;
    if (water_fx_on(512u)) {
        // (the glint has its own fresnel, F of pbrPunctual)
        let cos_i = clamp(dot(n,vv),0.0,1.0);
        reflectance = 0.02037+0.97963*pow(1.0-cos_i,5.0);
    }
    var color = mix(fb, radiance, reflectance) + glint;
    color = mix(fb, color, min(1.0, fade * 60.0));
    if(foam>0.0) {
        let nl=max(frame.sun_dir.z,0.0);
        var foam_light=(frame.sky_horizon.rgb*0.3+frame.sun_color.rgb*nl*shadow/PI)*0.75;
        if(is_classic_sky()) {
            // Classic water uses the sky's radiance units. Limit highlights
            // without shifting their hue or inheriting the seabed's GTAO.
            let lit=(frame.sky_horizon.rgb*0.38+frame.sun_color.rgb*nl*shadow*0.7)*0.85;
            let peak=max(lit.r,max(lit.g,lit.b));
            foam_light=lit/max(1.0,peak/1.15);
        }
        color=mix(color,max(foam_light,vec3<f32>(0.0)),foam*0.9);
    }
    color = rain_dull(color, rain.w);
    // waterF.glsl: frag_color = min(vec4(1), max(color, vec4(0))). The
    // surface never goes past white before the exposure, and a value that is
    // not a number does not spread through the bloom.
    color = clamp(select(color, vec3<f32>(0.0), color != color), vec3<f32>(0.0), vec3<f32>(1.0));
    // The upper face is viewed through air. Opaque source water fog was
    // removed above; do not add another fictitious submerged interval here.
    if(camera_underwater()) {
        let fog=water_fog_view(rel,frame.water_normal.w);
        color=color*fog.transmission+fog.color;
    } else {
        // The Legacy air haze, enhanced water or not: waterF.glsl has none of
        // its own, but the water writes depth and doAtmospherics runs after
        // it (renderGeomPostDeferred: "just before post water alpha"), so
        // hazeF.glsl blends over the surface, on every sky. Aurora's classic
        // air fog (a mix to a fog colour) made that colour near white under
        // a hazy, bright classic sky. Through ll_haze, as the objects beside
        // it (hazeF.glsl's blend uses atten.r, ll_haze the whole atten:
        // TASKS.md), with calcAtmosphericVars in hazeF's eye space
        // (ll_atmos_eye): in world space its glow put a second sun on the sea.
        color = ll_haze(color, ll_atmos_eye(in.world_pos - frame.camera_pos.xyz));
        // the weather's fog over the surface, once: what is seen through it
        // took the water's fog alone (apply_fog)
        color = weather_fog(color, in.world_pos);
    }
    return vec4<f32>(color, 1.0);
}

@fragment
fn fs_water(in: WaterOut) -> @location(0) vec4<f32> {
    return water_pixel(in);
}

struct WaterDepthOut {
    @location(0) color:vec4<f32>,
    @builtin(frag_depth) depth:f32,
};

// The fragment's own 1/w (`@builtin(position).w`) divides, not the w of the
// interpolated world position: on a sheet that crosses the camera's near
// plane, a few millimetres away, the interpolated position is a few
// centimetres off on some drivers (AMD Vulkan), enough to read the water as
// lying behind what it covers. The raster's 1/w is exact, and the reversed
// infinite projection's clip z does not depend on the position at all.
fn water_physical_depth(world:vec3<f32>,inv_w:f32)->f32 {
    let clip=world_clip(world);
    return clamp(clip.z*inv_w,0.0,1.0);
}

@fragment
fn fs_water_unclipped(in:WaterOut)->WaterDepthOut {
    return WaterDepthOut(water_pixel(in),water_physical_depth(in.world_pos,in.clip.w));
}

fn water_interface_depth(inv_w:f32)->f32 {
    // Standard near-clamped depth merges all interfaces before near. This
    // ordering retains their true distance, including millimetre crossings.
    // 1/(1+w) from the fragment's exact 1/w (see water_physical_depth).
    let w=max(inv_w,0.0);
    return w/(w+1.0);
}

struct WaterMaskOut {
    @location(0) color:vec4<f32>,
    @builtin(frag_depth) depth:f32,
};

@fragment
fn fs_water_mask(in:WaterOut)->WaterMaskOut {
    return WaterMaskOut(vec4<f32>(1.0),water_interface_depth(in.clip.w));
}

@fragment
fn fs_water_exclusion(in:VsOut)->WaterMaskOut {
    return WaterMaskOut(vec4<f32>(0.0,0.0,0.0,1.0),water_interface_depth(in.clip.w));
}

@fragment
fn fs_water_interface(in:WaterOut)->@builtin(frag_depth) f32 {
    return water_interface_depth(in.clip.w);
}

// Event history is small; all droplet/bubble trajectories are evaluated on GPU.
struct WaterParticleOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) life: f32,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) level: f32,
    @location(5) normal: vec3<f32>,
};
fn particle_water_level(p:vec2<f32>,level:f32)->f32 {
    if(!water_fx_on(1u)){return level;}
    return level+water_swell(p,water_fx.clock.x,water_fx.counts.w).offset.z*smoothstep(0.08,2.4,level-water_fx_bed(p).x);
}
@vertex
fn vs_water_particle(@builtin(vertex_index) vertex: u32,@builtin(instance_index) instance: u32) -> WaterParticleOut {
    let counts=array<u32,4>(4u,6u,8u,12u); let count=counts[min(water_fx.counts.w,3u)]; let event=water_events[instance/count]; let index=instance%count;
    let age=water_fx.clock.x-event.position.w; let bubble=event.params.y==1.0;
    let entry=event.params.y==5.0;let fan=event.params.y==7.0;
    let footfall=fan && event.params.w>0.5;
    let h=water_fx_hash(vec2<f32>(f32(index)+event.motion.x*8.0,event.position.w*19.0+event.motion.y*8.0));
    let angle=h.x*6.283185; let direction=vec2<f32>(cos(angle),sin(angle));
    var pos=event.position.xyz; var size=0.004+h.y*0.006; var life=0.0;
    var velocity=vec3<f32>(0.0);var elongation=0.0;
    if(bubble && water_fx_on(128u)) {
        let rise=0.22+h.y*0.14;
        pos+=vec3<f32>(direction*0.035*sin(age*2.2+h.x)+event.motion.xy*age*0.025,rise*age);
        size*=1.0+age*0.1;
        life=smoothstep(0.0,0.15,age)*(1.0-smoothstep(2.5,3.0,age));
        life*=smoothstep(0.0,0.04,particle_water_level(pos.xy,event.params.z)-pos.z);
        let bubbles=2u+min(water_fx.counts.w,2u);
        if(index>=bubbles){life=0.0;}
    } else if ((event.params.y==0.0 || entry || fan) && water_fx_on(64u)) {
        var launch=0.85+h.y*0.65+event.motion.w*0.9;
        var horizontal=direction*(0.25+event.motion.w*0.5)+event.motion.xy*0.15;
        var origin=direction*event.params.x*0.5;
        var flight=age;
        if(entry) {
            // Each sector throws droplets through its own rim. Delayed release
            // breaks up the sheet instead of making a simultaneous particle ring.
            let theta=atan2(event.motion.y,event.motion.x)+(h.x-0.5)*event.params.w;
            let radial=vec2<f32>(cos(theta),sin(theta));
            launch=2.0+h.y*1.7+event.motion.w*1.1;
            horizontal=radial*(0.8+h.y*0.7+event.motion.w*0.65);
            origin=radial*event.params.x;
            flight=age-h.x*0.09;
            size=0.009+h.y*0.020;
        } else if(fan) {
            // Walking/strokes push water aside in low fans, rather than throwing
            // an isotropic fountain from the avatar's center.
            let forward=normalize(event.motion.xy+vec2<f32>(0.0001,0.0));
            let side=vec2<f32>(-forward.y,forward.x)*select(-1.0,1.0,index%2u==0u);
            let radial=normalize(forward*(0.15+h.x*0.45)+side);
            launch=0.6+h.y*0.5+event.motion.w*1.4;
            horizontal=radial*(0.45+event.motion.w*1.1)+event.motion.xy*0.06;
            origin=side*event.params.x*0.55+forward*0.12;
            size=0.007+h.y*0.008;
            if(footfall) {
                // A foot slap expels a small, uneven rim; most of the water
                // stays close to the shoe. Faster landings lift it farther.
                let power=sqrt(max(event.motion.w,0.0));
                let theta=6.283185*(f32(index)/f32(count)+h.x*0.12);
                let rim=vec2<f32>(cos(theta),sin(theta));
                launch=0.35+power*1.45+h.y*0.25;
                horizontal=rim*(0.25+power*0.85)+event.motion.xy*0.04;
                origin=rim*event.params.x*0.65;
                flight=age-h.x*0.035;
                size=0.004+h.y*0.006;
            }
        }
        let travel=(1.0-exp(-max(flight,0.0)*1.1))/1.1;
        pos+=vec3<f32>(origin+horizontal*travel,0.018+launch*flight-4.905*flight*flight);
        velocity=vec3<f32>(horizontal*exp(-max(flight,0.0)*1.1),launch-9.81*flight);
        elongation=min(length(velocity)*select(0.010,0.016,entry),select(0.035,0.09,entry));
        life=smoothstep(0.0,0.025,flight)*(1.0-smoothstep(select(0.28,0.7,entry),select(0.65,1.5,entry),flight));
        life*=smoothstep(-0.01,0.025,pos.z-particle_water_level(pos.xy,event.params.z));
        var droplets=select(min(count,max(3u,u32(ceil(event.motion.w*10.0)))),count,entry || fan);
        if(footfall){droplets=min(count,max(4u,2u+u32(ceil(event.motion.w*10.0))));}
        if(index>=droplets){life=0.0;}
    }
    if(age<0.0 || age>3.0){life=0.0;}
    let corners=array<vec2<f32>,6>(vec2<f32>(-1.0,-1.0),vec2<f32>(1.0,-1.0),vec2<f32>(1.0,1.0),vec2<f32>(-1.0,-1.0),vec2<f32>(1.0,1.0),vec2<f32>(-1.0,1.0));
    let corner=corners[vertex%6u];
    let segment=f32(vertex/6u);
    if(entry && index<2u) {
        // Two connected patches per sector leave droplets even at Low quality.
        // Both dives and cannonballs use the same geometry, scaled by impact.
        let radial=normalize(event.motion.xy+vec2<f32>(0.00001,0.0));
        let u=(f32(index)*3.0+segment+corner.x*0.5+0.5)/6.0;
        let top=corner.y*0.5+0.5;
        let theta=atan2(radial.y,radial.x)+(u-0.5)*event.params.w;
        let direction=vec2<f32>(cos(theta),sin(theta));
        let tip=0.9+0.075*sin(theta*7.0+event.position.w*3.0)+0.045*sin(theta*13.0-event.position.w);
        let height=max(0.0,(1.8+event.motion.w*1.05)*age-4.905*age*age)*tip;
        let radius=event.params.x+age*(0.85+event.motion.w*0.3)+top*top*height*0.5;
        pos=vec3<f32>(event.position.xy+direction*radius,event.params.z+0.012+top*height);
        life=smoothstep(0.0,0.035,age)*(1.0-smoothstep(0.65,1.2,age))*smoothstep(0.0,0.05,height);
        if(age<0.0 || !water_fx_on(64u)){life=0.0;}
        var crown:WaterParticleOut;
        crown.clip=world_clip(pos);crown.world=pos;crown.uv=vec2<f32>(u*2.0-1.0,top*2.0-1.0);
        crown.life=life;crown.kind=2u;crown.level=event.params.z;
        crown.normal=normalize(vec3<f32>(direction,-top));
        return crown;
    }
    if(fan && index<2u) {
        let forward=normalize(event.motion.xy+vec2<f32>(0.0001,0.0));
        let side=vec2<f32>(-forward.y,forward.x)*select(-1.0,1.0,index==0u);
        var center=event.position.xy+forward*0.12+side*event.params.x*0.45;
        let top=corner.y*0.5+0.5;
        let across=(segment+corner.x*0.5+0.5)/3.0*2.0-1.0;
        let theta=atan2(side.y,side.x)+across*select(0.65,0.95,footfall);
        let radial=vec2<f32>(cos(theta),sin(theta));
        var height=max(0.0,(1.05+event.motion.w*1.5)*age-4.905*age*age);
        var radius=0.04+age*(0.5+event.motion.w)+top*height*0.65;
        if(footfall) {
            center=event.position.xy+forward*event.params.x*0.2+side*event.params.x*0.25;
            height=max(0.0,(0.35+sqrt(max(event.motion.w,0.0))*1.5)*age-4.905*age*age);
            radius=event.params.x*0.45+age*(0.25+event.motion.w*0.75)+top*height*0.4;
        }
        pos=vec3<f32>(center+radial*radius+event.motion.xy*min(age,0.3)*0.05,event.position.z+0.008+top*height);
        life=smoothstep(0.0,0.025,age)*smoothstep(0.0,select(0.035,0.012,footfall),height);
        if(age<0.0 || !water_fx_on(64u)){life=0.0;}
        var sheet:WaterParticleOut;
        sheet.clip=world_clip(pos);sheet.world=pos;sheet.uv=vec2<f32>(across,corner.y);
        sheet.life=life;sheet.kind=4u;sheet.level=event.params.z;
        sheet.normal=normalize(vec3<f32>(radial,-top*1.3));
        return sheet;
    }
    if(vertex>=6u){size=0.0;elongation=0.0;}
    let projected=vec2<f32>(dot(velocity,frame.cam_right.xyz),dot(velocity,frame.cam_up.xyz));
    let along=normalize(projected+vec2<f32>(0.00001,0.001));
    let across=vec2<f32>(along.y,-along.x);
    let offset=across*corner.x*size+along*corner.y*(size+elongation);
    pos+=frame.cam_right.xyz*offset.x+frame.cam_up.xyz*offset.y;
    var out: WaterParticleOut; out.clip=world_clip(pos);out.world=pos;out.uv=corner;
    out.life=life;out.kind=select(select(0u,3u,entry),1u,bubble);out.level=event.params.z;out.normal=vec3<f32>(0.0,0.0,1.0);
    return out;
}
fn water_particle_color(in: WaterParticleOut) -> vec4<f32> {
    if(in.kind==2u || in.kind==4u) {
        let top=in.uv.y*0.5+0.5;
        let ragged=water_fx_noise(in.world.xy*7.0+vec2<f32>(in.level,top*3.0));
        let fine=water_fx_noise(in.world.xy*19.0+top*2.0);
        let holes=smoothstep(0.14+top*0.43,0.30+top*0.43,ragged*0.7+fine*0.3);
        let edge=smoothstep(0.72,0.98,top)*(0.55+fine*0.45);
        let view=normalize(frame.camera_pos.xyz-in.world);
        let normal=normalize(in.normal+vec3<f32>((ragged-0.5)*0.12,(fine-0.5)*0.12,0.0));
        let fresnel=0.02037+0.97963*pow(1.0-abs(dot(normal,view)),5.0);
        var alpha=(0.22+fresnel*0.28+edge*0.32)*holes*in.life;
        if(in.life<=0.001 || alpha<0.005){discard;}
        let uv=clamp(screen_uv(in.clip.xy)+vec2<f32>(dot(normal,frame.cam_right.xyz),-dot(normal,frame.cam_up.xyz))*0.006*in.life,vec2<f32>(0.001),vec2<f32>(0.999));
        let transmitted=textureSampleLevel(scene_tex,lin_clamp,uv,0.0).rgb;
        let reflection=reflect(-view,normal);
        let reflected=sky_color(vec3<f32>(reflection.xy,abs(reflection.z)));
        let light=frame.sky_horizon.rgb*0.4+frame.sun_color.rgb*max(frame.sun_dir.z,0.0)*0.4;
        let color=mix(transmitted*0.94,reflected,fresnel*0.7)+light*(0.04+edge*select(0.42,0.65,in.kind==4u));
        let depth=scene_depth_at(screen_uv(in.clip.xy));
        if(depth>0.0) {
            let behind=world_from_depth(screen_uv(in.clip.xy),depth);
            alpha*=clamp((distance(behind,frame.camera_pos.xyz)-distance(in.world,frame.camera_pos.xyz))/0.12,0.0,1.0);
        }
        return vec4<f32>(apply_fog(color,in.world)*alpha,alpha);
    }
    let radius=length(in.uv); if(radius>1.0 || in.life<=0.001){discard;}
    var alpha=(1.0-smoothstep(0.2,1.0,radius))*0.4;
    if(in.kind==1u){alpha=exp(-pow((radius-0.8)*14.0,2.0))*0.3+exp(-length(in.uv-vec2<f32>(-0.25,0.3))*18.0)*0.1;}
    let depth=scene_depth_at(screen_uv(in.clip.xy));
    if(depth>0.0){let behind=world_from_depth(screen_uv(in.clip.xy),depth);alpha*=clamp((distance(behind,frame.camera_pos.xyz)-distance(in.world,frame.camera_pos.xyz))/0.15,0.0,1.0);}
    let sphere=normalize(vec3<f32>(in.uv,sqrt(max(1.0-radius*radius,0.001))));
    let normal=frame.cam_right.xyz*sphere.x+frame.cam_up.xyz*sphere.y+normalize(frame.camera_pos.xyz-in.world)*sphere.z;
    let reflected=sky_color(reflect(normalize(in.world-frame.camera_pos.xyz),normal));
    let sun=pow(max(dot(reflect(-normalize(frame.sun_dir.xyz),normal),normalize(frame.camera_pos.xyz-in.world)),0.0),64.0);
    var lighting=reflected*0.35+frame.sun_color.rgb*sun*0.5+frame.sky_horizon.rgb*0.15;
    if(in.kind==3u){lighting+=frame.sky_horizon.rgb*0.32+frame.sun_color.rgb*0.12;alpha*=1.3;}
    alpha*=in.life;
    return vec4<f32>(apply_fog(lighting,in.world)*alpha,alpha);
}
@fragment
fn fs_water_particle(in: WaterParticleOut) -> @location(0) vec4<f32> {
    if(!camera_underwater() && in.world.z<in.level){discard;}
    return water_particle_color(in);
}
@fragment
fn fs_water_particle_under(in: WaterParticleOut) -> @location(0) vec4<f32> {
    if(camera_underwater() || in.world.z>=in.level){discard;}
    return water_particle_color(in);
}

// ------------------------------------------------------------ rain (prototype)
// Drops are not simulated: each instance has a fixed random place in a box
// around the camera, falls at its own steady speed and wraps around the box,
// so rain reaches as far as the box everywhere the camera looks. Streaks bend
// the scene behind them (scene_tex), reflect the sky at grazing angles and
// glint against the sun; they fade into geometry, near the lens and toward
// the box's edges, so the wrap never shows.

const RAIN_BOX: vec3<f32> = vec3<f32>(44.0, 44.0, 30.0);
// How long the eye smears a drop into a streak (s).
const RAIN_EXPOSURE: f32 = 0.05;
// Drops are never drawn thinner than this many pixels (they fade instead).
const RAIN_MIN_PX: f32 = 1.3;

// AURORA_RAIN_DEBUG=1: the wet pass shows the wetness memory instead
// (=snow: why the snow lies or not; =deep: deep snow tinted, `fs_snow_mesh`)
override rain_debug: f32 = 0.0;

// What falls is snow (`RainLook::snow`): the drops pass draws flakes, and
// nothing wets.
fn snowing() -> bool {
    return frame.rain_look.w > 0.25;
}

// Whether any snow may show this frame: falling, or lying in the CPU's
// model of it (renderer.rs `RainWet::advance`, frame.snow_cover.y). The
// memory's texels hold at most `SNOW_PILE_MAX` times that (they melt as it
// does, and when it keeps), so below 1e-4 none reaches the 2 mm
// `snow_lying` draws from, nor deep snow's `SNOW_MESH_SOLID`: in plain rain
// and dry weather the snow's work is skipped (the smooth facing alone reads
// the depth eight times a pixel).
fn snow_about() -> bool {
    return snowing() || frame.snow_cover.y > 1e-4;
}

// While rain melts the lying snow (frame.snow_cover.z bit 1).
fn snow_melting() -> bool {
    return (u32(frame.snow_cover.z + 0.5) & 1u) != 0u;
}

// The puddles are ice: they may freeze (the Ice setting, bit 2) and it
// snows or snow lies.
fn puddles_frozen() -> bool {
    return (u32(frame.snow_cover.z + 0.5) & 2u) != 0u && !snow_melting() && (snowing() || frame.snow_cover.y > 0.05);
}

// How hard it rains, for what water does (the wet ground, puddles, rings,
// splashes): none in snow.
fn rain_liquid() -> f32 {
    return select(frame.rain.x, 0.0, snowing());
}

struct RainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) side: vec3<f32>,
    @location(3) life: f32,
}

fn rain_hash(n: u32) -> u32 {
    var x = n * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

fn rain_rand(n: u32) -> f32 {
    return f32(rain_hash(n) & 0x00ffffffu) / 16777216.0;
}

@vertex
fn vs_rain(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> RainOut {
    let seed = instance * 4u;
    let base = vec3<f32>(rain_rand(seed), rain_rand(seed + 1u), rain_rand(seed + 2u)) * RAIN_BOX;
    // a drop's size (mm): mostly 1-3 mm, a few big ones; its speed is the
    // terminal velocity for that size (Atlas et al. 1973), about 4.6 m/s
    // for the smallest drawn here up to 9 m/s for the biggest
    // heavier rain has bigger drops (Marshall-Palmer: the mean size grows
    // with the rate)
    let heavy = frame.rain.x;
    let snow = snowing();
    var diameter = min(0.9 + heavy * 0.6 - log(1.0 - rain_rand(seed + 3u) * 0.999) * (0.5 + heavy), 6.0);
    var speed = (9.65 - 10.3 * exp(-0.6 * diameter));
    // the wind carries the drops (small ones a little more): the slant from
    // the wind now, the place from all it blew so far (a gust bends the
    // rain, no drop jumps)
    var carried = 0.8 + speed * 0.04;
    if (snow) {
        // flakes of 2 to 12 mm (most about 4), bigger in heavier snow,
        // falling 0.5 to 1.5 m/s (aggregates fall a little faster, Locatelli
        // and Hobbs 1974); light, they go with the air
        let k = rain_rand(seed + 3u);
        diameter = (2.0 + (8.0 + heavy * 2.0) * k * k) * frame.rain_look.w;
        speed = (0.5 + 0.08 * min(diameter, 12.0) + rain_rand(seed + 5u) * 0.3);
        carried = 1.0;
    }
    // ash and other slow falls (1: as before); flakes only, the rain falls
    // as it does
    if (snow) { speed *= fall_speed_scale(); }
    let time = frame.camera_pos.w;
    var velocity = vec3<f32>(frame.rain_wind.zw * carried, -speed);
    // the box is centered on the camera, a little above it; drops keep their
    // world place (parallax) and wrap through its faces
    let cam = frame.camera_pos.xyz;
    let corner = cam - RAIN_BOX * vec3<f32>(0.5, 0.5, 0.35);
    let moved = base + vec3<f32>(frame.rain_wind.xy * carried, -speed * time);
    var pos = corner + (moved - corner - floor((moved - corner) / RAIN_BOX) * RAIN_BOX);
    if (snow) {
        // a flake flutters: it swings round a small circle as it falls (a
        // few to 30 cm, once every 1 to 3 s), wider in the wind's eddies
        let gusty = 1.0 + 0.04 * length(frame.rain_wind.zw);
        let radius = (0.04 + 0.26 * rain_rand(seed + 6u)) * gusty * flutter_scale();
        let turn = 6.2831853 / (1.0 + 2.0 * rain_rand(seed + 7u)) * select(1.0, -1.0, rain_rand(seed + 8u) < 0.5);
        let a = time * turn + rain_rand(seed + 9u) * 6.2831853;
        pos += vec3<f32>(cos(a), sin(a), 0.0) * radius;
        velocity += vec3<f32>(-sin(a), cos(a), 0.0) * radius * turn;
    }

    // a streak: the distance fallen in about 1/16 s, a few millimeters wide,
    // turned around its own axis toward the camera
    let axis = normalize(velocity);
    let to_cam = cam - pos;
    let dist = length(to_cam);
    let side = normalize(cross(axis, to_cam / max(dist, 0.001)) + vec3<f32>(1e-5, 0.0, 0.0));
    // a flake is about as long as it is wide, a little smeared by its motion
    let length_m = select(speed * RAIN_EXPOSURE, diameter * 0.001 + length(velocity) * 0.012, snow);
    // a drop's real width; where that is under RAIN_MIN_PX pixels it is
    // drawn that wide but fainter by as much (its coverage), so far rain
    // turns into a faint haze instead of thick lines
    let clip0 = world_clip(pos);
    let clip1 = world_clip(pos + side);
    let px_per_m = length((clip1.xy / max(clip1.w, 1e-3) - clip0.xy / max(clip0.w, 1e-3)) * frame.screen.xy * 0.5);
    let real = diameter * 0.001;
    let width = max(real, RAIN_MIN_PX / max(px_per_m, 1e-3)) * 0.5;
    let coverage = clamp(real / (width * 2.0), 0.0, 1.0);
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[vertex % 6u];
    let world = pos + side * c.x * width + axis * c.y * length_m * 0.5;

    // fades: right in front of the lens, and toward the box's faces
    let local = abs(pos - (cam + RAIN_BOX * vec3<f32>(0.0, 0.0, 0.15))) / (RAIN_BOX * 0.5);
    let edge = max(max(local.x, local.y), local.z);
    var life = smoothstep(0.35, 1.6, dist) * (1.0 - smoothstep(0.62, 0.95, edge)) * pow(coverage, 0.6);

    var out: RainOut;
    out.clip = world_clip(world);
    out.world = world;
    out.uv = c;
    out.side = side;
    out.life = life;
    return out;
}

// The shelter map is drawn this frame, in the projector map past the
// projectors' (renderer.rs `rain_shelter_map`, features.y its slot + 1).
fn rain_shelter_on() -> bool {
    return frame_features_y() != 0u;
}

// Its slot among the projector maps.
fn rain_shelter_slot() -> u32 {
    return frame_features_y() - 1u;
}

// Its view-projection.
fn rain_shelter_vp() -> mat4x4<f32> {
    return frame.spot_vp[min(rain_shelter_slot(), 15u)];
}

// Its square in the shadow atlas (texels): xy its corner, z its side, as
// projector_shadows.rs `map_origin` packs it (the first four maps in the
// fourth cascade tile, then rows of four below the atlas's cascades).
fn rain_shelter_tile() -> vec3<f32> {
    let size = f32(textureDimensions(shadow_map).x) * 0.5;
    let half = size * 0.5;
    let slot = rain_shelter_slot();
    if (slot < 4u) {
        return vec3<f32>(size + f32(slot % 2u) * half, size + f32(slot / 2u) * half, half);
    }
    let k = slot - 4u;
    return vec3<f32>(f32(k % 4u) * half, size * 2.0 + f32(k / 4u) * half, half);
}

// How much a point is under cover: 1 under a roof, a tree or the ground, 0
// in the open. The shelter map is drawn while it rains (renderer.rs,
// `rain_shelter_map`), seen straight down; outside it, or
// when it is not drawn, nothing shelters.
fn rain_sheltered(world: vec3<f32>) -> f32 {
    if (!rain_shelter_on()) { return 0.0; }
    let lp = rain_shelter_vp() * vec4<f32>(world, 1.0);
    if (lp.w < 0.5) { return 0.0; }
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || ndc.z < 0.0 || ndc.z > 1.0) { return 0.0; }
    let tile = rain_shelter_tile();
    let dims = vec2<f32>(textureDimensions(shadow_map));
    let texel = 1.0 / tile.z;
    var open = 0.0;
    let taps = array<vec2<f32>, 4>(vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(-0.5, 0.5), vec2<f32>(0.5, 0.5));
    for (var i = 0; i < 4; i++) {
        let at = clamp(uv + taps[i] * texel, vec2<f32>(0.5 * texel), vec2<f32>(1.0 - 0.5 * texel));
        open += textureSampleCompareLevel(shadow_map, shadow_sampler, (tile.xy + at * tile.z) / dims, ndc.z - 0.0005);
    }
    return 1.0 - open * 0.25;
}

// A drop blown by the wind comes in slanted, so its cover is what its path
// meets, traced back up against the wind, not only what is straight above
// it: a building leaves a dry zone on its lee side (no drop comes out of a
// wall), and the rain reaches a little way in under an overhang on the
// windward side.
// How far a drop drifts sideways for each metre it falls, in the wind now
// (no more than about 70° from the vertical).
fn rain_slant() -> vec2<f32> {
    // a middling drop falls about 6.5 m/s, a flake about 1 m/s, so the wind
    // lays the snow down far more (up to about 80° from the vertical)
    let fall = select(6.5, 1.0, snowing());
    let cap = select(2.75, 5.5, snowing());
    let slope = frame.rain_wind.zw / fall;
    let flat = dot(slope, slope);
    if (flat < 1e-8) { return vec2<f32>(0.0); }
    return slope * min(1.0, cap / sqrt(flat));
}

// How far sideways a drop's path is tested against the cover, point by
// point (m): evenly enough that a wall or a roof's edge cannot fall between
// two (snow, laid down far more by the wind, goes further).
const RAIN_PATH_OUT = array<f32, 6>(0.6, 1.5, 3.0, 5.0, 8.0, 12.0);

// The points of the path: five for rain, six for snow.
fn rain_path_points() -> i32 {
    return select(5, 6, snowing());
}

// How high up the path point `i` is, for a slant of `slope` (m sideways
// per metre fallen); no higher than 12 m.
fn rain_path_up(i: i32, slope: f32) -> f32 {
    return min(RAIN_PATH_OUT[i] / max(slope, 0.05), 12.0);
}

// The height above which the slanted rain reaches at `xy`: the topmost
// surface there, or higher where cover upwind keeps it off (a surface `top`
// high, `dz` up the path, shelters everything below `top - dz` here).
fn rain_reached_height(xy: vec2<f32>, near_z: f32) -> f32 {
    let here = rain_surface_height(xy, near_z);
    var top = here;
    let s = rain_slant();
    if (top < -1e8 || dot(s, s) < 0.0025) { return top; }
    let slope = length(s);
    for (var i = 0; i < rain_path_points(); i++) {
        let dz = rain_path_up(i, slope);
        let up = rain_surface_height(xy - s * dz, near_z);
        // cover is what stands up out of the ground along the path (a wall,
        // a building, a tree), rising faster than 35° from here: ground that
        // only climbs toward the wind (a hillside, a ramp, a kerb) takes the
        // snow, as snow drifts into a lee. Counted as cover, the slow snow's
        // shallow path left every slope facing away from the wind bare, in
        // stripes along it (the map's texels a stair on it), and the square
        // the map covers bare while all beyond it lay white
        if (up > -1e8 && up - here > 0.7 * RAIN_PATH_OUT[i] + 0.1) { top = max(top, up - dz); }
    }
    return top;
}

fn rain_sheltered_slanted(world: vec3<f32>) -> f32 {
    let straight = rain_sheltered(world);
    let s = rain_slant();
    if (dot(s, s) < 0.0025) { return straight; }
    let slope = length(s);
    // walk up the path against the shelter map's topmost surface. It is
    // blocked where it goes in under cover from the open (a wall's side, an
    // overhang's underside), where it rises up through a surface (the next
    // point is above it, but it was higher than the path's last point: the
    // roof is in between), or where it is still under cover at the top.
    // Starting under cover, it blows in only within the first point (0.6 m
    // sideways): seen from above a wall and an open overhang are the same
    // (the topmost surface over both), so deeper in, under a roof, behind a
    // wall or a door, it stays dry; the rain still blows in a little at a
    // doorway or under an awning.
    var under = straight > 0.5;
    var last_z = world.z;
    for (var i = 0; i < rain_path_points(); i++) {
        let dz = rain_path_up(i, slope);
        let p = world + vec3<f32>(-s * dz, dz);
        let top = rain_surface_height(p.xy, p.z);
        let now = top > p.z + 0.05;
        if (now && !under) { return 1.0; }
        if (!now && under && top > last_z) { return 1.0; }
        if (i == 0 && now && under) { return 1.0; }
        under = now;
        last_z = p.z;
    }
    return select(0.0, 1.0, under);
}

// The light local lights give a drop: some all around it, much more when the
// lamp is behind it seen from the camera (the halo of rain around a street
// light). Point lights only; projectors are left out of the prototype.
fn rain_lamps(world: vec3<f32>, frag: vec2<f32>, view: vec3<f32>) -> vec3<f32> {
    var lights = light_walk(world, frag);
    var sum = vec3<f32>(0.0);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = frame.lights[i];
        let to_l = lt.pos_radius.xyz - world;
        let dist = length(to_l);
        let radius = lt.pos_radius.w;
        if (dist >= radius) { continue; }
        let atten = ll_light_atten(dist / radius, lt.color_falloff.w);
        let behind = max(dot(-view, to_l / max(dist, 1e-4)), 0.0);
        sum += lt.color_falloff.rgb * atten * (0.06 + pow(behind, 8.0) * 1.1);
    }
    return sum;
}

@fragment
fn fs_rain(in: RainOut) -> @location(0) vec4<f32> {
    return rain_streak(in, 0.25);
}

// A drop seen as a streak of water: bends the scene behind, reflects the
// sky, catches the sun and the lamps. `soft`: how far (m) it fades into what
// is behind it.
// A snowflake: a soft white disc lit by the sky, the sun and the lamps
// around (no glass: it scatters the light instead of bending it).
fn snow_flake(in: RainOut, soft: f32) -> vec4<f32> {
    if (in.life <= 0.001) { discard; }
    if (in.world.z < frame.params.y || camera_underwater()) { discard; }
    let d = length(in.uv);
    let tint = snow_tint();
    var alpha = min((1.0 - smoothstep(0.35, 1.0, d)) * in.life * 0.85 * tint.a, 1.0);
    if (alpha <= 0.002) { discard; }
    let view = normalize(frame.camera_pos.xyz - in.world);
    let ambient = frame.sky_zenith.rgb * 0.55 + frame.sky_horizon.rgb * 0.45;
    // lit from all sides; a little brighter seen against the sun (forward
    // scattering through the ice)
    let toward_sun = max(dot(-view, frame.sun_dir.xyz), 0.0);
    let sun = frame.sun_color.rgb * frame.sun_dir.w * (0.3 * max(frame.sun_dir.z, 0.0) + 0.4 * pow(toward_sun, 6.0));
    let lamps = rain_lamps(in.world, in.clip.xy, view);
    let color = (ambient * 0.95 + sun + lamps * 0.7) * tint.rgb;
    alpha *= 1.0 - rain_sheltered_slanted(in.world);
    let suv = screen_uv(in.clip.xy);
    let depth = scene_depth_at(suv);
    if (depth > 0.0) {
        let behind = world_from_depth(suv, depth);
        let cam = frame.camera_pos.xyz;
        alpha *= clamp((distance(behind, cam) - distance(in.world, cam)) / soft, 0.0, 1.0);
    }
    if (alpha < 0.003) { discard; }
    return vec4<f32>(apply_fog(color, in.world) * alpha, alpha);
}

fn rain_streak(in: RainOut, soft: f32) -> vec4<f32> {
    if (snowing()) { return snow_flake(in, soft); }
    if (in.life <= 0.001) { discard; }
    // no rain under the water, nor seen from under it
    if (in.world.z < frame.params.y || camera_underwater()) { discard; }
    // a thin cylinder of water seen from the side: its normal sweeps from
    // the side to the camera across the streak; its ends taper
    let across = in.uv.x;
    let r = 1.0 - across * across;
    if (r <= 0.0) { discard; }
    let view = normalize(frame.camera_pos.xyz - in.world);
    let normal = normalize(in.side * across + view * sqrt(r));
    let taper = 1.0 - smoothstep(0.55, 1.0, abs(in.uv.y));
    let fresnel = 0.02037 + 0.97963 * pow(1.0 - max(dot(normal, view), 0.0), 5.0);

    // what is behind, bent through the drop
    let suv = screen_uv(in.clip.xy);
    let bend = vec2<f32>(dot(normal, frame.cam_right.xyz), -dot(normal, frame.cam_up.xyz)) * 0.012;
    let transmitted = textureSampleLevel(scene_tex, lin_clamp, clamp(suv + bend, vec2<f32>(0.001), vec2<f32>(0.999)), 0.0).rgb;
    // the sky it reflects, and the sun shining through it from behind
    let reflection = reflect(-view, normal);
    let reflected = sky_color(vec3<f32>(reflection.xy, abs(reflection.z)));
    let toward_sun = max(dot(-view, frame.sun_dir.xyz), 0.0);
    let glint = frame.sun_color.rgb * frame.sun_dir.w * (pow(toward_sun, 12.0) * 1.5 + pow(toward_sun, 3.0) * 0.15);
    let ambient = frame.sky_horizon.rgb * 0.12;
    let lamps = rain_lamps(in.world, in.clip.xy, view);
    // the rain's tint colours what is seen through the drop and the light
    // it gives back (white and opaque: the drop of before); a thick liquid
    // (blood, paint) is not seen through: its own colour, lit, with the
    // sky's glint on it
    let tint = rain_tint();
    let thick = liquid_thickness();
    let water = (mix(transmitted * 1.04, reflected, fresnel) + (glint + ambient) * (0.35 + fresnel) + lamps * (0.3 + fresnel * 0.5)) * tint.rgb;
    let sky_light = frame.sky_zenith.rgb * 0.55 + frame.sky_horizon.rgb * 0.45;
    let body = tint.rgb * (sky_light * 0.8 + frame.sun_color.rgb * frame.sun_dir.w * 0.25 + lamps * 0.6) + reflected * fresnel * 0.25 + glint * 0.5;
    let color = mix(water, body, thick);

    // drops a lamp lights stand out of the dark
    let lit = min(dot(lamps, vec3<f32>(0.2126, 0.7152, 0.0722)) * 0.12, 0.15);
    // (opacity above 1 shows more of the drops; a thick liquid hides what
    // is behind it)
    let seen = mix(0.22 + fresnel * 0.55 + lit, 0.95, thick);
    var alpha = min(taper * sqrt(r) * seen * in.life * tint.a, 1.0);
    alpha *= 1.0 - rain_sheltered_slanted(in.world);
    // soft where a drop meets the ground or a wall behind it
    let depth = scene_depth_at(suv);
    var over_water = false;
    if (depth > 0.0) {
        let behind = world_from_depth(suv, depth);
        let cam = frame.camera_pos.xyz;
        alpha *= clamp((distance(behind, cam) - distance(in.world, cam)) / soft, 0.0, 1.0);
        over_water = behind.z < frame.params.y - 0.02;
    }
    if (alpha < 0.003) { discard; }
    if (over_water) {
        // the scene copy holds what is under the water there (the water is
        // drawn after it): no bending, only the light the drop adds
        let lit_only = mix((mix(vec3<f32>(0.0), reflected, fresnel) + (glint + ambient) * (0.35 + fresnel) + lamps * (0.3 + fresnel * 0.5)) * tint.rgb, body, thick);
        return vec4<f32>(apply_fog(lit_only, in.world) * alpha, 0.0);
    }
    return vec4<f32>(apply_fog(color, in.world) * alpha, alpha);
}

// --------------------------------------------------- wet ground (prototype)
// A screen pass over what scene pass A drew: each pixel's place and facing
// come from the depth prepass; where it faces up and the shelter map sees it
// open to the sky, it is drawn wet: darker, with the sky in it. Flat spots of
// a noise pattern collect puddles: mirrors for the sky and the lamps, broken
// by ripple rings.

struct RainWetOut {
    @builtin(position) clip: vec4<f32>,
}

@vertex
fn vs_rain_wet(@builtin(vertex_index) vertex: u32) -> RainWetOut {
    let p = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    var out: RainWetOut;
    out.clip = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

// The Weather quality setting: 0 low, 1 medium, 2 high.
fn rain_quality() -> i32 {
    return i32(frame.rain_look.z + 0.5);
}

// How much of the rings a pixel can show: a pixel covering more than a few
// cm of the surface (far, or at a grazing angle) would turn their crests
// into sparkle; they fade out instead.
fn rain_ring_detail(footprint: f32) -> f32 {
    return 1.0 - smoothstep(0.015, 0.045, footprint);
}

// The distance (m) between the crests of a drop's rings: `fine` near the
// camera, wider where the pixels could not show it (10 cm at most, which is
// what `rain_ring_detail` fades). Only the rings behind a drop's front
// stretch with it: where the front is and how far the crests have run
// through the train do not, so the rings do not slide as the camera moves.
fn rain_ring_spacing(footprint: f32, fine: f32) -> f32 {
    return clamp(footprint * 5.0, fine, 0.105);
}

// How sharply a drop's front rises (m): the same for every layer and every
// spacing, so that the front, which stops this many short of a cell's edge,
// lands where it would near the camera.
const RAIN_RING_LEAD: f32 = 0.027;

// Ripple rings: one drop per `cell` (m), every `period` (s) or so at a random
// time and place. A drop leaves a train of rings, not one: the water it hit
// bobs a few times and each bob sends out a crest. The train's front runs out
// to its reach, the rings behind it follow, fewer and weaker for a small drop,
// and the water they leave behind lies calm. The crests run through the train
// from its back to its front, as water's own do (their phase is faster than
// the group), and weaken as their circles grow. The front and what leads it
// stay within one cell of the drop's: a pixel looks no farther. The cells'
// lattice is turned to an angle of its own for each layer (`salt`: about
// 25, 65 and 12 degrees off the world's axes, a square lattice repeating
// every 90; a salt near an axis brings its rows back) and bent
// by slow noise (up to half a cell each way): square cells along the world's
// axes set the drops out at an even spacing, which showed as a grid along a
// lamp's reflection.
// The bend of the rings' lattice at `xy` (-0.5..0.5 each way), worked
// out once for all the layers.
fn rain_ripple_bend(xy: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(water_fx_noise(xy * 0.35 + vec2<f32>(3.7, 9.1)), water_fx_noise(xy * 0.35 + vec2<f32>(11.3, 1.9))) - 0.5;
}

fn rain_ripples_layer(world_xy: vec2<f32>, time: f32, cell: f32, period: f32, salt: u32, bend: vec2<f32>, fine: f32, spacing: f32) -> vec2<f32> {
    let k = 6.2831853 / spacing;
    let lead = RAIN_RING_LEAD;
    let angle = 0.43 + f32(salt % 1009u) * 0.0061;
    let ca = cos(angle);
    let sa = sin(angle);
    let xy = vec2<f32>(ca * world_xy.x + sa * world_xy.y, ca * world_xy.y - sa * world_xy.x) + bend * cell;
    let base = floor(xy / cell);
    var slope = vec2<f32>(0.0);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let c = base + vec2<f32>(f32(i), f32(j));
            let cell_seed = u32(i32(c.x) * 73856093) ^ u32(i32(c.y) * 19349663) ^ salt;
            // each cell's drops come at their own pace, and each lands
            // somewhere new, bigger or smaller, or not at all (one time in
            // seven): no grid shows
            let own = period * (0.7 + 0.6 * rain_rand(cell_seed + 7u));
            let phase = time / own + rain_rand(cell_seed + 2u);
            let age = fract(phase);
            let seed = cell_seed ^ (u32(i32(floor(phase))) * 2654435761u);
            if (rain_rand(seed + 5u) < 0.15) { continue; }
            let offset = vec2<f32>(rain_rand(seed), rain_rand(seed + 1u));
            let size = 0.5 + rain_rand(seed + 3u);
            let centre = (c + offset) * cell;
            let d = xy - centre;
            let dist = length(d);
            // the front, at most 2.2 leads short of the cell's size
            let radius = age * (cell - 2.2 * lead) * (0.35 + 0.65 * smoothstep(0.5, 1.4, size));
            let x = dist - radius;
            // the train behind the front: three or four rings for a big drop
            let train = min(radius * 0.45 + lead, spacing * (0.6 + 1.2 * smoothstep(0.6, 1.3, size)));
            let edge = x / select(train, lead, x > 0.0);
            let fade = smoothstep(0.0, 0.04, age) * (1.0 - smoothstep(0.5, 1.0, age)) / sqrt(1.0 + radius * 3.0 / cell);
            // none at the drop's very centre, where the slope's direction
            // turns all the way round (a glint on one pixel)
            let ring = exp(-edge * edge) * fade * min(size, 1.0) * smoothstep(0.0, lead, dist);
            // the crests outrun the front by a quarter, counted in crests
            // of the `fine` spacing whatever the pixel's spacing
            slope += d / max(dist, 1e-4) * ring * sin(k * x - 6.2831853 * 0.25 * radius / fine);
        }
    }
    // back from the lattice's turn to the world's axes
    return vec2<f32>(ca * slope.x - sa * slope.y, sa * slope.x + ca * slope.y);
}

// The chop of a downpour, as the slope of two layers of smooth noise (about
// 17 and 10 cm across) drifting different ways, each turned off the world's
// axes: no crest runs on, so nothing lines up (regular waves, even four at
// odd angles, still drew bands across a lamp's reflection).
fn rain_chop_layer(xy: vec2<f32>, angle: f32, scale: f32, drift: vec2<f32>) -> vec2<f32> {
    let ca = cos(angle);
    let sa = sin(angle);
    let p = vec2<f32>(ca * xy.x + sa * xy.y, ca * xy.y - sa * xy.x) * scale + drift;
    // the slope of water_fx_noise worked out with it, from its four corners
    let i = floor(p);
    let f = p - i;
    let w = f * f * (3.0 - 2.0 * f);
    let dw = 6.0 * f * (1.0 - f);
    let a = water_fx_hash(i).x;
    let b = water_fx_hash(i + vec2<f32>(1.0, 0.0)).x;
    let c = water_fx_hash(i + vec2<f32>(0.0, 1.0)).x;
    let d = water_fx_hash(i + vec2<f32>(1.0, 1.0)).x;
    let k = a - b - c + d;
    let g = vec2<f32>(dw.x * (b - a + k * w.y), dw.y * (c - a + k * w.x));
    return vec2<f32>(ca * g.x - sa * g.y, sa * g.x + ca * g.y);
}

fn rain_chop(xy: vec2<f32>, time: f32) -> vec2<f32> {
    return (rain_chop_layer(xy, 0.61, 6.0, vec2<f32>(time * 1.7, -time * 1.1))
        + rain_chop_layer(xy, 2.13, 10.0, vec2<f32>(-time * 2.3, time * 1.9) + 17.0) * 0.7) * 1.1;
}

// A surface of standing water in rain of strength `heavy`: the rings get
// denser as it rains harder (two more layers of them, smaller and quicker,
// come in), and a downpour churns it (a fine, fast chop), so that its
// reflections break up instead of staying a mirror. In a downpour the
// rings give way to the chop: so many drops land that no single ring
// stands out. `footprint`: how much of the surface a pixel covers (m).
fn rain_water_churn(xy: vec2<f32>, time: f32, heavy: f32, footprint: f32) -> vec2<f32> {
    let detail = rain_ring_detail(footprint);
    if (detail <= 0.0) { return vec2<f32>(0.0); }
    // the layers the Weather quality draws: one at Low, two at Medium
    let quality = rain_quality();
    let bend = rain_ripple_bend(xy);
    var slope = rain_ripples_layer(xy, time, 0.6, 1.7, 0u, bend, 0.06, rain_ring_spacing(footprint, 0.06));
    if (quality >= 1 && heavy > 0.1) {
        slope += rain_ripples_layer(xy + vec2<f32>(0.21, 0.37), time, 0.37, 1.1, 0x165667b1u, bend, 0.045, rain_ring_spacing(footprint, 0.045)) * smoothstep(0.1, 0.5, heavy);
    }
    if (quality >= 2 && heavy > 0.4) {
        slope += rain_ripples_layer(xy + vec2<f32>(0.53, 0.11), time, 0.23, 0.7, 0x85ebca6bu, bend, 0.035, rain_ring_spacing(footprint, 0.035)) * smoothstep(0.4, 0.85, heavy);
    }
    slope *= 1.0 - 0.5 * smoothstep(0.6, 1.0, heavy);
    slope += rain_chop(xy, time) * 0.2 * heavy * heavy;
    return slope * detail;
}

// The mist of a downpour over standing water: the splashes of the drops
// whiten a thin layer above it, seen the more the flatter it is looked
// across (the longer the path through it). 0 in light rain.
fn rain_splash_mist(heavy: f32, view_up: f32) -> f32 {
    let h = smoothstep(0.35, 1.0, heavy);
    let path = 0.1 / max(abs(view_up), 0.05);
    return (1.0 - exp(-path * 2.0 * h)) * 0.25;
}

// The splash mist dulls what it covers rather than lighting it: by
// `amount`, its colours go grey at the brightness they had (a mix to the
// sky's grey lifted the dark water by a fifth), which with the rough
// surface takes the contrast out of the reflections. A touch of the sky's
// hue, held near grey: a night or sunset sky would tint the water blue or
// orange. Dry water (amount 0) is returned as it is.
fn rain_dull(c: vec3<f32>, amount: f32) -> vec3<f32> {
    if (amount <= 0.0) { return c; }
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
    let sky = frame.sky_horizon.rgb * 0.75 + frame.sky_zenith.rgb * 0.25;
    let hue = select(vec3<f32>(1.0), clamp(sky / max(dot(sky, lum), 1e-4), vec3<f32>(0.8), vec3<f32>(1.25)), dot(sky, lum) > 1e-4);
    return mix(c, dot(c, lum) * mix(vec3<f32>(1.0), hue, 0.3), amount);
}

// The screen position of `p` and how far behind what the depth prepass
// saw there it is (m, along the view; > 0: behind it). w < 0: off screen.
fn rain_reflect_probe(p: vec3<f32>) -> vec4<f32> {
    let clip = world_clip(p);
    if (clip.w <= 0.0) { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    let ndc = clip.xy / clip.w;
    let suv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (suv.x < 0.0 || suv.x > 1.0 || suv.y < 0.0 || suv.y > 1.0) { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    let d = scene_depth_at(suv);
    if (d <= 0.0) { return vec4<f32>(suv, -1e9, 1.0); }
    let cam = frame.camera_pos.xyz;
    return vec4<f32>(suv, distance(p, cam) - distance(world_from_depth(suv, d), cam), 1.0);
}

// What a puddle mirrors along `r`: a march through the depth prepass. A
// hit is where the ray passes from in front of a surface to behind it,
// refined to where it crosses, and only if that surface is thin there;
// a ray that slips behind an object's edge is not the object (each
// object's reflection would grow a fringe, speckled by the ripples).
fn rain_puddle_reflection(world: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let cam = frame.camera_pos.xyz;
    let start = distance(world, cam);
    // the Weather quality: no march at Low (the sky only), a shorter one
    // at Medium (12 steps reach about 30 m, 20 about 280 m)
    let quality = rain_quality();
    let steps = select(select(20, 12, quality == 1), 0, quality <= 0);
    var t = 0.2;
    var prev_t = 0.0;
    var prev_gap = -1.0;
    for (var k = 0; k < steps; k++) {
        let probe = rain_reflect_probe(world + r * t);
        if (probe.w < 0.0) { break; }
        let gap = probe.z;
        if (gap > 0.0 && prev_gap <= 0.0) {
            // crossed between prev_t and t: halve down to it
            var lo = prev_t;
            var hi = t;
            var at = probe;
            for (var b = 0; b < 5; b++) {
                let mid = (lo + hi) * 0.5;
                let m = rain_reflect_probe(world + r * mid);
                if (m.w < 0.0) { break; }
                if (m.z > 0.0) { hi = mid; at = m; } else { lo = mid; }
            }
            // and only something no nearer the camera than the puddle: the
            // ray goes away from it, it never meets what stands in front
            // (a leg just before a puddle is on screen where the ray is,
            // only just in front of it)
            let surface = distance(world + r * hi, cam) - at.z;
            if (at.z < 0.08 + hi * 0.02 && surface > start - 0.05) {
                return textureSampleLevel(scene_tex, lin_clamp, at.xy, 0.0).rgb;
            }
        }
        prev_gap = gap;
        prev_t = t;
        t *= 1.25;
    }
    return sky_color(vec3<f32>(r.xy, abs(r.z)));
}

// Lamps in wet ground: a highlight per point light, stretched toward the
// viewer into a streak, as on a wet road at night: the film and the
// ripples tilt it every way, but only tilts along the line of sight move
// the reflection much (`across`, `along`: how far it spreads each way, a
// slope's tangent). Sharp in puddles, softer on damp ground.
fn rain_wet_lamps(world: vec3<f32>, frag: vec2<f32>, n: vec3<f32>, view: vec3<f32>, across: f32, along: f32) -> vec3<f32> {
    var t = view - n * dot(view, n);
    t = select(normalize(t), vec3<f32>(1.0, 0.0, 0.0), dot(t, t) < 1e-6);
    let b = cross(n, t);
    let peak = 0.35 / sqrt(across * along);
    var lights = light_walk(world, frag);
    var sum = vec3<f32>(0.0);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = frame.lights[i];
        let to_l = lt.pos_radius.xyz - world;
        let dist = length(to_l);
        if (dist >= lt.pos_radius.w) { continue; }
        let l = to_l / max(dist, 1e-4);
        if (dot(l, n) <= 0.0) { continue; }
        let atten = ll_light_atten(dist / lt.pos_radius.w, lt.color_falloff.w);
        let h = normalize(l + view);
        let hn = max(dot(h, n), 1e-3);
        let sx = dot(h, b) / (across * hn);
        let sy = dot(h, t) / (along * hn);
        sum += lt.color_falloff.rgb * atten * exp(-(sx * sx + sy * sy)) * peak;
    }
    return sum;
}

// The facing from the depth: the nearer neighbour on each axis (no seams
// at edges). Flat on each triangle.
fn rain_depth_normal(uv: vec2<f32>, world: vec3<f32>) -> vec3<f32> {
    let px = frame.screen.zw;
    let r0 = world_from_depth(uv + vec2<f32>(px.x, 0.0), scene_depth_at(uv + vec2<f32>(px.x, 0.0))) - world;
    let l0 = world - world_from_depth(uv - vec2<f32>(px.x, 0.0), scene_depth_at(uv - vec2<f32>(px.x, 0.0)));
    let d0 = world_from_depth(uv + vec2<f32>(0.0, px.y), scene_depth_at(uv + vec2<f32>(0.0, px.y))) - world;
    let u0 = world - world_from_depth(uv - vec2<f32>(0.0, px.y), scene_depth_at(uv - vec2<f32>(0.0, px.y)));
    let dx = select(l0, r0, dot(r0, r0) < dot(l0, l0));
    let dy = select(u0, d0, dot(d0, d0) < dot(u0, u0));
    var n = normalize(cross(dx, dy));
    if (dot(n, frame.camera_pos.xyz - world) < 0.0) { n = -n; }
    return n;
}

// The depth's facing over about 5 cm around (`rain_depth_normal` is each
// triangle's own: where no smooth facing was written, the snow on a blanket
// lay triangle by triangle, a saw along its edge and flat shades across it).
// Across a step to something else, the nearer side.
fn rain_depth_normal_smooth(uv: vec2<f32>, world: vec3<f32>) -> vec3<f32> {
    let dist = max(distance(world, frame.camera_pos.xyz), 0.3);
    let r = clamp(0.05 * frame.screen.y / (1.15 * dist), 1.0, 24.0);
    let px = frame.screen.zw * r;
    let reach = 0.05 * 3.0;
    let r0 = world_from_depth(uv + vec2<f32>(px.x, 0.0), scene_depth_at(uv + vec2<f32>(px.x, 0.0))) - world;
    let l0 = world - world_from_depth(uv - vec2<f32>(px.x, 0.0), scene_depth_at(uv - vec2<f32>(px.x, 0.0)));
    let d0 = world_from_depth(uv + vec2<f32>(0.0, px.y), scene_depth_at(uv + vec2<f32>(0.0, px.y))) - world;
    let u0 = world - world_from_depth(uv - vec2<f32>(0.0, px.y), scene_depth_at(uv - vec2<f32>(0.0, px.y)));
    let fine = rain_depth_normal(uv, world);
    var dx = r0 + l0;
    if (length(r0) > reach || length(l0) > reach) { dx = select(l0, r0, dot(r0, r0) < dot(l0, l0)); }
    var dy = d0 + u0;
    if (length(d0) > reach || length(u0) > reach) { dy = select(u0, d0, dot(d0, d0) < dot(u0, u0)); }
    if (length(dx) > 2.0 * reach || length(dy) > 2.0 * reach) { return fine; }
    var n = normalize(cross(dx, dy));
    if (dot(n, frame.camera_pos.xyz - world) < 0.0) { n = -n; }
    return n;
}

// The wetness memory (renderer.rs `RainWet`): for each cell of a square
// around the camera (`frame.rain_wet`), the height above which surfaces are
// wet (x: the topmost surface the rain reaches, which cover that stays
// raises only slowly, so that an umbrella passing leaves the ground wet) and
// how wet they are (y: rising while it rains, drying for minutes after).
@group(0) @binding(27) var rain_wetness: texture_2d<f32>;

// How deep the snow may lie at most (a share of a full cover): a drift or
// a pile under a roof's edge, twice a full cover at most.
const SNOW_PILE_MAX: f32 = 2.0;

// How much more snow gathers at `xy` than in the open (1: as much; up to
// SNOW_PILE_MAX), on the surface `surface`, `lee` metres under the slanted
// snow's path (`fs_rain_wet_update`). Where real snow piles up:
// - drifts: the wind strips the snow from what it blows over and drops it
//   where it slows, past cover, at the far edge of the lee, where the
//   slanted snow comes down again (a few tens of centimetres under its
//   path); none in calm air;
// - under a roof's edge: snow slides off a roof steeper than about 30°
//   and piles along the ground at its foot, in the open within a metre or
//   so of a cover a metre or more above (the shelter map's topmost
//   surface rising away from here: the roof slopes down toward it).
fn snow_pile(xy: vec2<f32>, surface: f32, lee: f32) -> f32 {
    let wind = clamp(length(frame.rain_wind.zw) / 12.0, 0.0, 1.0);
    let drift = wind * 0.8 * smoothstep(0.03, 0.25, lee) * (1.0 - smoothstep(0.35, 1.0, lee));
    var eave = 0.0;
    let z = frame.camera_pos.z;
    let dirs = array<vec2<f32>, 4>(vec2<f32>(1.0, 0.0), vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, -1.0));
    for (var k = 0; k < 4; k++) {
        // (a slanted wall is no roof: it rises bit by bit from the ground,
        // where a roof's edge is a jump to it. Piled under as one, snow lay
        // in lumps along its foot)
        let a = rain_surface_height(xy + dirs[k] * 0.14, z) - surface;
        let b = rain_surface_height(xy + dirs[k] * 0.27, z) - surface;
        if ((a > 0.12 && a < 0.95) || (b > 0.12 && b < 0.95)) { continue; }
        var near = rain_surface_height(xy + dirs[k] * 0.4, z);
        for (var r = 1; r <= 2; r++) {
            let at = 0.4 * f32(r);
            let far = rain_surface_height(xy + dirs[k] * (at + 0.4), z);
            // over a metre up, and 23 cm higher 40 cm on (30°)
            if (near > surface + 1.0 && far > near + 0.23) {
                eave = max(eave, 1.0 - (at - 0.4) / 0.8 * 0.6);
            }
            near = far;
        }
    }
    return min(1.0 + drift + eave, SNOW_PILE_MAX);
}

// One frame of the memory: the last one, moved with its square, and the
// shelter map's topmost surface now.
@fragment
fn fs_rain_wet_update(in: RainWetOut) -> @location(0) vec4<f32> {
    let size = f32(textureDimensions(rain_wetness).x);
    let extent = frame.rain_wet.z;
    let xy = frame.rain_wet.xy + in.clip.xy / size * extent;
    let step = frame.rain_wet_step;
    let dt = max(step.z, 0.0);
    var wet_h = 1e9;
    var amount = 0.0;
    var snow_depth = 0.0;
    var known = false;
    if (step.z >= 0.0) {
        let uv = (xy - step.xy) / extent;
        if (all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))) {
            let s = textureLoad(rain_wetness, vec2<i32>(uv * size), 0);
            wet_h = s.x;
            amount = s.y;
            snow_depth = s.z;
            known = true;
        }
    }
    // what falls (rain or snow) moves the height it reaches; only rain wets
    let falling = frame.rain.x;
    let heavy = rain_liquid();
    // slanted in the wind: ground in the lee of cover stays dry
    let top = rain_reached_height(xy, frame.camera_pos.z);
    // the snow lies on the topmost surface, and only where the slanted snow
    // reaches it (not in the lee of cover)
    let surface = rain_surface_height(xy, frame.camera_pos.z);
    let seen = top > -1e8 && surface > -1e8;
    // its share of the snow: all of it in the open, less in the lee of
    // cover upwind, the less the deeper the lee (how far above the surface
    // the slanted snow passes there): the slow snow's path is shallow in
    // the wind, so even a low kerb puts metres behind it in the lee, and a
    // town is lee almost everywhere; it fills in toward the open over a
    // metre and a half of lee (behind a wall, little; past a kerb, most).
    // Were the lee kept bare as long as it snows, the shelter map's square
    // stayed bare around me while all beyond it took the region's snow.
    var share = select(1.0, 1.0 - smoothstep(0.05, 1.5, top - surface), seen);
    // and more where it drifts or slides off a roof (`snow_pile`)
    // (only while snow falls or lies: it reads the shelter map 20 times, and
    // the share is the snow's alone)
    if (seen && (snowing() || frame.snow_cover.y > 0.0 || snow_depth > 0.0)) { share *= snow_pile(xy, surface, top - surface); }
    if (!known) {
        // new here (the camera came this way): as wet, and as snowed on, as
        // everywhere else in the open, as if it had been seen all along
        wet_h = select(-1e9, top, top > -1e8);
        amount = step.w;
        // beyond the shelter map's reach (not seen yet): as everywhere in
        // the open, until a real look
        snow_depth = frame.snow_cover.y * share;
    } else if (wet_h < -1e8 && top > -1e8) {
        // only assumed open so far (it came in beyond the shelter map's
        // reach): its first real look decides, at once
        wet_h = top;
        snow_depth *= share;
    } else if (falling > 0.0 && top > -1e8) {
        if (top < wet_h) {
            // something lower opened to the sky: reached from now
            wet_h = top;
        } else {
            // cover that stays: what is under it dries, slowly
            wet_h += (top - wet_h) * (1.0 - exp(-dt / 30.0));
        }
    }
    if (heavy > 0.0) {
        amount += (1.0 - amount) * (1.0 - exp(-dt * (0.5 + heavy) / 8.0));
    } else if (!puddles_frozen()) {
        // dries after; frozen, the water stays as ice
        amount *= exp(-dt / 120.0);
    }
    // the snow: it builds where it falls (the place's reached surface is
    // its topmost, so cover keeps it off), melts after it stops, the faster
    // in rain, which wets what it leaves
    // it builds slowly (about ten minutes to a full cover at full snow), in
    // the lee up to its share; while it snows it does not melt
    if (snowing() && falling > 0.0) {
        snow_depth += max(share - snow_depth, 0.0) * (1.0 - exp(-dt * falling / 600.0));
        // never less than its share of what lies everywhere in the open
        // (the snow so far: a region's weather gives its whole history, so
        // who comes in late sees what has built up)
        snow_depth = max(snow_depth, frame.snow_cover.y * share);
    } else {
        snow_depth *= exp(-dt / select(900.0, 120.0, snow_melting()));
    }
    return vec4<f32>(wet_h, amount, snow_depth, 1.0);
}

// How wet the surface at `world` is from the memory (0..1, blended between
// cells); -1 outside it.
// The memory's cell at `world`, for AURORA_RAIN_DEBUG: yellow, outside the
// memory; red, only assumed open (seen beyond the shelter map); green, wet
// by the memory, blue, dry (under cover); brighter, the wetter.
fn rain_debug_color(world: vec3<f32>) -> vec4<f32> {
    let extent = frame.rain_wet.z;
    let size = textureDimensions(rain_wetness).x;
    let pos = (world.xy - frame.rain_wet.xy) / extent * f32(size);
    if (extent <= 0.0 || any(pos < vec2<f32>(0.0)) || any(pos >= vec2<f32>(f32(size)))) {
        return vec4<f32>(0.6, 0.6, 0.0, 0.6);
    }
    let s = textureLoad(rain_wetness, vec2<i32>(pos), 0);
    if (s.x < -1e8) { return vec4<f32>(0.7, 0.0, 0.0, 0.6) * (0.4 + 0.6 * s.y); }
    let open = smoothstep(-0.3, -0.05, world.z - s.x);
    return vec4<f32>(vec3<f32>(0.0, open, 1.0 - open) * (0.3 + 0.7 * s.y) * 0.6, 0.6);
}

// Why the snow lies or not at `world` (facing `n`), for AURORA_RAIN_DEBUG=snow:
// white, deep snow's own surface; red, none in the memory there (beyond it,
// or none has built up); yellow, too steep by the surface's facing; blue,
// off the surface the shelter map has there (under cover, or above it: what
// stands there is not in the map), purple the same beyond the near map, by
// the height the memory keeps; green, lying (brighter, deeper; darker
// beyond the near map).
fn snow_debug_color(world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    if (on_deep_snow(world)) { return vec4<f32>(0.6, 0.6, 0.6, 0.6); }
    let raw = snow_memory_depth(world.xy);
    if (raw <= 0.002) { return vec4<f32>(0.6, 0.0, 0.0, 0.6); }
    if (smoothstep(0.55, 0.85, n.z) < 0.5) { return vec4<f32>(0.6, 0.5, 0.0, 0.6); }
    let near = rain_shelter_texel(world.xy, world.z).z > 0.5;
    let lying = snow_lying(world + n * 0.05);
    if (lying < 0.5 * raw) {
        return select(vec4<f32>(0.35, 0.0, 0.5, 0.6), vec4<f32>(0.0, 0.15, 0.6, 0.6), near);
    }
    return vec4<f32>(0.0, (0.25 + 0.35 * raw) * select(0.6, 1.0, near), 0.0, 0.6);
}

fn rain_wet_memory(world: vec3<f32>) -> f32 {
    let extent = frame.rain_wet.z;
    if (extent <= 0.0) { return -1.0; }
    let size = textureDimensions(rain_wetness).x;
    let pos = (world.xy - frame.rain_wet.xy) / extent * f32(size) - 0.5;
    if (any(pos < vec2<f32>(0.0)) || any(pos > vec2<f32>(f32(size - 1u)))) { return -1.0; }
    let i = vec2<i32>(floor(pos));
    let f = fract(pos);
    var w = vec4<f32>(0.0);
    let offs = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));
    // (the last row and column: their neighbour clamped, weighted zero)
    let last = vec2<i32>(i32(size) - 1);
    for (var k = 0; k < 4; k++) {
        let s = textureLoad(rain_wetness, min(i + offs[k], last), 0);
        w[k] = smoothstep(-0.3, -0.05, world.z - s.x) * s.y;
    }
    return mix(mix(w.x, w.y, f.x), mix(w.z, w.w, f.x), f.y);
}

// The terrain's heights around the camera (viewer scene/rain_ground.rs):
// `frame.rain` yz its corner, w its size (0: none).
@group(0) @binding(26) var rain_ground: texture_2d<f32>;

// The terrain's height at `xy` (bilinear between half-metre cells); -1e9
// outside the square or the regions.
fn rain_terrain(xy: vec2<f32>) -> f32 {
    let extent = frame.rain.w;
    if (extent <= 0.0) { return -1e9; }
    let uv = (xy - frame.rain.yz) / extent;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return -1e9; }
    let size = i32(textureDimensions(rain_ground).x);
    let pos = clamp(uv * f32(size) - 0.5, vec2<f32>(0.0), vec2<f32>(f32(size - 1)));
    let i = vec2<i32>(floor(pos));
    let j = min(i + vec2<i32>(1), vec2<i32>(size - 1));
    let f = fract(pos);
    let a = textureLoad(rain_ground, i, 0).x;
    let b = textureLoad(rain_ground, vec2<i32>(j.x, i.y), 0).x;
    let c = textureLoad(rain_ground, vec2<i32>(i.x, j.y), 0).x;
    let d = textureLoad(rain_ground, j, 0).x;
    if (min(min(a, b), min(c, d)) < -1e3) { return -1e9; }
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// How deep the terrain's dip at `xy` is: how much lower than the ground
// 1.5 m around it (> 0 in a hollow, < 0 on a hump), and how steep it is
// there (w of the result: rise over run).
fn rain_terrain_shape(xy: vec2<f32>, h: f32) -> vec2<f32> {
    var around = 0.0;
    for (var k = 0; k < 8; k++) {
        let a = f32(k) * 0.7853982;
        around += rain_terrain(xy + vec2<f32>(cos(a), sin(a)) * 1.5);
    }
    let gx = rain_terrain(xy + vec2<f32>(0.5, 0.0)) - rain_terrain(xy - vec2<f32>(0.5, 0.0));
    let gy = rain_terrain(xy + vec2<f32>(0.0, 0.5)) - rain_terrain(xy - vec2<f32>(0.0, 0.5));
    return vec2<f32>(around / 8.0 - h, length(vec2<f32>(gx, gy)));
}

// The ground's shape over about 30 cm around a point, from the depth: its
// facing across several triangles (xyz), how much higher the point is than
// around it (w: > 0 on a bump, < 0 in a dip); none (w 1e3) where both
// points of a side are off the ground (holes in foliage, a narrow gap).
// A point around that is on something standing on the ground (a box's side,
// a stem: much steeper than ground can be) is left out, its opposite stands
// for it mirrored, so that objects keep no dry ring around them.
fn rain_area_shape(uv: vec2<f32>, world: vec3<f32>) -> vec4<f32> {
    let cam = frame.camera_pos.xyz;
    let dist = max(distance(world, cam), 0.5);
    let r = clamp(0.3 * frame.screen.y / (1.15 * dist), 2.0, 40.0);
    let o = r * frame.screen.zw;
    var pr = world_from_depth(uv + vec2<f32>(o.x, 0.0), scene_depth_at(uv + vec2<f32>(o.x, 0.0)));
    var pl = world_from_depth(uv - vec2<f32>(o.x, 0.0), scene_depth_at(uv - vec2<f32>(o.x, 0.0)));
    var pd = world_from_depth(uv + vec2<f32>(0.0, o.y), scene_depth_at(uv + vec2<f32>(0.0, o.y)));
    var pu = world_from_depth(uv - vec2<f32>(0.0, o.y), scene_depth_at(uv - vec2<f32>(0.0, o.y)));
    let n0 = rain_depth_normal(uv, world);
    var br = rain_off_ground(world, pr) || rain_off_plane(world, n0, pr);
    var bl = rain_off_ground(world, pl) || rain_off_plane(world, n0, pl);
    var bd = rain_off_ground(world, pd) || rain_off_plane(world, n0, pd);
    var bu = rain_off_ground(world, pu) || rain_off_plane(world, n0, pu);
    // a lopsided pair: the side much higher or lower than the other is on
    // something else (a plank's or a stone's edge, a low box)
    let zr = abs(pr.z - world.z);
    let zl = abs(pl.z - world.z);
    let zd = abs(pd.z - world.z);
    let zu = abs(pu.z - world.z);
    if (!br && !bl) {
        br = zr > zl * 2.0 + 0.02;
        bl = zl > zr * 2.0 + 0.02;
    }
    if (!bd && !bu) {
        bd = zd > zu * 2.0 + 0.02;
        bu = zu > zd * 2.0 + 0.02;
    }
    if ((br && bl) || (bd && bu)) { return vec4<f32>(0.0, 0.0, 1.0, 1e3); }
    if (br) { pr = world * 2.0 - pl; }
    if (bl) { pl = world * 2.0 - pr; }
    if (bd) { pd = world * 2.0 - pu; }
    if (bu) { pu = world * 2.0 - pd; }
    var n = normalize(cross(pr - pl, pd - pu));
    if (dot(n, cam - world) < 0.0) { n = -n; }
    return vec4<f32>(n, world.z - (pr.z + pl.z + pd.z + pu.z) * 0.25);
}

// A point around is not on the same ground: rising or dropping more than
// about 14 degrees (and 2 cm) from the point; ground that water pools on is
// flatter, so a point on something standing on it (in front of it too: a
// mushroom's cap a metre nearer the camera) is left out.
// `p` is off the plane of the surface at `world` (facing `n`): something in
// front of it or behind (a leg, a step), even where it is not much higher
// for how far away it is
fn rain_off_plane(world: vec3<f32>, n: vec3<f32>, p: vec3<f32>) -> bool {
    let d = p - world;
    return abs(dot(d, n)) > 0.03 + 0.08 * length(d);
}

fn rain_off_ground(world: vec3<f32>, p: vec3<f32>) -> bool {
    return abs(p.z - world.z) > 0.25 * length(p.xy - world.xy) + 0.02;
}

// A surface in the rain. `n`: its smooth facing; `porosity` 0 (glass,
// metal, polished stone: water stays on top, a mirror-like film) to 1
// (grass, soil, cloth: water soaks in, darker and barely shinier), after
// Lagarde's wet surfaces; `level_only`: the facing is only known per
// triangle, so only near-level ground is drawn wet (no facets on avatars).
fn rain_wet_surface(clip: vec2<f32>, uv: vec2<f32>, world: vec3<f32>, n: vec3<f32>, porosity: f32, level_only: bool, build_level: f32) -> vec4<f32> {
    let cam = frame.camera_pos.xyz;
    let dist = distance(world, cam);
    // the cheap reasons to leave a pixel first (no water standing, too far,
    // dry here): the area's shape below reads eight depths
    // the standing water: how long and hard it has rained, not the rain now
    let heavy = frame.rain_wet.w;
    let far = frame.rain_look.y;
    if (heavy <= 0.0 || dist > far || (!level_only && build_level < 0.5)) { return vec4<f32>(0.0); }
    // how wet: the memory (wet for a while after the rain, and under cover
    // that only passed), else the shelter now
    var open = rain_wet_memory(world + n * 0.05);
    if (open < 0.0) { open = (1.0 - rain_sheltered_slanted(world + n * 0.08)) * step(1e-4, rain_liquid()); }
    if (open < 0.01) { return vec4<f32>(0.0); }
    let raining = rain_liquid();
    let area = rain_area_shape(uv, world);
    let smooth_area = area.w < 100.0;
    // per triangle facings (no G-buffer): only smooth, near-level ground,
    // judged over the area, not the triangle
    let up = select(smoothstep(0.5, 0.85, build_level), smoothstep(0.95, 0.985, area.z) * select(0.0, 1.0, smooth_area), level_only);
    let reach = up * open * (1.0 - smoothstep(far * 0.75, far, dist));
    if (reach < 0.01) { return vec4<f32>(0.0); }

    let view = normalize(cam - world);
    let base = textureSampleLevel(scene_tex, lin_clamp, uv, 0.0).rgb;
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);

    // puddles: the low spots of a noise pattern, tiny in a drizzle and
    // spreading as the rain gets heavier; water only pools within about 8
    // degrees of level, its surface level whatever the ground below is
    // shaped like, broken only by the ripples
    let shape = water_fx_noise(world.xy * 0.16) * 0.7 + water_fx_noise(world.xy * 0.55) * 0.3;
    // judged over the area: the blobs' shapes, not the triangles', make the
    // edges; water runs off bumps (a rock's top) and gathers in dips
    var puddle = 0.0;
    // how far inside the puddle's edge a point is, in the pattern's units
    // (0 at the edge, about 0.1 a hand's width in): the ice's rim
    var inside = 0.0;
    let terrain = rain_terrain(world.xy);
    // in snow the switch is the lying snow's: the puddles left are ice,
    // with the Ice setting
    let puddles_on = select(frame.rain_look.x > 0.5, puddles_frozen(), snowing());
    if (!puddles_on) {
        // puddles off (the weather settings)
    } else if (terrain > -1e8 && abs(world.z - terrain) < 0.12) {
        // on the terrain: the blobs of the builds' puddles, moved by the
        // heightmap: a dip fills sooner (2 cm deeper counts as much as a
        // tenth of the pattern), a hump later, steep ground never
        let ts = rain_terrain_shape(world.xy, terrain);
        let pool_level = mix(0.78, 0.53, sqrt(heavy));
        let flat_ground = 1.0 - smoothstep(0.12, 0.25, ts.y);
        inside = shape + clamp(ts.x * 5.0, -0.3, 0.3) - pool_level;
        puddle = smoothstep(0.0, 0.05, inside) * flat_ground;
        puddle *= smoothstep(0.15, 0.4, open);
    } else {
        // on a build (a floor, a road, a roof): the screen's rules
        let pool_level = mix(0.78, 0.53, sqrt(heavy));
        let dip = clamp(-area.w * 4.0, 0.0, 0.15);
        let flat_area = smoothstep(0.95, 0.98, area.z) * select(0.0, 1.0, smooth_area) * (1.0 - smoothstep(0.0, 0.02, area.w))
            * smoothstep(0.985, 0.996, build_level);
        inside = shape + dip - pool_level;
        puddle = smoothstep(0.0, 0.05, inside) * flat_area;
        puddle *= smoothstep(0.15, 0.4, open);
    }

    // damp: how wet each spot is. The cracks hold water first (pixels
    // darker than their surroundings: the gaps between cobbles, the grain
    // of wood), then patches, then all of it as the rain gets heavier.
    let px = frame.screen.zw * 3.0;
    var around = 0.0;
    around += dot(textureSampleLevel(scene_tex, lin_clamp, uv + vec2<f32>(px.x, px.y), 0.0).rgb, lum);
    around += dot(textureSampleLevel(scene_tex, lin_clamp, uv + vec2<f32>(-px.x, px.y), 0.0).rgb, lum);
    around += dot(textureSampleLevel(scene_tex, lin_clamp, uv + vec2<f32>(px.x, -px.y), 0.0).rgb, lum);
    around += dot(textureSampleLevel(scene_tex, lin_clamp, uv + vec2<f32>(-px.x, -px.y), 0.0).rgb, lum);
    around *= 0.25;
    let luma = dot(base, lum);
    let crack = smoothstep(0.05, 0.3, (around - luma) / max(around, 1e-3));
    let patches = water_fx_noise(world.xy * 0.35 + vec2<f32>(17.0, 3.0));
    let soaked = clamp(heavy * 2.2 + crack * 0.6 + (patches - 0.5) * 0.5 - 0.15, 0.0, 1.0);

    // wet things are darker and their colours deeper (the water film stops
    // the light scattering off the surface's roughness), porous ones most
    let darker = base * mix(1.0, mix(0.82, 0.5, porosity), soaked);
    // tinted rain stains what it soaks (white rain, the tint's default,
    // leaves it as it was)
    let stain = mix(vec3<f32>(1.0), rain_tint().rgb, soaked * min(0.35 * rain_tint().a + 0.5 * liquid_thickness(), 1.0));
    let deeper = max(mix(vec3<f32>(dot(darker, lum)), darker, 1.0 + 0.3 * soaked), vec3<f32>(0.0)) * stain;
    // a film of water: a sheen of the sky and the lamps, faint on porous
    // ground; nothing is added where the sky would only lighten it into a
    // haze. The film evens out the surface's small bumps: its facing is
    // halfway to level, so the bevels of normal maps do not each catch a
    // highlight (bright outlines around every stone and leaf).
    let film = soaked * mix(0.35, 0.1, porosity) * mix(1.0, 0.3, liquid_thickness());
    let nf = normalize(mix(n, vec3<f32>(0.0, 0.0, 1.0), 0.5));
    let rd = reflect(-view, nf);
    let fresnel_d = 0.02037 + 0.97963 * pow(1.0 - max(dot(nf, view), 0.0), 5.0);
    let sky = sky_color(vec3<f32>(rd.xy, abs(rd.z)));
    let sheen = max(sky * fresnel_d - deeper * 0.5, vec3<f32>(0.0)) * film;
    let glint_across = mix(0.05, 0.12, porosity);
    let glints = rain_wet_lamps(world, clip, nf, view, glint_across, glint_across * 4.0) * film * 0.15;
    var color = deeper + sheen + glints;

    if (puddle > 0.01 && puddles_frozen()) {
        // ice: a milky, frosted sheet rather than a mirror. Frost grows
        // from the rim, where the ice is thin and froze first, and thins
        // toward the middle; over all of it fine feathery crystals, streaks
        // at two angles (never blots of a coarse noise). The light it
        // scatters clouds what lies under it; its reflections are faint
        // but for the grazing ones, the lamps in it soft.
        let along = max(abs(view.z), 0.05);
        let footprint = dist * 1.15 * frame.screen.w / along;
        // the streaks are 46 cycles a metre across, the frost's bumps 31:
        // gone before a pixel spans half a cycle, else they shimmer
        let fine = 1.0 - smoothstep(0.004, 0.011, footprint);
        let fine_n = 1.0 - smoothstep(0.006, 0.016, footprint);
        let q = world.xy;
        let qa = vec2<f32>(dot(q, vec2<f32>(0.809, 0.588)), dot(q, vec2<f32>(-0.588, 0.809)));
        let qb = vec2<f32>(dot(q, vec2<f32>(-0.276, 0.961)), dot(q, vec2<f32>(-0.961, -0.276)));
        let streak = max(snow_noise(qa * vec2<f32>(7.0, 46.0)), snow_noise(qb * vec2<f32>(7.0, 46.0) + 13.0));
        // the crystals gather in drifts (a soft noise a metre or two
        // across), thickest near the rim
        let drifts = smoothstep(0.35, 0.85, snow_noise(qa * 0.6 + 4.0));
        let feather = mix(0.3, smoothstep(0.62, 0.97, streak), fine) * (0.25 + 0.75 * drifts);
        let rim = 1.0 - smoothstep(0.0, 0.14, inside);
        let frost = clamp(0.12 + rim * 0.75 + feather * (0.25 + 0.4 * rim), 0.0, 1.0);
        let frost_n = vec2<f32>(snow_noise(q * 31.0) - 0.5, snow_noise(q * 29.0 + 7.0) - 0.5) * fine_n;
        let ni = normalize(vec3<f32>(frost_n * 0.08 * (0.3 + frost), 1.0));
        let r = reflect(-view, ni);
        let fresnel = 0.02037 + 0.97963 * pow(1.0 - max(dot(ni, view), 0.0), 5.0);
        let mirrored = rain_puddle_reflection(world + vec3<f32>(0.0, 0.0, 0.02), r);
        let ice_tint = vec3<f32>(0.9, 0.95, 1.0);
        let sky_light = frame.sky_zenith.rgb * 0.6 + frame.sky_horizon.rgb * 0.4;
        // the clouded ice: what is under it, lightened by the light the ice
        // scatters back
        let milky = mix(base * 0.55, sky_light * 0.7, 0.35) * ice_tint;
        let glass = mix(milky, mirrored * ice_tint, 0.08 + fresnel * 0.55) + rain_wet_lamps(world, clip, ni, view, 0.04, 0.08) * 0.6;
        let rime = sky_light * 0.85 + base * 0.15;
        let ice = mix(glass, rime, frost * 0.8);
        color = mix(color, ice, puddle);
    } else if (puddle > 0.01) {
        let along = max(abs(dot(view, vec3<f32>(0.0, 0.0, 1.0))), 0.05);
        let footprint = dist * 1.15 * frame.screen.w / along;
        let ripple = rain_water_churn(world.xy, frame.camera_pos.w, raining, footprint) * puddle * sqrt(raining);
        let np = normalize(vec3<f32>(ripple * 0.06, 1.0));
        let r = reflect(-view, np);
        let fresnel = 0.02037 + 0.97963 * pow(1.0 - max(dot(np, view), 0.0), 5.0);
        let mirrored = rain_puddle_reflection(world + vec3<f32>(0.0, 0.0, 0.02), r);
        // the rain's tint: what the pool lets through of the ground under
        // it takes its colour, and as it thickens (the puddles' opacity)
        // the liquid's own body hides the ground and its surface turns
        // rough, the mirror dimmed and spread into the sky's light (blood
        // darker, opaque, hardly a mirror). Clear water (the defaults)
        // keeps the pool of before.
        let tint = rain_tint();
        let thick = liquid_thickness();
        let sky_light = frame.sky_zenith.rgb * 0.6 + frame.sky_horizon.rgb * 0.4;
        // (the body lit as the ground under it is, so it reads as its own
        // colour in any light, not black)
        // the tint's hue at the ground's brightness, a dark tint a little
        // darker: blood reads red in any light, not black
        let lit = max(dot(base, lum), dot(sky_light, lum) * 0.25);
        let peak = max(max(tint.r, tint.g), max(tint.b, 1e-3));
        let hue = tint.rgb / peak;
        let body = mix(base * 0.3 * tint.rgb, hue * lit * mix(0.45, 0.9, sqrt(min(peak, 1.0))), thick);
        // (a thick liquid is dull: a faint, blurred sheen of the sky, the
        // lamps' highlights small)
        let gloss = mix(1.0, 0.06, thick);
        let reflected = mix(mirrored, sky_light * mix(vec3<f32>(1.0), tint.rgb, 0.5), thick * 0.6);
        let pool = mix(body, reflected, (0.35 + fresnel * 0.6) * gloss) + rain_wet_lamps(world, clip, np, view, 0.025, 0.06 + 0.14 * raining) * gloss;
        color = mix(color, rain_dull(pool, rain_splash_mist(raining, view.z)), puddle);
    }
    let a = reach * max(smoothstep(0.0, 0.15, heavy), puddle);
    return vec4<f32>(color * a, a);
}

// How far the terrain's half-metre heights, read smoothly, may be from the
// terrain drawn at `xy` (m): where it bends (a fold, a crest), by up to its
// bend over half a metre (drawn in larger flat triangles). -1: no terrain
// height there.
fn rain_terrain_bend(xy: vec2<f32>, terrain: f32) -> f32 {
    let around = rain_terrain(xy + vec2<f32>(0.5, 0.0)) + rain_terrain(xy - vec2<f32>(0.5, 0.0))
        + rain_terrain(xy + vec2<f32>(0.0, 0.5)) + rain_terrain(xy - vec2<f32>(0.0, 0.5));
    if (terrain < -1e8 || around < -1e8) { return -1.0; }
    return min(abs(around * 0.25 - terrain) * 2.0, 0.25);
}

// The terrain's smooth facing at `xy`, from its heights half a metre to
// either side (z 0: no terrain height there).
fn rain_terrain_normal(xy: vec2<f32>) -> vec3<f32> {
    let e = rain_terrain(xy + vec2<f32>(0.5, 0.0));
    let w = rain_terrain(xy - vec2<f32>(0.5, 0.0));
    let n = rain_terrain(xy + vec2<f32>(0.0, 0.5));
    let s = rain_terrain(xy - vec2<f32>(0.0, 0.5));
    if (min(min(e, w), min(n, s)) < -1e8) { return vec3<f32>(0.0); }
    return normalize(vec3<f32>(w - e, s - n, 1.0));
}

// The snow lying at `world` from the memory (0..1, blended between cells);
// none outside it.
fn snow_lying(world: vec3<f32>) -> f32 {
    let extent = frame.rain_wet.z;
    if (extent <= 0.0) { return 0.0; }
    let size = textureDimensions(rain_wetness).x;
    let pos = (world.xy - frame.rain_wet.xy) / extent * f32(size) - 0.5;
    if (any(pos < vec2<f32>(0.0)) || any(pos > vec2<f32>(f32(size - 1u)))) { return 0.0; }
    let i = vec2<i32>(floor(pos));
    let f = fract(pos);
    var w = vec4<f32>(0.0);
    let offs = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));
    for (var k = 0; k < 4; k++) {
        w[k] = textureLoad(rain_wetness, i + offs[k], 0).z;
    }
    let depth = mix(mix(w.x, w.y, f.x), mix(w.z, w.w, f.x), f.y);
    if (depth <= 0.002) { return 0.0; }
    // on the topmost surface the snow landed on (the shelter map's), not
    // above it nor below it: what stands there and is not in the map
    // (avatars, what moves) stays clear, what is under cover too; and the
    // wind turning does not move it (the height the rain reaches does).
    // Beyond the map's reach, the height the memory keeps there. Within
    // it, the texels around the point are weighed smoothly (below), so that
    // the snow lies up to walls, plants and the edges of cover with a soft
    // edge, never in the map's squares
    // Far off, the terrain is drawn in fewer and larger triangles, its
    // height drifting from the true one the farther it is: the gate widens
    // past 15 m (none to 40 cm), else the snow missed it in triangles
    // there, in a regular pattern over every distant hill. (Under a roof
    // the ground is metres below: still bare.)
    let far_off = clamp((distance(world, frame.camera_pos.xyz) - 15.0) * 0.012, 0.0, 0.4);
    let st = rain_shelter_texel(world.xy, world.z);
    if (st.z < 0.5) {
        let surface = snow_known_surface(world.xy, i);
        if (surface < -1e8) { return depth; }
        return depth * snow_gate_sloped(world.z - surface, far_off);
    }
    // The 4 x 4 texels around the point, by a tent two texels wide (31 cm):
    // smooth as the point moves, a texel leaving the window at a weight of
    // nothing
    let sp = st.xy - vec2<f32>(0.5);
    let s0 = vec2<i32>(floor(sp));
    let sf = fract(sp);
    var hs: array<f32, 16>;
    for (var k = 0; k < 16; k++) {
        var h = rain_shelter_height_at(s0 + vec2<i32>(k % 4 - 1, k / 4 - 1));
        if (h < -1e8) {
            // beyond the map's reach, or nothing drawn there (bare land):
            // the height the memory keeps there, else the terrain's
            h = snow_known_surface(world.xy, i);
            if (h < -1e8) { return depth; }
        }
        hs[k] = h;
    }
    // Cover well above the point (a roof, a tree's leaves) takes its share
    // of the sky over the window: under a solid roof none comes through,
    // under leaves the snow is thinner where they are thicker, and a roof's
    // edge fades over the window. Judged texel by texel, each leaf in the
    // map left a bare square of 15.6 cm under a tree (a grid of them)
    // (cover measured over the ground's slope where the four nearest texels
    // lie on one: on a steep hill the ground two texels uphill stood 30 cm
    // over the point, and was taken for a roof)
    let q00 = hs[5];
    let q10 = hs[6];
    let q01 = hs[9];
    let q11 = hs[10];
    let level = max(max(q00, q10), max(q01, q11)) - min(min(q00, q10), min(q01, q11));
    let twist = abs((q11 - q01) - (q10 - q00));
    var tilt = vec2<f32>(0.0);
    if (level < 0.45 && twist < 0.06) {
        tilt = vec2<f32>((q10 - q00) + (q11 - q01), (q01 - q00) + (q11 - q10)) * 0.5;
    }
    // how much the surface rises across a texel (m): its steepest edge,
    // the four texels a little uneven or not (not across a jump)
    let rise = select(0.0, max(max(abs(q10 - q00), abs(q11 - q01)), max(abs(q01 - q00), abs(q11 - q10))), level < 0.45);
    var total = 0.0;
    var covered = 0.0;
    var taken = 0.0;
    var counted = 0.0;
    for (var k = 0; k < 16; k++) {
        let d = vec2<f32>(f32(k % 4 - 1), f32(k / 4 - 1)) - sf;
        let w = max(2.0 - abs(d.x), 0.0) * max(2.0 - abs(d.y), 0.0);
        let above = hs[k] - world.z;
        total += w;
        covered += w * smoothstep(0.3, 0.6, above - dot(tilt, d));
        // the surface it lies on, at this point's height: grass and leaves
        // a little above it are left out exactly as the gate fades on that
        // side (as much counted as taken, no hole); one below this point (it
        // stands on a ledge, a plant's top) counts whole against it
        taken += w * snow_gate(-above);
        counted += w * smoothstep(-0.3, -0.05, -above);
    }
    let open = 1.0 - covered / max(total, 1e-6);
    // on smooth ground (level, a slope, a hump), the surface between the
    // four nearest texels' centres, blended: a slope is followed exactly
    // (each texel's own height is flat over its square, a stair on a slope:
    // scales in rows across every slope). The window's weighing is for the
    // jumps (a wall, a ledge, a plant, cover overhead)
    // (the surface the point lies on, by the four nearest: one standing
    // well over it is cover, `open`'s, and counts as the point's own height.
    // Taken as it is, a roof's eave among the four sent the point from one
    // judgement to another texel by texel, and the snow's edge under the
    // eave came out in steps)
    let h00 = select(hs[5], world.z, hs[5] - world.z > 0.3);
    let h10 = select(hs[6], world.z, hs[6] - world.z > 0.3);
    let h01 = select(hs[9], world.z, hs[9] - world.z > 0.3);
    let h11 = select(hs[10], world.z, hs[10] - world.z > 0.3);
    let lo = min(min(h00, h10), min(h01, h11));
    let hi = max(max(h00, h10), max(h01, h11));
    // (20 cm across a texel of 15.6 cm: about 52°, past which the snow
    // slides off anyway)
    // (and the point on it: under a canopy of leaves as level as that, the
    // ground below is found in the window)
    let surface = mix(mix(h00, h10, sf.x), mix(h01, h11, sf.x), sf.y);
    // smooth where they lie on one plane, at any slope (`snow_mesh_surface`:
    // told apart by 20 cm, a hill steeper than about 42° fell to the window's
    // weighing below, bare bands along its contour lines)
    // On the terrain itself, its own height: the shelter map draws it as
    // it is drawn for the shadows, its heights off the terrain seen by a
    // few centimetres along each of its triangles, enough on a steep hill
    // to leave the snow off the surface in strips along them (straight and
    // diagonal). The map still tells what stands over it (`open`), and a
    // surface over the terrain (a floor, a roof) is judged by the map.
    let terrain = rain_terrain(world.xy);
    if (terrain > -1e8) {
        // (and where it bends, a fold or a crest, its half-metre heights read
        // smoothly differ from the terrain drawn, in larger flat triangles,
        // by up to its bend: still blue dashes along a hill's folds)
        let bend = max(rain_terrain_bend(world.xy, terrain), 0.0);
        // (whatever the four nearest texels hold: a leaf among them over the
        // ground under a tree sent the pixel to the window's weighing below,
        // texel by texel, and the snow's edge there came out in squares; what
        // stands over the ground is `open`'s)
        if (abs(world.z - terrain) < 0.1 + bend + far_off) {
            return depth * snow_gate_sloped(world.z - terrain, rise + bend + far_off) * open;
        }
    }
    let plane_fit = rain_shelter_fit(st.xy);
    let one_plane = hi - lo < 0.1 || (plane_fit.h > -1e8 && shelter_planar(plane_fit, s0, vec4<f32>(h00, h10, h01, h11)));
    if (one_plane && surface - world.z < 0.3) {
        return depth * snow_gate_sloped(world.z - surface, rise + far_off) * open;
    }
    // Across a jump (a roof's, a ramp's or a ledge's edge), on the nearest
    // texel's surface carried on along its slope (`shelter_plane_at`):
    // the snow there, fading over the four nearest texels by how many lie
    // on that surface. Weighed by their flat heights, a sloped edge
    // (a pitched roof's gable, a ramp's side) came out in notches, one a
    // texel: on a 35° slope a texel's flat height is up to 16 cm off.
    let plane = select(-1e9, shelter_plane_at(plane_fit, sp), plane_fit.h > -1e8);
    let on_plane = snow_gate(world.z - plane);
    if (plane > -1e8 && on_plane > 0.0) {
        let corner = array<f32, 4>(h00, h10, h01, h11);
        let weight = array<f32, 4>((1.0 - sf.x) * (1.0 - sf.y), sf.x * (1.0 - sf.y), (1.0 - sf.x) * sf.y, sf.x * sf.y);
        let offs = array<vec2<f32>, 4>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0));
        var same = 0.0;
        for (var k = 0; k < 4; k++) {
            // each corner against the plane at its own place, not at the
            // point's height (on a slope that thinned the snow in bands)
            let on = shelter_plane_at(plane_fit, vec2<f32>(s0) + offs[k]);
            same += weight[k] * (1.0 - smoothstep(0.08, 0.2, abs(corner[k] - on)));
        }
        return depth * on_plane * same * open;
    }
    if (counted < 1e-3) { return 0.0; }
    return depth * clamp(taken / counted, 0.0, 1.0) * open;
}

// The surface the snow lies on at `xy` where the shelter map has none: the
// height the memory keeps in its cell `i`, else the terrain's (-1e9: none
// known). Without the terrain, a cell the memory had not seen yet (all of
// them, just after the snow-fill button) laid the ground's snow on whatever
// stood there, avatars too.
fn snow_known_surface(xy: vec2<f32>, i: vec2<i32>) -> f32 {
    let kept = textureLoad(rain_wetness, i, 0).x;
    let terrain = rain_terrain(xy);
    if (kept < -1e8) { return terrain; }
    // The memory keeps one height a cell (25 cm), flat: on a hillside the
    // ground rises within each one, and the snow, which lies within a few
    // centimetres over its surface (`snow_gate`), left the upper part of
    // every cell bare on a slope past about 14°, in bands along the
    // contour lines (a staircase over the hills past the shelter map). On
    // the ground, the terrain's own height, smooth between its half-metre
    // cells; on what stands on it, the memory's heights blended between
    // the four cells around the point where they lie close together.
    if (terrain > -1e8 && abs(kept - terrain) < 0.35) { return terrain; }
    let size = i32(textureDimensions(rain_wetness).x);
    let pos = (xy - frame.rain_wet.xy) / frame.rain_wet.z * f32(size) - 0.5;
    let c = vec2<i32>(floor(pos));
    let f = fract(pos);
    let last = vec2<i32>(size - 1);
    let a = textureLoad(rain_wetness, clamp(c, vec2<i32>(0), last), 0).x;
    let b = textureLoad(rain_wetness, clamp(c + vec2<i32>(1, 0), vec2<i32>(0), last), 0).x;
    let d = textureLoad(rain_wetness, clamp(c + vec2<i32>(0, 1), vec2<i32>(0), last), 0).x;
    let e = textureLoad(rain_wetness, clamp(c + vec2<i32>(1, 1), vec2<i32>(0), last), 0).x;
    let lo = min(min(a, b), min(d, e));
    let hi = max(max(a, b), max(d, e));
    if (lo < -1e8 || hi - lo > 0.3) { return kept; }
    return mix(mix(a, b, f.x), mix(d, e, f.x), f.y);
}

// `snow_gate` on a slope rising `rise` m across one of the shelter map's
// texels: its band widened by that rise. Every height a steep surface is
// judged by (the map's texels, the terrain's grid, a mesh's own detail) is
// off by up to about it, beyond the gate's few centimetres: bare strips
// along a steep hill's triangles and texel rows.
fn snow_gate_sloped(at: f32, rise: f32) -> f32 {
    let e = clamp(rise, 0.0, 0.6);
    return smoothstep(-0.3 - e, -0.05 - e, at) * (1.0 - smoothstep(0.06 + e, 0.16 + e, at));
}

// How much snow a point `at` metres above the topmost surface the snow
// lands on takes: all of it on that surface, none well below it (under
// cover) nor well above it (what stands there and is not in the map).
fn snow_gate(at: f32) -> f32 {
    // (above it, within a few centimetres: the map's surfaces lie on it, a
    // foot standing there does not: it is not in the map, nor any avatar)
    return smoothstep(-0.3, -0.05, at) * (1.0 - smoothstep(0.06, 0.16, at));
}

// Smooth value noise (0..1) for the snow's patches.
fn snow_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = rain_rand(rain_hash(bitcast<u32>(i32(i.x)) * 73856093u ^ bitcast<u32>(i32(i.y)) * 19349663u));
    let b = rain_rand(rain_hash(bitcast<u32>(i32(i.x + 1.0)) * 73856093u ^ bitcast<u32>(i32(i.y)) * 19349663u));
    let c = rain_rand(rain_hash(bitcast<u32>(i32(i.x)) * 73856093u ^ bitcast<u32>(i32(i.y + 1.0)) * 19349663u));
    let d = rain_rand(rain_hash(bitcast<u32>(i32(i.x + 1.0)) * 73856093u ^ bitcast<u32>(i32(i.y + 1.0)) * 19349663u));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// The tile of the lying snow's fine grain (m): Snow 004's lumps again, about
// eight times smaller, turned (no line with the big tile), seen only close.
const SNOW_GRAIN_TILE: f32 = 0.21;

// How far down into deep snow the view met it (0 its top, 1 30 cm and
// more: inside a trench), set by `fs_snow_mesh` for `snow_cover_lit`.
var<private> snow_sunk: f32 = 0.0;
// The view went through deep snow's grid and met none of its snow.
var<private> snow_missed: bool = false;
// The tile of the broken snow round footprints (m).
const SNOW_ROUGH_TILE: f32 = 0.9;
// How deep the snow lies, where it is known (deep snow's own grid), or -1.
var<private> snow_known: f32 = -1.0;
// 1 on deep snow's own grid, whose shape holds the soft rolls already.
var<private> snow_shaped: f32 = 0.0;

// Deep snow (experimental, frame.snow_cover.z bit 4).
fn snow_deep() -> bool {
    return (u32(frame.snow_cover.z + 0.5) & 4u) != 0u;
}

// "Snow settles" off (frame.snow_cover.z bit 8): no lying snow drawn,
// whatever falls (the memory keeps it).
fn snow_hidden() -> bool {
    return (u32(frame.snow_cover.z + 0.5) & 8u) != 0u;
}

// Deep snow's layer under a full cover (m).
const SNOW_DEEP_TOP: f32 = 0.25;

// Fresh snow's soft pillows at `xy` (0 a crease, 1 a mound's top): rounded
// mounds about 40 cm across, a smaller lump on them, their tops round and
// their creases tight (1 - (1 - n)^2), as fresh powder settles. Deep snow
// stands in them (`vs_snow_mesh`), the flat snow is shaded by them
// (`snow_cover_lit`), the same shapes.
fn snow_pillow(xy: vec2<f32>) -> f32 {
    let n = (snow_noise(xy * 2.5) * 0.7 + snow_noise(xy * 5.3 + vec2<f32>(3.1, 7.7)) * 0.3);
    return 1.0 - (1.0 - n) * (1.0 - n);
}

// Snow cover, premultiplied: it lies on what faces up, thinning on slopes
// and gone past about 55° (it slides off: walls and steep roofs stay bare),
// first as a patchy dusting (the noise: grass tips, the high spots), then
// a white blanket; lit by the sky, the sun (with its shadows) and the
// lamps, a few glints toward the sun. `n`: the smooth facing.
fn snow_cover(clip: vec2<f32>, world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let s = snow_cover_lit(clip, world, world, n, n);
    // sand blowing over it (the debris' sand): wisps over what lies
    let k = sand_snakes(world, n);
    return vec4<f32>(k.rgb + s.rgb * (1.0 - k.a), k.a + s.a * (1.0 - k.a));
}

// Sand snakes: in a sandstorm (the debris' sand, `frame.weather_tint[2].w`)
// thin wisps of sand race along the open ground downwind, wavering across
// it; stronger in the gusts. A noise stretched along the wind and scrolled
// with it, on level ground out in the open, within 40 m.
fn sand_snakes(world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let sand = sand_level();
    if (sand <= 0.0) { return vec4<f32>(0.0); }
    let w = frame.rain_wind.zw;
    let speed = length(w);
    if (speed < 1.0 || n.z < 0.7) { return vec4<f32>(0.0); }
    let dist = distance(world, frame.camera_pos.xyz);
    if (dist > 40.0 || rain_sheltered(world + n * 0.05) > 0.5) { return vec4<f32>(0.0); }
    let dir = w / speed;
    let t = frame.camera_pos.w;
    let along = dot(world.xy, dir);
    let across = dot(world.xy, vec2<f32>(-dir.y, dir.x));
    // broad soft ribbons (half a metre across, a few metres long) drifting
    // downwind at about an eighth of the wind's speed, as the grains go
    // along the ground, their meanders fixed (no back and forth); faster or
    // thinner ones raced and shimmered
    let wave = across * 1.1 + 0.6 * sin(along * 0.25);
    let flow = along * 0.18 - t * speed * 0.0225;
    let a = snow_noise(vec2<f32>(flow, wave));
    let b = snow_noise(vec2<f32>(flow * 1.7 + 3.0, wave * 1.6 + 7.0));
    let wisp = smoothstep(0.55, 0.95, a * 0.75 + b * 0.25);
    // gone where a pixel spans a ribbon (they would alias)
    let footprint = dist * 1.15 * frame.screen.w / max(abs(dot(normalize(frame.camera_pos.xyz - world), n)), 0.1);
    let alpha = wisp * sand * (0.5 + 0.5 * weather_gust()) * 0.6 * (1.0 - smoothstep(18.0, 32.0, dist)) * (1.0 - smoothstep(0.15, 0.4, footprint));
    if (alpha < 0.003) { return vec4<f32>(0.0); }
    let sky_light = frame.sky_zenith.rgb * 0.6 + frame.sky_horizon.rgb * 0.4;
    let lit = sky_light * 0.6 + frame.sun_color.rgb * frame.sun_dir.w * max(frame.sun_dir.z, 0.0) * 0.8;
    return vec4<f32>(apply_fog(SAND_COLOUR * lit, world) * alpha, alpha);
}

// `snow_cover` judging where snow lies at `lies_at` by the facing `n` (what
// it lies on) and lighting it at `world` by `lit` (deep snow: its top stands
// some centimetres over the surface the snow lies on, and a footprint's
// walls are steep, but the snow there lies on level ground)
fn snow_cover_lit(clip: vec2<f32>, world: vec3<f32>, lies_at: vec3<f32>, n: vec3<f32>, lit: vec3<f32>) -> vec4<f32> {
    // the screen-space terms (ambient occlusion, contact shadows) were
    // made from the depth under the snow: what it buries would darken it
    screen_share = 0.0;
    contact_share = 0.0;
    // "Snow settles" off: none drawn, whatever falls (it was read from the
    // puddles' switch, rain_look.x, which is the snow's only while it
    // snows: in rain or clear weather the snow melting away showed)
    if (snow_hidden()) { return vec4<f32>(0.0); }
    var depth = snow_known;
    if (depth < 0.0) { depth = snow_lying(lies_at + n * 0.05); }
    if (depth <= 0.002) { return vec4<f32>(0.0); }
    let cam = frame.camera_pos.xyz;
    let dist = distance(world, cam);
    // the snow's own distance, while it snows and while it melts after (it
    // was twice the puddles' then: past the memory, the snow stopped in a
    // line; and it jumped when the snow turned to rain)
    let far = frame.snow_far.x;
    // On the terrain, its smooth facing (from its heights half a metre
    // around): it is drawn in flat triangles, and on a hill near the limit
    // each one's own facing fell either side of it, the snow lying triangle
    // by triangle in a saw
    var facing = n.z;
    // (and lit by it where the facing given turns away from it: seen from
    // below at a grazing angle, a hillside's facing was turned to face the
    // camera, downward, and the snow on it was lit from under, black)
    var up_n = n;
    var lit_n = lit;
    // (only where the facing given is the terrain's, either way round: the
    // foot of a wall, a trunk, a rock or a shoe, within 10 cm of the
    // terrain, took its facing too, and a white band of snow stood up the
    // upright face)
    let terrain = rain_terrain(lies_at.xy);
    if (terrain > -1e8 && abs(lies_at.z - terrain) < 0.1 + max(rain_terrain_bend(lies_at.xy, terrain), 0.0)) {
        let tn = rain_terrain_normal(lies_at.xy);
        if (tn.z > 0.0 && abs(dot(n, tn)) > 0.8) {
            facing = tn.z;
            if (dot(n, tn) < 0.5) { up_n = tn; }
            if (dot(lit, tn) < 0.5) { lit_n = tn; }
        }
    }
    let slope = smoothstep(0.55, 0.85, facing);
    let lying = depth * slope;
    if (lying <= 0.002) { return vec4<f32>(0.0); }
    // the snow's own surface (Snow 004: its normal and height, a tile of
    // 1.6 m), read at the mip the pixel covers: soft lumps and grain
    // the textures' slots: normal and height, colour and roughness
    // (scene/snow_detail.rs packs the second times 4096)
    let packed = u32(frame.snow_cover.w + 0.5);
    let slot = packed % 4096u;
    let color_slot = packed / 4096u;
    var sn = lit_n;
    // how far down between the snow's soft rolls (0..1): the sky reaches
    // less of it (below)
    var trough = 0.0;
    var height = 0.5;
    let along = max(abs(dot(normalize(cam - world), n)), 0.08);
    let footprint = dist * 1.15 * frame.screen.w / along;
    let lod = max(log2(footprint / (1.6 / 512.0)), 0.0);
    // Deep snow (experimental): where the view meets the snow's own surface,
    // a few centimetres above what it lies on, its lumps and footprints
    // standing up from it (parallax), not the surface below
    var xy = world.xy;
    // how high the view meets it (1 the top: a hollow or a print is lower)
    var risen = 1.0;
    // (deep snow is a surface of its own now, `vs_snow_mesh`: drawn before
    // this pass, it is what the depth shows here)
    if (slot > 0u) {
        let t = sample_tex_level(slot, xy / 1.6, lod);
        let tn = t.xyz * 2.0 - vec3<f32>(1.0);
        height = t.w;
        // its bumps over the surface's own facing (the snow lies level-ish)
        // (half as strong as it was: fresh powder is soft, not a crust
        // of sculpted lumps)
        // (over its own facing, deep snow's mounds and edges, not the ground's
        // under it: lit by the ground's, all its shape was lost)
        sn = normalize(lit_n + vec3<f32>(tn.xy * 0.35, 0.0));
        // soft rolls over the whole field, about half a metre across, as
        // fresh snow lies (a snowfield, not a flat textured sheet)
        let r0 = snow_pillow(xy);
        let rx = snow_pillow(xy + vec2<f32>(0.03, 0.0));
        let ry = snow_pillow(xy + vec2<f32>(0.0, 0.03));
        let roll = vec2<f32>(rx - r0, ry - r0) / 0.03 * 0.05 * (1.0 - snow_shaped) * (1.0 - smoothstep(25.0, 50.0, dist));
        sn = normalize(sn - vec3<f32>(roll, 0.0));
        trough = clamp((0.8 - r0) * 1.5, 0.0, 1.0) * (1.0 - smoothstep(25.0, 50.0, dist));
    }
    // a fine powder over the lumps, close by (a granular, loose surface
    // rather than a smooth sculpted one, fresh snow), gone before its tile
    // would repeat into a pattern
    if (slot > 0u && dist < 9.0) {
        let turned = vec2<f32>(xy.x * 0.8 - xy.y * 0.6, xy.x * 0.6 + xy.y * 0.8);
        let grain_lod = max(log2(footprint / (SNOW_GRAIN_TILE / 512.0)), 0.0);
        let near = (1.0 - smoothstep(3.0, 9.0, dist)) * (1.0 - smoothstep(5.0, 7.5, grain_lod));
        if (near > 0.0) {
            let gt = sample_tex_level(slot, turned / SNOW_GRAIN_TILE, grain_lod);
            let gn = gt.xyz * 2.0 - vec3<f32>(1.0);
            sn = normalize(sn + vec3<f32>(gn.xy * 0.3 * near, 0.0));
            height = mix(height, height * (0.7 + 0.6 * gt.w), near);
        }
    }
    // footprints: the snow pressed down, its walls tilting the facing (a
    // dent about as deep as the snow lies, a few centimetres), the thin
    // snow pressed through to what is under it
    var print = snow_pressed(xy);
    // (deep snow's walls are metres of the screen up close: their slope from
    // the same smooth reading they are traced by, or the map's texels show
    // as a grid of lines)
    if (snow_shaped > 0.5 && print.x > 0.002 && dist < 12.0) {
        let o = 0.02;
        print.y = (snow_pressed_smooth(xy + vec2<f32>(o, 0.0)) - snow_pressed_smooth(xy - vec2<f32>(o, 0.0))) / (2.0 * o) * 0.03125;
        print.z = (snow_pressed_smooth(xy + vec2<f32>(0.0, o)) - snow_pressed_smooth(xy - vec2<f32>(0.0, o))) / (2.0 * o) * 0.03125;
    }
    let pressed = print.x * slope;
    if (pressed > 0.001) {
        // (a pile, deeper than a full cover, tilts them no more)
        sn = normalize(sn + vec3<f32>(print.yz * 10.0 * min(lying, 1.0), 0.0));
        height = mix(height, 0.0, pressed * 0.6);
    }
    // disturbed: round a print and on its walls the snow is broken up in
    // crumbs and clods ("Rough Snow Surface"), not lying as it fell
    let rough_slot = u32(frame.snow_far.y + 0.5);
    if (rough_slot > 0u && frame.snow_trail.z > 0.0 && dist < 45.0) {
        let tuv = (xy - frame.snow_trail.xy) / frame.snow_trail.z;
        if (all(tuv >= vec2<f32>(0.0)) && all(tuv <= vec2<f32>(1.0))) {
            let pushed = textureSampleLevel(snow_trail, lin_clamp, tuv, 0.0).g;
            let much = clamp(max(pushed * 2.2, pressed * 1.8), 0.0, 1.0) * min(lying, 1.0) * (1.0 - smoothstep(25.0, 45.0, dist));
            if (much > 0.01) {
                let rough_lod = max(log2(footprint / (SNOW_ROUGH_TILE / 512.0)), 0.0);
                var rt = sample_tex_level(rough_slot, xy / SNOW_ROUGH_TILE, rough_lod);
                var bump = vec3<f32>(rt.xy * 2.0 - vec2<f32>(1.0), 0.0);
                // on a print's walls from the side (laid on them from
                // above, it ran down them in streaks)
                let wall = smoothstep(0.6, 1.8, length(print.yz) * 10.0 * min(lying, 1.0)) * smoothstep(0.02, 0.15, pressed);
                if (wall > 0.01) {
                    let by_x = sample_tex_level(rough_slot, vec2<f32>(world.y, world.z) / SNOW_ROUGH_TILE, rough_lod);
                    let by_y = sample_tex_level(rough_slot, vec2<f32>(world.x, world.z) / SNOW_ROUGH_TILE, rough_lod);
                    let k = print.y * print.y / max(dot(print.yz, print.yz), 1e-8);
                    let bx = by_x.xy * 2.0 - vec2<f32>(1.0);
                    let by = by_y.xy * 2.0 - vec2<f32>(1.0);
                    let side = mix(vec3<f32>(by.x, 0.0, by.y), vec3<f32>(0.0, bx.x, bx.y), k);
                    bump = mix(bump, side, wall);
                    rt = mix(rt, mix(by_y, by_x, k), wall);
                }
                // (the clods reach farther out than the crumbs between
                // them: a ragged border, not a soft ring)
                let on = smoothstep(0.0, 0.3, much - (1.0 - rt.w) * 0.35);
                // (softer down in a print: packed snow, not rock)
                sn = normalize(sn + bump * mix(1.8, 0.8, smoothstep(0.05, 0.4, pressed)) * on);
                height = mix(height, rt.w, on * 0.8);
            }
        }
    }
    // Under a low sun each bump turned from full light to none, the field a
    // patchwork of its red and the sky's blue. Snow lets light through,
    // which evens out the small bumps: nearer the ground's facing then (a
    // print's walls less, they are what shows it)
    let low_sun = 1.0 - smoothstep(0.1, 0.5, frame.sun_dir.z);
    sn = normalize(mix(sn, up_n, mix(0.55, 0.25, smoothstep(0.05, 0.4, pressed)) * low_sun));
    // a dusting fills the hollows first, then covers the bumps
    let patches = snow_noise(xy * 2.3) * 0.65 + snow_noise(xy * 9.1) * 0.35;
    // (the lumps that decide where a dusting lies at a fixed mip: at the
    // view's, the edge would move as the camera turns)
    var lumps_fixed = 0.5;
    if (slot > 0u) { lumps_fixed = sample_tex_level(slot, xy / 1.6, 4.0).w; }
    let gathered = (lying * 1.3 + (0.5 - lumps_fixed) * 0.45 * (1.0 - lying)) * (1.0 - pressed * (1.0 - lying) * 0.85);
    // a dusting (frost, the first snow) is patchy and lets what is under
    // it show; settled snow, from about half its depth, covers it whole
    var cover = max(smoothstep(patches * 0.9, patches * 0.9 + 0.25, gathered), smoothstep(0.4, 0.65, lying));
    cover *= 1.0 - smoothstep(far * 0.8, far, dist);
    if (cover <= 0.002) { return vec4<f32>(0.0); }
    let view = normalize(cam - world);
    let shade = shadow_factor(world, up_n, dist);
    // with the shadow intensity, for what is lit outside the classic sky's
    // sun (`ll_classic_diffuse` lifts its own, in `classic_shadowed`)
    let lifted = shadow_lift(shade);
    // the sun as it lights objects (its colour, at most 1), for the glints
    // and the sheen: the sky's own sun colour is far brighter
    let sunlit = frame.sky_obj_light.rgb * frame.sun_dir.w;
    // glints: a few tiny facets of ice turned toward the sun, each a point
    // somewhere in its cell of 1.7 cm (the whole cell lit drew bright
    // squares up close), no smaller than a pixel and as much light whatever
    // its size (far off: a faint shimmer, not a flicker)
    let cells = xy * 60.0;
    let cell = floor(cells);
    let hash = rain_hash(bitcast<u32>(i32(cell.x)) * 2654435761u ^ bitcast<u32>(i32(cell.y)));
    let g = rain_rand(hash);
    let spot = vec2<f32>(rain_rand(rain_hash(hash ^ 0x9e3779b9u)), rain_rand(rain_hash(hash ^ 0x7f4a7c15u))) * 0.6 + 0.2;
    let pixel = footprint * 60.0;
    let radius = max(0.12, pixel * 0.7);
    let point = (1.0 - smoothstep(radius * 0.5, radius, length(fract(cells) - spot))) * min(0.0144 / (radius * radius), 1.0);
    let half = normalize(frame.sun_dir.xyz + view);
    // close by, many of them, each its own facet turned its own way and
    // lit over a narrow angle only, so they come and go as the view moves
    // (a sparkle); far off, where a pixel spans cells, a soft shimmer
    let tilt = vec2<f32>(rain_rand(rain_hash(hash ^ 0x2545f491u)), rain_rand(rain_hash(hash ^ 0x68e31da4u))) - vec2<f32>(0.5);
    let sharp = 1.0 - smoothstep(0.3, 1.5, pixel);
    let facet = normalize(sn + vec3<f32>(tilt * 0.7 * sharp, 0.0));
    let lobe = mix(40.0, 500.0, sharp);
    let chance = mix(0.985, 0.88, sharp);
    let bright = mix(1.5, 4.0, sharp);
    let glint = step(chance, g) * point * pow(max(dot(facet, half), 0.0), lobe) * sunlit * lifted * bright;
    // the hollows a little shaded, the packed snow of a print greyer
    // (deep snow: the lower the view meets it, the more its walls shade it)
    // (how far into a deep snow trench the view met it)
    risen = 1.0 - snow_sunk;
    // (its hollows half as dark as they were: grey, the snow read as a
    // crust, not powder)
    // (and between the soft rolls a little shaded, the sky reaching less of
    // it: what shows their shape under an overcast sky, where a facing
    // alone barely does)
    let cavity = (0.93 + 0.07 * height) * (1.0 - 0.16 * trough) * (1.0 - 0.4 * pressed) * mix(0.62, 1.0, risen);
    // Snow 004's colour (nearly white, a little blue in the hollows) and
    // roughness: the colour against its mean (about 0.93), so the snow
    // keeps its brightness and only varies; the smoother patches a soft
    // sheen toward the sun
    var albedo = vec3<f32>(1.0);
    var sheen = vec3<f32>(0.0);
    if (color_slot > 0u) {
        let cr = sample_tex_level(color_slot, xy / 1.6, lod);
        // (its colour's variation at 40 %: its blue blotches, at full,
        // spotted every snowfield)
        albedo = mix(vec3<f32>(1.0), clamp(cr.rgb / 0.93, vec3<f32>(0.6), vec3<f32>(1.15)), 0.4);
        let smooth_ = 1.0 - cr.a;
        sheen = sunlit * lifted * pow(max(dot(sn, half), 0.0), mix(12.0, 60.0, smooth_)) * smooth_ * 0.25;
    }
    // lit as the terrain beside it is (the classic sky's atmospherics and
    // haze, or the PBR shading, the lamps with them), its albedo about
    // 0.85: lit by its own light, brighter than all else, it clipped to a
    // flat white and its lumps and colour were lost
    // the snow's tint (ash, coloured snow; white by default)
    let tint = snow_tint();
    // (fresh snow's albedo, about 0.92: 0.85 drew it grey)
    var base = vec3<f32>(0.92) * albedo * cavity * tint.rgb;
    // Snow is translucent. Light goes into it and comes out again
    // nearby, losing its red on the way: the edge between lit and shaded
    // softens, rims and thin walls glow against the sun, and what the sun
    // does not reach (shade, hollows, a trench's floor) turns blue
    var through = vec3<f32>(0.0);
    {
        let l = normalize(frame.sun_dir.xyz);
        let nl = dot(sn, l);
        let blue = vec3<f32>(0.62, 0.84, 1.0);
        // the hollows bluer, not greyer: against the open snow's own
        // cavity (about 0.93: the texture's mean), so open snow stays white
        // (on the cavity itself, every pixel of it turned blue)
        let hollow = min(cavity / 0.93, 1.0);
        base *= pow(vec3<f32>(hollow), vec3<f32>(0.5, 0.15, -0.2));
        // the shade a little blue (lit by the sky, not the sun): where the
        // sun's shadow or the snow's own facing keeps the sun off
        // (low sun on open snow, its facing toward the sun however
        // slightly, stays white: a blue that began at a quarter of full
        // sun tinted a whole field under a low sun)
        let sunned = shade * smoothstep(-0.45, max(min(dot(up_n, l), 0.25), 0.0), nl);
        // (no sun at all: overcast while it snows, or night: half of it,
        // the sky's light only a little blue under cloud)
        base *= mix(vec3<f32>(1.0), vec3<f32>(0.88, 0.94, 1.04), select(1.0 - sunned, 0.5, frame.sun_dir.w <= 0.0));
        // light wrapped past the terminator, and through the rims seen
        // against the sun
        // (only about the terminator itself: the full wrap added a quarter
        // of the sun's light, blue, to every surface under a low sun)
        let wrap = smoothstep(-0.4, 0.0, nl) * (1.0 - smoothstep(0.0, 0.25, nl)) * 0.5;
        let rim = pow(max(dot(-view, l), 0.0), 4.0) * pow(1.0 - max(dot(sn, view), 0.0), 2.0);
        through = base * blue * sunlit * lifted * (wrap * 0.6 + rim * 0.35);
        // and seen edge on, powder brighter, sun or not (light scattered
        // forward through its loose top): the soft white sheen along every
        // mound's flank, what makes it read as fluffy under cloud
        let edge_on = pow(1.0 - max(dot(sn, view), 0.0), 4.0);
        through += base * vec3<f32>(0.92, 0.96, 1.0) * edge_on * 0.12 * (0.35 + 0.65 * max(max(sunlit.r, sunlit.g), sunlit.b));
    }
    var color: vec3<f32>;
    if (is_classic_sky()) {
        let a = ll_atmos(world - cam);
        color = ll_haze(ll_classic_diffuse(base, sn, world, shade, clip, a) + (sheen + glint) * tint.rgb + through, a);
        color = weather_fog(color, world);
    } else {
        color = apply_fog(shade_pbr(base, 0.0, 0.85, 0.85, 1.0, sn, view, world, lifted, clip, false) + (sheen + glint) * tint.rgb + through, world);
    }
    // a thinner tint lets the ground show through (opacity 1: as before)
    let shown = cover * min(tint.a, 1.0);
    return vec4<f32>(color * shown, shown);
}

// ------------------------------------------------- snow footprints
// Where feet were set down in the lying snow: how deep it is pressed (0..1)
// in a map that follows the camera (frame.snow_trail, 3 cm a texel). Each
// frame the last one is read at the same places, filled in by the snow
// still falling (fresh snow covers the prints in some minutes), and the
// feet set down this frame (frame.snow_stamps) press theirs: a rounded
// sole, heel to toe along the foot's heading.
@group(0) @binding(28) var snow_trail: texture_2d<f32>;

// `oval`: a body part's print, its width over its length (0: a foot's sole;
// below 0, a drag joining two of a foot's prints: an oval -`oval` wide with
// a sole's walls, scene/snow_trail.rs `drag_join`).
fn snow_trail_stamp(xy: vec2<f32>, stamp: vec4<f32>, oval: f32) -> f32 {
    let along = vec2<f32>(cos(stamp.z), sin(stamp.z));
    let d = xy - stamp.xy;
    // a drag: a capsule along the move, as wide all along as its sole (an
    // oval narrowed at both ends, and a dragged foot's prints 4 cm apart
    // joined by ovals made a trench whose walls were notched at every join:
    // a saw along it)
    if (oval < 0.0) {
        // (its half length, scene/snow_trail.rs `drag_join`, takes in its
        // round ends)
        let half_wide = max(stamp.w * -oval, 0.03);
        let straight = max(stamp.w - half_wide, 0.0);
        let on = clamp(dot(d, along), -straight, straight);
        return 1.0 - smoothstep(0.6, 1.05, length(d - along * on) / half_wide);
    }
    let a = dot(d, along) / max(stamp.w, 0.04);
    let b = dot(d, vec2<f32>(-along.y, along.x)) / max(stamp.w * select(0.42, abs(oval), oval != 0.0), 0.03);
    // a sole: wider at the ball than the heel; a body part, a drag: an oval
    let width = select(1.0 + 0.18 * a, 1.0, oval != 0.0);
    let r = sqrt(a * a + (b / width) * (b / width));
    // (a body part's edge softer: a rounded dent, not a cut sole). Walls
    // that sloped over the last quarter only met as a sharp crease where
    // two prints overlapped (the deepest of them is kept): a notch at
    // every step along a trail's edge
    return 1.0 - smoothstep(select(0.6, 0.35, oval > 0.0), 1.05, r);
}

// How far past a print's edge the snow it pushed lies at most (m).
const SNOW_PUSH_WIDE: f32 = 0.36;

// How much snow a print pushed aside lies at `xy` (0..1): a bank round it,
// the most ahead of a foot, where it drives into the snow.
fn snow_print_push(xy: vec2<f32>, stamp: vec4<f32>, oval: f32) -> f32 {
    let along = vec2<f32>(cos(stamp.z), sin(stamp.z));
    let d = xy - stamp.xy;
    var r = 0.0;
    var much = 0.7;
    // (m past the print's edge)
    var wide = SNOW_PUSH_WIDE * 0.8;
    if (oval < 0.0) {
        let half_wide = max(stamp.w * -oval, 0.03);
        let straight = max(stamp.w - half_wide, 0.0);
        let on = clamp(dot(d, along), -straight, straight);
        r = length(d - along * on) - half_wide;
    } else {
        let half_len = max(stamp.w, 0.04);
        let half_wide = max(stamp.w * select(0.42, oval, oval != 0.0), 0.03);
        // (as wide a bank ahead as at the sides, not stretched by the
        // print's length)
        let p = vec2<f32>(dot(d, along), dot(d, vec2<f32>(-along.y, along.x)));
        let core = vec2<f32>(max(half_len - half_wide, 0.0), max(half_wide - half_len, 0.0));
        let out_by = p - clamp(p, -core, core);
        r = length(out_by) - min(half_len, half_wide);
        if (oval == 0.0) {
            let ahead = smoothstep(0.1, 0.9, out_by.x / max(length(out_by), 1e-4));
            much = 0.6 + 0.4 * ahead;
            wide = SNOW_PUSH_WIDE * (0.75 + 0.25 * ahead);
        }
    }
    // (its border ragged: crumbs thrown farther here and there)
    let reach = wide * (0.65 + 0.35 * snow_noise(xy * 7.0) + 0.2 * (snow_noise(xy * 19.0) - 0.5));
    return much * smoothstep(-0.03, 0.03, r) * (1.0 - smoothstep(0.05, max(reach, 0.1), r));
}

// The region's footprints drawn into the map around my avatar, each its
// quad (instanced, `MAX_SNOW_PRINTS`), the deepest kept where they meet:
// a rounded sole along the foot's heading, as deep as the snow fallen
// since it was pressed has not filled it in (frame.snow_trail.w: the snow
// fallen so far), only where the foot stood on the snow (its sole at most
// a little above what the snow lies on: not a foot in the air).
// A body part's print (b.w its width over its length: scene/snow_trail.rs
// `body_print`): an oval. b.z how hard it presses (0..1, scene/snow_trail.rs
// `FOOT_PRESS`, `BODY_PRESS`): a foot packs the snow down, a lying body
// or an arm swept through it presses less.
struct PrintOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec2<f32>,
    @location(1) @interpolate(flat) stamp: vec4<f32>,
    @location(2) @interpolate(flat) depth: f32,
    @location(3) @interpolate(flat) oval: f32,
    // the sole's or the body part's height (m)
    @location(4) @interpolate(flat) sole: f32,
};

@vertex
fn vs_snow_print(@builtin(vertex_index) vertex: u32, @location(0) a: vec4<f32>, @location(1) b: vec4<f32>) -> PrintOut {
    var out: PrintOut;
    out.stamp = a;
    out.oval = b.w;
    out.sole = b.x;
    out.depth = exp(-max(frame.snow_trail.w - b.y, 0.0) / 240.0) * clamp(b.z, 0.0, 1.0);
    let surface = rain_surface_height(a.xy, b.x + 1.0);
    // how far above the surface the sole or the underside may be: a foot
    // (its sole's height from its collision volume) or a body part (its
    // press already fades as it lifts, scene/snow_trail.rs `BODY_DOWN_HELD`)
    let above = 0.45;
    // (a drag, b.w < 0: a foot's)
    if (surface > -1e8 && (b.x - surface > above || b.x - surface < -0.5)) { out.depth = 0.0; }
    // A body part pressed at least down to its own underside: deep snow
    // stands its full height over the ground the avatar lies on, and
    // pressed only by its weight (30 to 60 %) the snow left over a lying
    // arm buried it, a snow angel's forearm gone under a ridge with its hand
    // out past it. Held over the snow it still presses by its weight alone.
    if (b.w > 0.0 && surface > -1e8 && out.depth > 0.0) {
        let stands = snow_memory_depth(a.xy) * SNOW_DEEP_TOP * 0.8;
        if (stands > 0.01) {
            let down = clamp((surface + stands - b.x) / stands, 0.0, 1.0);
            out.depth = max(out.depth, down * exp(-max(frame.snow_trail.w - b.y, 0.0) / 240.0));
        }
    }
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[vertex % 6u];
    let along = vec2<f32>(cos(a.z), sin(a.z));
    let side = vec2<f32>(-along.y, along.x);
    let half_len = max(a.w, 0.04);
    // (with the snow it pushed aside round it, `snow_print_push`)
    let past = SNOW_PUSH_WIDE * 1.1;
    var half_wide = half_len * max(0.75, abs(b.w) * 1.25) + past;
    var reach = half_len * 1.25 + past;
    if (b.w < 0.0) {
        // a drag's capsule: its round ends past the move
        half_wide = max(a.w * -b.w, 0.03) * 1.1 + past;
        reach = a.w + half_wide;
    }
    let xy = a.xy + along * c.x * reach + side * c.y * half_wide;
    out.world = xy;
    let uv = (xy - frame.snow_trail.xy) / frame.snow_trail.z;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, select(1.0, 0.0, out.depth < 0.02));
    return out;
}

@fragment
fn fs_snow_print(in: PrintOut) -> @location(0) vec4<f32> {
    var d = snow_trail_stamp(in.world, in.stamp, in.oval) * in.depth;
    var pushed = snow_print_push(in.world, in.stamp, in.oval) * in.depth;
    // The map has no height: every surface over a print read it, and a
    // trail along the ground under a roof's eave showed on the roof above
    // it. Pressed only where nothing stands half a metre over the foot (the
    // shelter map's topmost surface): under cover the ground is bare anyway.
    let st = rain_shelter_texel(in.world, frame.camera_pos.z);
    if (st.z > 0.5) {
        let top = rain_shelter_height_at(vec2<i32>(floor(st.xy)));
        if (top > -1e8 && top - in.sole > 0.5) { d = 0.0; pushed = 0.0; }
    }
    return vec4<f32>(d, pushed, 0.0, 1.0);
}

// How deep the snow is pressed at `xy` (0..1), and its slope there (the
// dent's walls, a texel's rise), from the footprints' map; none outside
// it. Read softly: four bilinear taps 0.75 texel off each way, a tent
// about 7 cm across. The prints meet as the deepest of them (a max, kept
// so a foot's overlapping prints are no deeper than one): read sharp,
// where two overlapped their walls met in a crease, and a row of them
// drew a trail's edge as a saw. The same taps give the slope.
fn snow_pressed(xy: vec2<f32>) -> vec3<f32> {
    let extent = frame.snow_trail.z;
    if (extent <= 0.0) { return vec3<f32>(0.0); }
    let uv = (xy - frame.snow_trail.xy) / extent;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return vec3<f32>(0.0); }
    let o = 0.75 / f32(textureDimensions(snow_trail).x);
    let ll = textureSampleLevel(snow_trail, lin_clamp, uv + vec2<f32>(-o, -o), 0.0).r;
    let rl = textureSampleLevel(snow_trail, lin_clamp, uv + vec2<f32>(o, -o), 0.0).r;
    let lh = textureSampleLevel(snow_trail, lin_clamp, uv + vec2<f32>(-o, o), 0.0).r;
    let rh = textureSampleLevel(snow_trail, lin_clamp, uv + vec2<f32>(o, o), 0.0).r;
    // (the taps 1.5 texels apart; the slope the rise over 3.1 cm, whatever
    // the map's texel: by the texel, the walls' facing changed with its reach)
    let per = 0.03125 * f32(textureDimensions(snow_trail).x) / extent / 3.0;
    return vec3<f32>((ll + rl + lh + rh) * 0.25, (rl + rh - ll - lh) * per, (lh + rh - ll - rl) * per);
}

// Snow over what the wet pass drew there (premultiplied, over).
fn with_snow(wet: vec4<f32>, snow: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(snow.rgb + wet.rgb * (1.0 - snow.a), snow.a + wet.a * (1.0 - snow.a));
}

// The flat snow over the wet pass's pixel, by the depth's smooth facing,
// and the sand's wisps (`snow_cover`): none of their work while neither can
// show (`snow_about`, `sand_level`).
fn rain_flat_snow(clip: vec2<f32>, uv: vec2<f32>, world: vec3<f32>) -> vec4<f32> {
    if (!snow_about() && sand_level() <= 0.0) { return vec4<f32>(0.0); }
    return snow_cover(clip, world, rain_depth_normal_smooth(uv, world));
}

// Whether the wet pass's pixel is deep snow's (`deep_snow_over`): none
// while no snow can lie.
fn rain_deep_snow(world: vec3<f32>) -> f32 {
    if (!snow_about()) { return 0.0; }
    return deep_snow_over(world);
}

// Without the G-buffer (screen-space reflections off): the depth's facing,
// near-level ground only, a middling porosity.
@fragment
fn fs_rain_wet(in: RainWetOut) -> @location(0) vec4<f32> {
    let uv = screen_uv(in.clip.xy);
    let depth = scene_depth_at(uv);
    if (depth <= 0.0) { discard; }
    let world = world_from_depth(uv, depth);
    if (world.z < frame.params.y) { discard; }
    if (rain_debug > 1.5 && rain_debug < 2.5) { return snow_debug_color(world, rain_depth_normal(uv, world)); }
    if (rain_debug > 0.5 && rain_debug < 1.5) { return rain_debug_color(world); }
    let deep = rain_deep_snow(world);
    if (deep > 0.5) { discard; }
    if (deep > 0.1) {
        let thin = snow_cover(in.clip.xy, world, rain_depth_normal_smooth(uv, world));
        if (thin.a < 0.01) { discard; }
        return thin;
    }
    let n = rain_depth_normal(uv, world);
    // (the wet ground through the weather's fog; the snow lying fogs itself)
    let out = with_snow(weather_fog_layer(rain_wet_surface(in.clip.xy, uv, world, n, 0.6, true, 1.0), world), rain_flat_snow(in.clip.xy, uv, world));
    if (out.a < 0.01) { discard; }
    return out;
}

// With the G-buffer the screen-space reflections read (object.wgsl
// `gbuffer`: the smooth, normal-mapped facing, roughness, metallic): the
// real shape and material of every surface. Where nothing wrote it (its
// clear value: up, rough, not metallic), the depth's facing as above.
@group(3) @binding(0) var rain_gbuf: texture_2d<f32>;

fn rain_oct_decode(e_in: vec2<f32>) -> vec3<f32> {
    let e = e_in * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// How level a build is all around a point: the least upward of the smooth
// facings (G-buffer) at the point and at eight points about 15 and 30 cm
// around it. A floor faces up everywhere; a log, a rock's top or a mound
// curves away within a few centimetres. Points on something standing on
// the floor (much higher or lower) are left out, as in `rain_area_shape`.
fn rain_build_level(uv: vec2<f32>, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let dist = max(distance(world, frame.camera_pos.xyz), 0.5);
    let r = clamp(0.3 * frame.screen.y / (1.15 * dist), 2.0, 40.0);
    // the median of the facings around (how level), not the least level
    // nor the mean: a normal map's bevels (the edges of every tile, glyph
    // and plank) catch a sample or two here and there, and either would
    // stamp copies of the pattern, offset by the samples' reach, into the
    // puddles; a curved build (a log) tilts most of them. Water lies flat
    // on the surface, whatever its texture shows.
    var zs: array<f32, 9>;
    zs[0] = n.z;
    var count = 1;
    for (var k = 0; k < 8; k++) {
        let a = f32(k) * 0.7853982;
        let reach = select(r, r * 0.5, (k & 1) == 1);
        let at = uv + vec2<f32>(cos(a), sin(a)) * reach * frame.screen.zw;
        let d = scene_depth_at(at);
        if (d <= 0.0) { continue; }
        let p = world_from_depth(at, d);
        if (rain_off_ground(world, p)) { continue; }
        let g = textureLoad(rain_gbuf, vec2<i32>(at * frame.screen.xy), 0);
        if (abs(g.x - 0.5) < 0.004 && abs(g.y - 0.5) < 0.004 && g.z > 0.996 && g.w < 0.004) { continue; }
        var gn = rain_oct_decode(g.xy);
        if (dot(gn, frame.camera_pos.xyz - p) < 0.0) { gn = -gn; }
        // insert, keeping them sorted
        var j = count;
        while (j > 0 && zs[j - 1] > gn.z) {
            zs[j] = zs[j - 1];
            j--;
        }
        zs[j] = gn.z;
        count++;
    }
    return zs[count / 2];
}

@fragment
fn fs_rain_wet_g(in: RainWetOut) -> @location(0) vec4<f32> {
    let uv = screen_uv(in.clip.xy);
    let depth = scene_depth_at(uv);
    if (depth <= 0.0) { discard; }
    let world = world_from_depth(uv, depth);
    if (world.z < frame.params.y) { discard; }
    let g = textureLoad(rain_gbuf, vec2<i32>(in.clip.xy), 0);
    let cleared = abs(g.x - 0.5) < 0.004 && abs(g.y - 0.5) < 0.004 && g.z > 0.996 && g.w < 0.004;
    if (rain_debug > 1.5 && rain_debug < 2.5) {
        // the facing the snow is judged by below, the G-buffer's where it has one
        var dn = rain_depth_normal(uv, world);
        if (!cleared) {
            dn = rain_oct_decode(g.xy);
            if (dot(dn, frame.camera_pos.xyz - world) < 0.0) { dn = -dn; }
        }
        return snow_debug_color(world, dn);
    }
    if (rain_debug > 0.5 && rain_debug < 1.5) { return rain_debug_color(world); }
    let deep = rain_deep_snow(world);
    if (deep > 0.5) { discard; }
    if (deep > 0.1) {
        let thin = snow_cover(in.clip.xy, world, rain_depth_normal_smooth(uv, world));
        if (thin.a < 0.01) { discard; }
        return thin;
    }
    var out: vec4<f32>;
    if (cleared) {
        let flat_n = rain_depth_normal(uv, world);
        out = with_snow(weather_fog_layer(rain_wet_surface(in.clip.xy, uv, world, flat_n, 0.6, true, 1.0), world), rain_flat_snow(in.clip.xy, uv, world));
    } else {
        var n = rain_oct_decode(g.xy);
        if (dot(n, frame.camera_pos.xyz - world) < 0.0) { n = -n; }
        // rough reads as porous; metal never soaks anything up
        let porosity = clamp((g.z - 0.15) / 0.7, 0.0, 1.0) * (1.0 - g.w);
        // the median around says whether a surface is level, but only one
        // that is itself near level: a leg in front of the ground is mostly
        // ground around it. Its own facing is the G-buffer's, smooth across
        // the triangles (the depth's normal is flat on each, and drew the
        // triangles of avatars and round meshes); with some room, so that a
        // normal map's bevels on level ground do not punch holes
        // (only where water may stand: some standing, a facing near level;
        // a wall needs no eight samples to be told it holds none)
        var level = 0.0;
        if (frame.rain_wet.w > 0.0 && n.z + 0.1 >= 0.5) {
            level = min(rain_build_level(uv, world, n), n.z + 0.1);
        }
        var snow = vec4<f32>(0.0);
        if (snow_about() || sand_level() > 0.0) { snow = snow_cover(in.clip.xy, world, n); }
        out = with_snow(weather_fog_layer(rain_wet_surface(in.clip.xy, uv, world, n, porosity, false, level), world), snow);
    }
    if (out.a < 0.01) { discard; }
    return out;
}

// ------------------------------------------------- rain on water (prototype)
// The rain on the water (`water_pixel`), open to the sky: xy the puddles'
// rings and chop (`rain_water_churn`) as a slope added to its waves, within
// 45 m (past it the pixels are too coarse to show them); z how much a
// downpour dulls its reflection (0..1), out to 200 m, standing for the
// roughness too fine to draw there; w its splash mist (`rain_splash_mist`). Light rain draws rings on a clear surface; a
// downpour roughens and greys it, as rain on a lake does.
fn rain_on_water(world: vec3<f32>, footprint: f32, view_up: f32) -> vec4<f32> {
    let heavy = rain_liquid();
    if (heavy <= 0.0) { return vec4<f32>(0.0); }
    let dist = distance(world, frame.camera_pos.xyz);
    let far = 1.0 - smoothstep(120.0, 200.0, dist);
    if (far <= 0.0) { return vec4<f32>(0.0); }
    // the shelter map is read near only (its lookup over all the water out
    // to 200 m cost a fifth of a millisecond): farther, water under a roof
    // is too small to tell from the open
    var open = far;
    if (dist < 60.0) {
        open *= mix(1.0 - rain_sheltered_slanted(world + vec3<f32>(0.0, 0.0, 0.1)), 1.0, smoothstep(45.0, 60.0, dist));
    }
    let reach = 1.0 - smoothstep(30.0, 45.0, dist);
    var slope = vec2<f32>(0.0);
    if (reach > 0.0) {
        slope = rain_water_churn(world.xy, frame.camera_pos.w, heavy, footprint) * (0.35 * sqrt(heavy) * reach * open);
    }
    return vec4<f32>(slope, smoothstep(0.35, 1.0, heavy) * open, rain_splash_mist(heavy, view_up) * open);
}


// ------------------------------------------------------ splashes (prototype)
// Each instance is a place where drops keep landing, one at a time: every
// period it lands at a new random spot of a square around the camera
// (fixed in the world, like the drops' box) and throws a few droplets up and
// out, which fall back under gravity within a quarter of a second. Where it
// lands is the top of whatever is there, read from the shelter map (a roof,
// an awning, a table, the ground), or the water if that is higher.

const SPLASH_AREA: f32 = 36.0;
const SPLASH_DROPLETS: u32 = 6u;
const SPLASH_LIFE: f32 = 0.28;

fn rain_splash_none() -> RainOut {
    var out: RainOut;
    out.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
    out.world = vec3<f32>(0.0);
    out.uv = vec2<f32>(0.0);
    out.side = vec3<f32>(1.0, 0.0, 0.0);
    out.life = 0.0;
    return out;
}

// Height (m) of the topmost surface at `xy` in the shelter map; none when
// the map is not there or sees nothing below.
// The shelter map's texel under `xy`, as a texel position (xy, the texel
// containing it at its floor) in the shadow atlas; z 1 when it is in the
// map, 0 when not.
fn rain_shelter_texel(xy: vec2<f32>, near_z: f32) -> vec3<f32> {
    if (!rain_shelter_on()) { return vec3<f32>(0.0); }
    let m = rain_shelter_vp();
    let lp = m * vec4<f32>(xy, near_z, 1.0);
    if (lp.w < 0.5) { return vec3<f32>(0.0); }
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) { return vec3<f32>(0.0); }
    let tile = rain_shelter_tile();
    return vec3<f32>(tile.xy + uv * tile.z, 1.0);
}

// The height of the topmost surface in the shelter map's texel `at` (kept
// within the map's square of the atlas), -1e9 where nothing was drawn.
fn rain_shelter_height_at(at: vec2<i32>) -> f32 {
    let m = rain_shelter_vp();
    let tile = rain_shelter_tile();
    let lo = vec2<i32>(tile.xy);
    let hi = vec2<i32>(tile.xy + vec2<f32>(tile.z)) - vec2<i32>(1);
    let d = textureLoad(shadow_map, clamp(at, lo, hi), 0);
    if (d >= 0.999) { return -1e9; }
    return (d - m[3].z) / m[2].z;
}

fn rain_surface_height(xy: vec2<f32>, near_z: f32) -> f32 {
    if (!rain_shelter_on()) { return -1e9; }
    let m = rain_shelter_vp();
    let lp = m * vec4<f32>(xy, near_z, 1.0);
    if (lp.w < 0.5) { return -1e9; }
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) { return -1e9; }
    let tile = rain_shelter_tile();
    // within the shelter map's own square, not the whole atlas (a texel past
    // its edge is another map's)
    let lo = vec2<i32>(tile.xy);
    let hi = vec2<i32>(tile.xy + vec2<f32>(tile.z)) - vec2<i32>(1);
    let at = clamp(vec2<i32>(tile.xy + uv * tile.z), lo, hi);
    let d = textureLoad(shadow_map, at, 0);
    if (d >= 0.999) { return -1e9; }
    // the map's depth is m[2].z * z + m[3].z (seen straight down)
    return (d - m[3].z) / m[2].z;
}

// The highest surface at `xy`, the terrain's where nothing stands there: x
// its height, y 1 where it is known (in the shelter map's square).
fn snow_floor_at(xy: vec2<f32>) -> vec2<f32> {
    if (!rain_shelter_on()) { return vec2<f32>(0.0); }
    let m = rain_shelter_vp();
    let lp = m * vec4<f32>(xy, frame.camera_pos.z, 1.0);
    if (lp.w < 0.5) { return vec2<f32>(0.0); }
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) { return vec2<f32>(0.0); }
    let ground = rain_terrain(xy);
    let held = rain_surface_height(xy, frame.camera_pos.z);
    if (ground < -1e8 && held < -1e8) { return vec2<f32>(0.0); }
    return vec2<f32>(max(ground, held), 1.0);
}

// `snow_floor_at` blended between the four nearest texels: a line across
// them where a surface ends, not a step at each (deep snow cut by the
// nearest texel ended in teeth along a hedge's or a roof's edge, a texel
// wide, 15 cm with the shadows on). Nothing drawn in one: the terrain there.
fn snow_floor_smooth(xy: vec2<f32>) -> vec2<f32> {
    let st = rain_shelter_texel(xy, frame.camera_pos.z);
    if (st.z < 0.5) { return vec2<f32>(0.0); }
    let sp = st.xy - vec2<f32>(0.5);
    let i = vec2<i32>(floor(sp));
    let f = fract(sp);
    let ground = rain_terrain(xy);
    var h: array<f32, 4>;
    for (var k = 0; k < 4; k++) {
        let t = rain_shelter_height_at(i + vec2<i32>(k % 2, k / 2));
        h[k] = max(t, ground);
        if (h[k] < -1e8) { return snow_floor_at(xy); }
    }
    return vec2<f32>(mix(mix(h[0], h[1], f.x), mix(h[2], h[3], f.x), f.y), 1.0);
}

// Snow: a flake that lands lies on the surface and melts away in one to
// two and a half seconds, as rain splashes: as many as the snow brings
// down (renderer.rs: about two a square metre in heavy snow). None in the
// lee of cover, nor on the water (it melts at once).
fn snow_landed(vertex: u32, instance: u32) -> RainOut {
    let j = vertex / 6u;
    if (j > 0u) { return rain_splash_none(); }
    let seed0 = rain_hash(instance * 7u + 2000003u);
    let life_s = 1.0 + rain_rand(seed0) * 1.5;
    let phase = frame.camera_pos.w / life_s + rain_rand(seed0 + 1u);
    let age = fract(phase) * life_s;
    let seed = rain_hash(seed0 ^ (u32(floor(phase)) * 2654435761u));
    let cam = frame.camera_pos.xyz;
    let area = 24.0;
    let base = vec2<f32>(rain_rand(seed), rain_rand(seed + 1u)) * area;
    let corner = cam.xy - vec2<f32>(area * 0.5);
    let xy = corner + (base - corner - floor((base - corner) / area) * area);
    let surface = rain_surface_height(xy, cam.z);
    if (surface < -1e8 || surface < frame.params.y || abs(surface - cam.z) > 40.0) { return rain_splash_none(); }
    if (rain_reached_height(xy, cam.z) > surface + 0.05) { return rain_splash_none(); }
    // indoors, none on the roofs above (a roof drawn blended does not hide
    // what lies on it). The cover over the camera from the map's heights:
    // the vertex stage has no comparison sampler (rain_sheltered), and the
    // splash pipeline, rain's too, fails without one
    let over_camera = rain_surface_height(cam.xy, cam.z);
    if (surface > cam.z && over_camera > cam.z + 0.3) { return rain_splash_none(); }
    let k = rain_rand(seed + 3u);
    let real = (2.0 + 8.0 * k * k) * frame.rain_look.w * 0.001;
    let pos = vec3<f32>(xy, surface + 0.02);
    let to_cam = cam - pos;
    let dist = length(to_cam);
    if (dist > 16.0) { return rain_splash_none(); }
    let a = rain_rand(seed + 4u) * 6.2831853;
    let side = vec3<f32>(cos(a), sin(a), 0.0);
    let ahead = vec3<f32>(-sin(a), cos(a), 0.0);
    let clip0 = world_clip(pos);
    let clip1 = world_clip(pos + side);
    let px_per_m = length((clip1.xy / max(clip1.w, 1e-3) - clip0.xy / max(clip0.w, 1e-3)) * frame.screen.xy * 0.5);
    let width = max(real * 0.5, RAIN_MIN_PX / max(px_per_m, 1e-3) * 0.5);
    let coverage = clamp(real / (width * 2.0), 0.0, 1.0);
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[vertex % 6u];
    let world = pos + side * c.x * width + ahead * c.y * width;
    var out: RainOut;
    out.clip = world_clip(world);
    out.world = world;
    out.uv = c;
    out.side = side;
    // it lands at once, then melts: smaller and fainter
    out.life = smoothstep(0.0, 0.06, age) * (1.0 - smoothstep(0.25 * life_s, life_s, age))
        * (1.0 - smoothstep(10.0, 16.0, dist)) * smoothstep(0.3, 1.0, dist) * pow(coverage, 0.6);
    return out;
}

@vertex
fn vs_rain_splash(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> RainOut {
    if (snowing()) { return snow_landed(vertex, instance); }
    let heavy = frame.rain.x;
    let seed0 = rain_hash(instance * 7u + 1000003u);
    let period = 0.6 + rain_rand(seed0) * 0.6;
    let phase = frame.camera_pos.w / period + rain_rand(seed0 + 1u);
    let age = fract(phase) * period;
    if (age > SPLASH_LIFE) { return rain_splash_none(); }
    let seed = rain_hash(seed0 ^ (u32(floor(phase)) * 2654435761u));

    // where it lands this time: fixed in the world, wrapped around the camera
    let cam = frame.camera_pos.xyz;
    let base = vec2<f32>(rain_rand(seed), rain_rand(seed + 1u)) * SPLASH_AREA;
    let corner = cam.xy - vec2<f32>(SPLASH_AREA * 0.5);
    let xy = corner + (base - corner - floor((base - corner) / SPLASH_AREA) * SPLASH_AREA);
    let surface = rain_surface_height(xy, cam.z);
    let ground = max(surface, frame.params.y);
    if (ground < -1e8 || abs(ground - cam.z) > 40.0) { return rain_splash_none(); }
    // none in the lee of cover, where the slanted rain does not reach
    if (surface > -1e8 && rain_reached_height(xy, cam.z) > surface + 0.05) { return rain_splash_none(); }

    // one droplet: thrown up and out (harder in heavier rain, its drops are
    // bigger), then falling back
    let j = vertex / 6u;
    let ds = seed + 10u + j * 5u;
    let angle = rain_rand(ds) * 6.2831853;
    let force = 0.6 + 0.6 * heavy;
    let outward = (0.35 + rain_rand(ds + 1u) * 0.75) * force;
    let upward = (0.7 + rain_rand(ds + 2u) * 1.1) * force;
    let v0 = vec3<f32>(cos(angle) * outward, sin(angle) * outward, upward);
    let pos = vec3<f32>(xy, ground + 0.01) + v0 * age + vec3<f32>(0.0, 0.0, -4.9 * age * age);
    if (pos.z < ground) { return rain_splash_none(); }
    let velocity = v0 + vec3<f32>(0.0, 0.0, -9.8 * age);
    let to_cam = cam - pos;
    let dist = length(to_cam);
    if (dist > 20.0) { return rain_splash_none(); }

    // a streak, like a drop's, a little shorter
    let speed = max(length(velocity), 0.05);
    let axis = velocity / speed;
    let side = normalize(cross(axis, to_cam / max(dist, 0.001)) + vec3<f32>(1e-5, 0.0, 0.0));
    let clip0 = world_clip(pos);
    let clip1 = world_clip(pos + side);
    let px_per_m = length((clip1.xy / max(clip1.w, 1e-3) - clip0.xy / max(clip0.w, 1e-3)) * frame.screen.xy * 0.5);
    let real = (0.6 + rain_rand(ds + 3u) * 0.6) * 0.001;
    let width = max(real, RAIN_MIN_PX / max(px_per_m, 1e-3)) * 0.5;
    let coverage = clamp(real / (width * 2.0), 0.0, 1.0);
    let length_m = max(speed * RAIN_EXPOSURE * 0.6, 0.004);
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[vertex % 6u];
    let world = pos + side * c.x * width + axis * c.y * length_m * 0.5;

    var out: RainOut;
    out.clip = world_clip(world);
    out.world = world;
    out.uv = c;
    out.side = side;
    out.life = (1.0 - age / SPLASH_LIFE) * (1.0 - smoothstep(10.0, 20.0, dist)) * smoothstep(0.3, 1.0, dist)
        * pow(coverage, 0.6) * 1.6;
    return out;
}

@fragment
fn fs_rain_splash(in: RainOut) -> @location(0) vec4<f32> {
    return rain_streak(in, 0.03);
}

// ------------------------------------------------- distant rain (prototype)
// Beyond the drops' box, rain as layers instead of more drops (after ATI's
// ToyShop, Tatarchuk 2006): four cylinders, 22 to 140 m in radius, each with
// thin faint streaks falling straight. The cylinders stand still in the
// world, around an anchor near the camera, so that camming around moves the
// view through the rain, not the rain with the view; two anchors on grids
// 12 m apart, staggered by half, take over from each other as the camera
// goes (crossfaded), so the rain follows without a jump. Toward the horizon
// only: looking down or up, the cylinders' vertical lines would converge on
// screen, and the drops nearby do the work there. A streak is the scene
// behind it a little lighter (the scene copy), as distant rain is. A layer
// is hidden where the scene is nearer than it, fades into the fog, and the
// nearest keeps out of the shelter; a veil growing with the distance stands
// for the drops too fine to see, so that a downpour greys the distance.

const RAIN_FAR_CELL: f32 = 12.0;

// The streaks the four layers around `anchor` add along the view `d`.
fn rain_far_streaks(anchor: vec2<f32>, d: vec3<f32>, scene: f32, pixel: f32, heavy: f32) -> f32 {
    let cam = frame.camera_pos.xyz;
    let time = frame.camera_pos.w;
    // snow: flakes falling about 1 m/s, seen as short dots, laid down far
    // more by the wind, and brighter (white, where rain is clear)
    let snow = snowing();
    let speed = select(7.0, 1.0, snow);
    let lean = select(1.7, 1.6, snow);
    let o = cam.xy - anchor;
    let a = dot(d.xy, d.xy);
    let b = dot(o, d.xy);
    var far = array<f32, 4>(22.0, 40.0, 75.0, 140.0);
    // snow: dots about as big as the flakes seen near (Flake size)
    let flake = select(1.0, frame.rain_look.w, snow);
    var lift = 0.0;
    // the layers the Weather quality draws: the two nearest at Low, three at
    // Medium
    let layers = rain_quality() + 2;
    for (var k = 0; k < layers; k++) {
        let radius = far[k];
        // where the view leaves the cylinder (the camera is inside it)
        let c = dot(o, o) - radius * radius;
        let t = (-b + sqrt(max(b * b - a * c, 0.0))) / max(a, 1e-6);
        var seen = clamp((scene - t * 0.7) / (t * 0.3), 0.0, 1.0);
        if (seen <= 0.0) { continue; }
        let p = cam + d * t;
        if (p.z < frame.params.y) { continue; }
        if (k == 0) { seen *= 1.0 - rain_sheltered(p); }
        // two offset patterns of columns about 7 pixels apart; in some, now
        // and then, a streak about a pixel wide (soft edged), a few metres
        // long (seen through more air), each as faint as its own drop
        let theta = atan2(p.y - anchor.y, p.x - anchor.x);
        let w = pixel * radius * select(1.0, 0.9 + 0.7 * flake, snow);
        let column = w * select(7.0, 5.0, snow);
        let streak_len = select(0.9 * pow(radius / 22.0, 0.7), max(w * 2.2, 0.02 * flake), snow);
        // snow comes in drifts: denser and thinner patches, slowly passing
        var drifts = 1.0;
        if (snow) {
            let q = theta * radius / 9.0 + dot(frame.rain_wind.xy, vec2<f32>(0.11, 0.07));
            drifts = 0.25 + 0.75 * clamp(0.5 + 0.6 * sin(q + 1.7 * f32(k)) * sin(p.z / 5.0 + q * 0.37 + time * 0.05), 0.0, 1.0);
        }
        for (var s = 0; s < 2; s++) {
            // the wind slants each column by its own place: the wind across
            // the cylinder there, kept the same all along the column (a
            // slant read at each pixel bends a streak into an arc, one for
            // the whole frame turns them all as the camera turns). A first
            // look finds the column, the second uses its slant; snow also
            // drifts with the wind, as the near flakes do (a drop falling
            // `speed` blown sideways at `blown` keeps x + z * blown / speed)
            let base_u = theta * radius + f32(s) * column * 0.37;
            let first = floor(base_u / column);
            let at_col = (first + 0.5) * column / radius;
            let tangent = vec2<f32>(-sin(at_col), cos(at_col));
            // flakes far off are seen through a lot of air and sway as they
            // go: their lean is gentler than one flake's
            let slant = clamp(dot(frame.rain_wind.zw, tangent) / speed * select(1.0, 0.45, snow), -lean, lean);
            let drift = select(0.0, dot(frame.rain_wind.xy, tangent), snow);
            let u = base_u + p.z * slant - drift;
            let col = floor(u / column);
            let seed = bitcast<u32>(i32(col)) * 747796405u + u32(k * 2 + s) * 2891336453u + 17u;
            if (rain_rand(seed + 3u) > select(heavy * 0.8 + 0.1, heavy * 0.45 + 0.05, snow)) { continue; }
            var centre = (col + 0.15 + rain_rand(seed) * 0.7) * column;
            if (snow) {
                // each flake sways a little as it falls
                centre += sin(time * (1.5 + 2.0 * rain_rand(seed + 6u)) + rain_rand(seed + 7u) * 6.2831853) * column * 0.12;
            }
            let across = 1.0 - smoothstep(w * 0.2, w * 0.9, abs(u - centre));
            if (across <= 0.0) { continue; }
            let length_here = streak_len * (0.6 + rain_rand(seed + 4u) * 0.8);
            let period = length_here * (2.5 + rain_rand(seed + 1u) * select(4.0, 9.0, snow));
            let at = fract((p.z + time * speed * (1.0 - 0.1 * f32(k))) / period + rain_rand(seed + 2u)) * period;
            let along = smoothstep(0.0, length_here * 0.3, at) * (1.0 - smoothstep(length_here * 0.5, length_here, at));
            let faint = 0.3 + rain_rand(seed + 5u) * 0.7;
            lift += across * along * faint * seen * drifts * (0.06 - 0.01 * f32(k)) * select(1.0, 1.4, snow);
        }
    }
    return lift;
}

@fragment
fn fs_rain_far(in: RainWetOut) -> @location(0) vec4<f32> {
    let heavy = frame.rain.x;
    if (heavy <= 0.0 || camera_underwater()) { discard; }
    let uv = screen_uv(in.clip.xy);
    let cam = frame.camera_pos.xyz;
    let d = normalize(world_from_depth(uv, 0.5) - cam);
    let horizon = 1.0 - smoothstep(0.2, 0.4, abs(d.z));
    if (horizon <= 0.0) { discard; }
    let flat_len = length(d.xy);
    // a pixel's angle at the middle of the screen, the same for every pixel:
    // a layer's columns must keep one width all down the screen, or they
    // drift sideways and the streaks bend into arcs
    let mid = normalize(world_from_depth(vec2<f32>(0.5, 0.5), 0.5) - cam);
    let mid_up = normalize(world_from_depth(vec2<f32>(0.5, 0.5 + frame.screen.w), 0.5) - cam);
    let pixel = max(length(mid_up - mid), 1e-5);
    let depth = scene_depth_at(uv);
    var scene = 1e9;
    if (depth > 0.0) { scene = distance(world_from_depth(uv, depth), cam); }
    let behind = textureSampleLevel(scene_tex, lin_clamp, uv, 0.0).rgb;
    // only where the air along the view is open to the sky: under a roof
    // (a big hall, a glass roof) there is none, through its windows there is.
    // Open as soon as one point along it is (the most open of them): from
    // under a porch or an awning the nearer points are covered while the
    // view goes on out into the rain, and a mean of them dimmed the rain in
    // the shape of the roof, like a shadow cast on it
    var open = 0.0;
    let reach = array<f32, 4>(12.0, 18.0, 26.0, 36.0);
    for (var k = 0; k < 4; k++) {
        if (reach[k] > scene) { break; }
        open = max(open, 1.0 - rain_sheltered(cam + d * reach[k]));
    }
    if (open <= 0.01) { discard; }

    // the two anchors: cell centres of a grid, and of the same grid moved
    // by half a cell; each weighs the more the nearer the camera is to it
    // (by the distances, which change smoothly everywhere: no jump)
    let cell = cam.xy / RAIN_FAR_CELL;
    let anchor_a = (floor(cell) + 0.5) * RAIN_FAR_CELL;
    let anchor_b = floor(cell + 0.5) * RAIN_FAR_CELL;
    let to_a = dot(fract(cell) - 0.5, fract(cell) - 0.5);
    let to_b = dot(fract(cell + 0.5) - 0.5, fract(cell + 0.5) - 0.5);
    let weight_a = to_b / max(to_a + to_b, 1e-6);
    var lift = 0.0;
    if (weight_a > 0.001) { lift += rain_far_streaks(anchor_a, d, scene, pixel, heavy) * weight_a; }
    if (weight_a < 0.999) { lift += rain_far_streaks(anchor_b, d, scene, pixel, heavy) * (1.0 - weight_a); }
    lift *= horizon * open;

    // the veil: drops too fine to see, more the farther the surface behind
    // (smoothly: a step per layer drew an edge where one met the ground)
    let veil_from = 22.0 / max(flat_len, 0.05);
    // snow hides the distance sooner, and whiter
    let snow = snowing();
    let veil_reach = select(90.0, 55.0, snow);
    let veil = (1.0 - exp(-max(scene - veil_from, 0.0) / veil_reach)) * 0.2 * horizon * open * select(1.0, 1.6, snow);
    let a = clamp(lift * pow(heavy, 1.2), 0.0, 0.5) + clamp(veil * heavy * heavy * 1.25, 0.0, select(0.25, 0.4, snow));
    if (a < 0.002) { discard; }
    // the rain's own colour: what is behind it lightened toward the sky,
    // through the fog of where it is
    let fog_at = cam + d * min(scene, 80.0);
    let toward = select(0.25, 0.7, snow);
    let light = select(1.12, 1.25, snow);
    let rain = apply_fog(mix(behind, frame.sky_horizon.rgb, toward) * light, fog_at);
    return vec4<f32>(rain * a, a);
}

// ------------------------------------------------- deep snow's surface
// Deep snow (experimental): the snow as a surface of its own, a grid of
// cells around the camera raised to the topmost surface the shelter map
// sees, plus the snow lying there (`snow_surface`: its lumps, pressed down
// in the footprints). Real geometry: its outline, boots sinking into it,
// avatars behind a drift hidden. Where the surface under it jumps (a
// wall's foot, a kerb), it is too steep, beyond the map or on the water,
// or no snow lies, the grid's triangles are dropped (the flat cover of the
// wet pass is under them).

struct SnowMeshOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) n: vec3<f32>,
    // whether its triangle is drawn and how (1 plain, 3 or 4 at an edge):
    // one value a triangle, each of its vertices judging the whole of it
    // alike (`vs_snow_mesh`)
    @location(2) @interpolate(flat) valid: f32,
    // the height of the surface under the snow (a triangle across a jump
    // of it is dropped; one down a footprint's or an edge's slope is not)
    @location(3) base: f32,
    // the facing of the ground under it (at each vertex, the same for every
    // triangle that shares it): the snow lies by it as the flat snow does
    @location(4) ground: vec3<f32>,
    // how high the vertex stands over the surface it is on (m), and how
    // deep the snow lies there (0..1): each pixel is judged by them
    @location(5) stand: f32,
    @location(6) lies: f32,
    // how far into a trail's trench the grid itself is lowered here (m)
    @location(7) dip: f32,
};

// The grid of this frame (renderer.rs `DeepSnowMesh`, the draw's own, in
// frame.snow_trail_step.zw): x cells a side of each of its levels, y how far
// it reaches from my avatar (m), z how many levels. Its levels are nested
// squares (`vs_snow_mesh`): the finest SNOW_MESH_FIRST m across, a few
// centimetres a cell (footprints), each next one twice as coarse.
fn snow_mesh_grid() -> vec3<f32> {
    let packed = u32(frame.snow_trail_step.w + 0.5);
    return vec3<f32>(f32(max(packed / 16u, 2u)), frame.snow_trail_step.z, f32(max(packed % 16u, 1u)));
}

// The finest level's side (m): 4 cm cells at High (renderer.rs
// `SNOW_MESH_FIRST`, the same).
const SNOW_MESH_FIRST: f32 = 7.68;

// Deep snow thins to nothing toward its reach, from this share of it to
// SNOW_MESH_EDGE_END (renderer.rs, the same: no level reaches past it).
const SNOW_MESH_EDGE_FROM: f32 = 0.85;
const SNOW_MESH_EDGE_END: f32 = 0.98;

// How much of deep snow's reach still shows at `xy`: none past
// SNOW_MESH_EDGE_END of it, no step at its edge.
fn snow_mesh_edge(xy: vec2<f32>, me: vec2<f32>, reach: f32) -> f32 {
    return 1.0 - smoothstep(SNOW_MESH_EDGE_FROM, SNOW_MESH_EDGE_END, max(abs(xy.x - me.x), abs(xy.y - me.y)) / reach);
}

// How much of a level, from my avatar out, keeps its own vertices: past it
// they slide onto the next level's (every other one), whole by its outer
// part (`snow_mesh_morph`).
const SNOW_MESH_MORPH_FROM: f32 = 0.7;
const SNOW_MESH_MORPH_TO: f32 = 0.9;

// A vertex of a level (`g`: on the world's grid of its cells `s` m wide),
// as drawn: its odd lines slid toward the even ones (the next level's),
// the farther from `me` the more, wholly on them by its outer part. The
// last level slides onto nothing.
fn snow_mesh_morph(g: vec2<f32>, s: f32, half: f32, me: vec2<f32>, last: bool) -> vec2<f32> {
    if (last) { return g * s; }
    let d = abs(g * s - me);
    let k = smoothstep(SNOW_MESH_MORPH_FROM, SNOW_MESH_MORPH_TO, max(d.x, d.y) / half);
    let odd = g - 2.0 * floor(g * 0.5);
    return (g - odd * k) * s;
}

// Where deep snow's squares are centred: my avatar (the footprints' centre),
// the camera until it is known.
fn snow_mesh_me() -> vec2<f32> {
    var me = frame.snow_trail_step.xy;
    if (all(me == vec2<f32>(0.0))) { me = frame.camera_pos.xy; }
    return me;
}

// One of deep snow's nested squares (`vs_snow_mesh`), `level` of `levels`,
// `n` cells a side: around `me`, its cells `s` m wide, `half` m from its
// centre to its side, its first vertex `origin` (in cells, on the world's
// grid of them), `last` the outermost.
struct SnowSquare {
    me: vec2<f32>,
    s: f32,
    half: f32,
    origin: vec2<f32>,
    last: bool,
};

fn snow_square(level: u32, n: u32, levels: u32) -> SnowSquare {
    let me = snow_mesh_me();
    let s = SNOW_MESH_FIRST / f32(n) * f32(1u << level);
    return SnowSquare(me, s, f32(n / 2u) * s, floor(me / (2.0 * s)) * 2.0 - vec2<f32>(f32(n / 2u)), level + 1u == levels);
}

// Whether a square's cell is left out: off the square, inside the finer
// square (drawn by it) or past the reach. `vs_snow_mesh` draws none of
// them, and the passes before it (`fs_snow_points`, `fs_snow_point_shape`,
// `fs_snow_cells`) work nothing out for them.
fn snow_cell_skipped(q: SnowSquare, n: u32, reach: f32, level: u32, cell: vec2<i32>) -> bool {
    if (any(cell < vec2<i32>(0)) || any(cell >= vec2<i32>(i32(n)))) { return true; }
    let lo = (q.origin + vec2<f32>(cell)) * q.s;
    var skip = max(abs(lo.x + 0.5 * q.s - q.me.x), abs(lo.y + 0.5 * q.s - q.me.y)) - 0.5 * q.s > reach;
    if (level > 0u) {
        let fine = 0.5 * q.s;
        let hole = floor(q.me / (2.0 * fine)) * 2.0 * fine - vec2<f32>(f32(n / 2u)) * fine;
        let inside = lo - hole;
        let span = f32(n) * fine;
        skip = skip || (all(inside >= vec2<f32>(-0.001)) && all(inside + vec2<f32>(q.s) <= vec2<f32>(span + 0.001)));
    }
    return skip;
}

// Whether a square's grid point is read: a corner of a cell drawn.
fn snow_point_used(q: SnowSquare, n: u32, reach: f32, level: u32, point: vec2<u32>) -> bool {
    let p = vec2<i32>(point);
    for (var k = 0; k < 4; k++) {
        if (!snow_cell_skipped(q, n, reach, level, p - vec2<i32>(k & 1, k >> 1u))) { return true; }
    }
    return false;
}

// The surface deep snow stands on at `xy` (-1e9: none): on smooth ground
// blended between the four nearest texels' centres of the shelter map, so
// a slope is followed, not a stair of flat treads a texel wide (31 cm on a
// 256 px map), the ground showing through the snow in rows along their
// edges; at a jump (a ledge, a kerb, 20 cm and more) the texel's own, the
// step kept sharp (as `snow_lying` does for the snow drawn flat).
fn snow_mesh_surface(xy: vec2<f32>, near_z: f32) -> f32 {
    return snow_mesh_surface_ex(xy, near_z).x;
}

// `snow_mesh_surface`, y 1 where it is the terrain's own height (one
// continuous surface: no ledge, no kerb on it, only its slope).
fn snow_mesh_surface_ex(xy: vec2<f32>, near_z: f32) -> vec2<f32> {
    let mapped = snow_mesh_surface_mapped(xy, near_z);
    // On the terrain, its own height (smooth between its half-metre cells),
    // as the flat snow's (`snow_lying`): the shelter map's texels are off it
    // by a few centimetres on a steep hill, and every test of deep snow's
    // (a jump, too steep, too narrow) passed and failed from cell to cell,
    // patches of it standing and not, shifting as my avatar walked. What
    // stands over the terrain (a floor, a roof) is the map's.
    let terrain = rain_terrain(xy);
    if (mapped > -1e8 && terrain > -1e8 && abs(mapped - terrain) < 0.35) { return vec2<f32>(terrain, 1.0); }
    return vec2<f32>(mapped, 0.0);
}

fn snow_mesh_surface_mapped(xy: vec2<f32>, near_z: f32) -> f32 {
    let st = rain_shelter_texel(xy, near_z);
    if (st.z < 0.5) { return -1e9; }
    // Blended between the four texels where they lie on one plane, at any
    // slope; across a jump, the nearest texel's plane (`rain_shelter_fit`).
    // Told apart by how far apart they were (20 cm), a hill steeper than
    // about 42° (15.6 cm texels across their diagonal) switched to one
    // texel's flat height texel by texel: a staircase down the slope.
    let sp = st.xy - vec2<f32>(0.5);
    let s0 = vec2<i32>(floor(sp));
    let f = fract(sp);
    let a = rain_shelter_height_at(s0);
    let b = rain_shelter_height_at(s0 + vec2<i32>(1, 0));
    let c = rain_shelter_height_at(s0 + vec2<i32>(0, 1));
    let d = rain_shelter_height_at(s0 + vec2<i32>(1, 1));
    let lo = min(min(a, b), min(c, d));
    let hi = max(max(a, b), max(c, d));
    let blend = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    if (lo > -1e8 && hi - lo < 0.1) { return blend; }
    let plane = rain_shelter_fit(st.xy);
    if (plane.h > -1e8 && lo > -1e8 && shelter_planar(plane, s0, vec4<f32>(a, b, c, d))) { return blend; }
    // Which side of the jump: the one that holds half of the blend here, so
    // the edge runs straight between the texels' centres. By the nearest
    // texel, an edge at an angle to the map ended in its squares, boxes of
    // snow hanging along every diagonal railing
    let mid = 0.5 * (lo + hi);
    let w = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    let up = step(vec4<f32>(mid), vec4<f32>(a, b, c, d));
    let high = dot(w, up) >= 0.5;
    let on = w * select(vec4<f32>(1.0) - up, up, high);
    let most = max(max(on.x, on.y), max(on.z, on.w));
    var pick = vec2<i32>(1, 1);
    if (on.x >= most) { pick = vec2<i32>(0, 0); } else if (on.y >= most) { pick = vec2<i32>(1, 0); } else if (on.z >= most) { pick = vec2<i32>(0, 1); }
    let side = rain_shelter_fit(vec2<f32>(s0 + pick) + vec2<f32>(0.5));
    if (side.h < -1e8) { return -1e9; }
    return shelter_plane_at(side, sp);
}

// The shelter map's surface around the texel position `st` as a plane (a
// roof's or a ledge's edge, a steep hill): the nearest texel's height (`h`,
// -1e9 where nothing was drawn), at its centre `c` (texel units, as
// `st - 0.5`), carried on along its slope `g` (per texel), from its
// neighbours on the same surface (within 25 cm a texel: slopes up to about
// 58°), one-sided where the other side is a jump. Its flat height alone
// made a stair of 15.6 cm treads along a sloped edge (a pitched roof's
// gable, a ramp's side, a steep hill): deep snow overhanging each one, the
// flat snow in notches and bands.
struct ShelterPlane {
    h: f32,
    g: vec2<f32>,
    c: vec2<f32>,
}

fn rain_shelter_fit(st: vec2<f32>) -> ShelterPlane {
    let sp = st - vec2<f32>(0.5);
    let c = vec2<i32>(floor(sp + vec2<f32>(0.5)));
    var out = ShelterPlane(rain_shelter_height_at(c), vec2<f32>(0.0), vec2<f32>(c));
    if (out.h < -1e8) { return out; }
    for (var axis = 0; axis < 2; axis++) {
        let d = select(vec2<i32>(0, 1), vec2<i32>(1, 0), axis == 0);
        let up = rain_shelter_height_at(c + d);
        let down = rain_shelter_height_at(c - d);
        let up_ok = up > -1e8 && abs(up - out.h) < 0.25;
        let down_ok = down > -1e8 && abs(down - out.h) < 0.25;
        var slope = 0.0;
        if (up_ok && down_ok) {
            slope = 0.5 * (up - down);
        } else if (up_ok) {
            slope = up - out.h;
        } else if (down_ok) {
            slope = out.h - down;
        }
        out.g[axis] = slope;
    }
    return out;
}

// The plane's height at the texel position `p` (as `st - 0.5`).
fn shelter_plane_at(plane: ShelterPlane, p: vec2<f32>) -> f32 {
    return plane.h + dot(plane.g, p - plane.c);
}

// Whether the four texels from `s0` (`h`: s0, +x, +y, +xy) lie on the
// plane: smooth ground at any slope, no jump between them.
fn shelter_planar(plane: ShelterPlane, s0: vec2<i32>, h: vec4<f32>) -> bool {
    let o = vec2<f32>(s0);
    let e = abs(h - vec4<f32>(
        shelter_plane_at(plane, o),
        shelter_plane_at(plane, o + vec2<f32>(1.0, 0.0)),
        shelter_plane_at(plane, o + vec2<f32>(0.0, 1.0)),
        shelter_plane_at(plane, o + vec2<f32>(1.0, 1.0))));
    return max(max(e.x, e.y), max(e.z, e.w)) < 0.08;
}

// The facing of the ground deep snow stands on at `xy` (level where it is
// not known): from the surface 30 cm to either side, a jump (a kerb, a
// ledge) left out, as the flat snow sees the ground's own facing there.
fn snow_mesh_ground(xy: vec2<f32>) -> vec3<f32> {
    let z = frame.camera_pos.z;
    let c = snow_mesh_surface(xy, z);
    let e = snow_mesh_surface(xy + vec2<f32>(0.3, 0.0), z);
    let w = snow_mesh_surface(xy - vec2<f32>(0.3, 0.0), z);
    let n = snow_mesh_surface(xy + vec2<f32>(0.0, 0.3), z);
    let s = snow_mesh_surface(xy - vec2<f32>(0.0, 0.3), z);
    if (c < -1e8) { return vec3<f32>(0.0, 0.0, 1.0); }
    // each side's slope, the one nearer to level where the other jumps
    let sx = snow_mesh_side(c - w, e - c, w < -1e8, e < -1e8);
    let sy = snow_mesh_side(c - s, n - c, s < -1e8, n < -1e8);
    return normalize(vec3<f32>(-sx, -sy, 0.3));
}

// The rise over 30 cm along one axis from its two sides' rises: their mean
// on a smooth slope, the gentler where one side is a jump or unknown.
fn snow_mesh_side(back: f32, ahead: f32, back_none: bool, ahead_none: bool) -> f32 {
    if (back_none && ahead_none) { return 0.0; }
    if (back_none) { return ahead; }
    if (ahead_none) { return back; }
    // a crease (a ridge, a valley: the two sides slope opposite ways, each
    // as a slope does) is as steep as its steeper side: the gentler one, as
    // a step's, put a vertex a few centimetres off a 35° roof's ridge on
    // nearly level ground, and deep snow stood in strips along the ridge
    let crease = back * ahead < 0.0 && min(abs(back), abs(ahead)) > 0.03 && max(abs(back), abs(ahead)) < 0.31;
    if (crease) { return select(ahead, back, abs(back) > abs(ahead)); }
    if (abs(back - ahead) > 0.1) { return select(ahead, back, abs(back) < abs(ahead)); }
    return 0.5 * (back + ahead);
}

// How deep the snow lies at `xy` in the memory (0..1, no gating: the grid
// stands on the topmost surface, which is where the snow lies).
fn snow_memory_depth(xy: vec2<f32>) -> f32 {
    let extent = frame.rain_wet.z;
    if (extent <= 0.0) { return 0.0; }
    let size = textureDimensions(rain_wetness).x;
    let pos = (xy - frame.rain_wet.xy) / extent * f32(size) - 0.5;
    if (any(pos < vec2<f32>(0.0)) || any(pos > vec2<f32>(f32(size - 1u)))) { return 0.0; }
    let i = vec2<i32>(floor(pos));
    let f = fract(pos);
    let a = textureLoad(rain_wetness, i, 0).z;
    let b = textureLoad(rain_wetness, i + vec2<i32>(1, 0), 0).z;
    let c = textureLoad(rain_wetness, i + vec2<i32>(0, 1), 0).z;
    let d = textureLoad(rain_wetness, i + vec2<i32>(1, 1), 0).z;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// How deep the footprints' map is pressed at `xy` (0..1, none outside it),
// read softly as the shading reads it (`snow_pressed`).
fn snow_print_at(xy: vec2<f32>) -> f32 {
    return snow_pressed_smooth(xy);
}

// How deep the footprints' map is pressed at `xy`, read as a cubic B-spline
// (four bilinear taps, as `snow_pressed`'s): a trail across the map's 3 cm
// texels at an angle, its walls traced by `snow_mesh_carve`, came out as a
// staircase of them seen close and low (the taps' tent kept their corners).
fn snow_pressed_smooth(xy: vec2<f32>) -> f32 {
    let extent = frame.snow_trail.z;
    if (extent <= 0.0) { return 0.0; }
    let uv = (xy - frame.snow_trail.xy) / extent;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return 0.0; }
    let size = f32(textureDimensions(snow_trail).x);
    let p = uv * size - vec2<f32>(0.5);
    let i = floor(p);
    let f = p - i;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    let w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    // each pair of texels in one bilinear tap, at the weights' balance
    let h0 = (i - vec2<f32>(0.5) + w1 / g0) / size;
    let h1 = (i + vec2<f32>(1.5) + w3 / g1) / size;
    let a = textureSampleLevel(snow_trail, lin_clamp, vec2<f32>(h0.x, h0.y), 0.0).r;
    let b = textureSampleLevel(snow_trail, lin_clamp, vec2<f32>(h1.x, h0.y), 0.0).r;
    let c = textureSampleLevel(snow_trail, lin_clamp, vec2<f32>(h0.x, h1.y), 0.0).r;
    let d = textureSampleLevel(snow_trail, lin_clamp, vec2<f32>(h1.x, h1.y), 0.0).r;
    return g0.y * (g0.x * a + g1.x * b) + g1.y * (g0.x * c + g1.x * d);
}

// The snow a trail pushed aside, at `xy`: x how much of it lies there
// (0..1), yz how fast that changes (per m). The footprints spread over half
// a metre (binomial weights, 9 cm apart: smoother than a 4 cm or 8 cm cell),
// so the bank rises wide and soft; the print itself is carved through it.
// `gap` m between the weights: wider where the cells are coarse.
fn snow_bank(xy: vec2<f32>, gap: f32) -> vec3<f32> {
    let extent = frame.snow_trail.z;
    if (extent <= 0.0) { return vec3<f32>(0.0); }
    let weight = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);
    var sum = 0.0;
    var slope = vec2<f32>(0.0);
    var push = 0.0;
    var push_slope = vec2<f32>(0.0);
    for (var j = 0; j < 5; j++) {
        for (var i = 0; i < 5; i++) {
            let o = vec2<f32>(f32(i - 2), f32(j - 2)) * gap;
            let uv = (xy + o - frame.snow_trail.xy) / extent;
            if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { continue; }
            let t = weight[i] * weight[j] * textureSampleLevel(snow_trail, lin_clamp, uv, 0.0).rg;
            let p = t.x;
            push += t.y;
            push_slope += t.y * o;
            sum += p;
            slope += p * o;
        }
    }
    // (the weights' variance is one gap squared)
    // either side of the trail only, none over the trail itself: raised over
    // it too, the surface the trench is carved from stood as a clear bubble
    let u = clamp(sum / 0.65, 0.0, 1.0);
    let h = u * u * (3.0 - 2.0 * u);
    let dh = 6.0 * u * (1.0 - u) / 0.65;
    let by_print = vec3<f32>(4.0 * h * (1.0 - h), (4.0 - 8.0 * h) * dh * slope / (gap * gap));
    // and where each print pushed it (`snow_print_push`), off the trail
    let pushed = vec3<f32>(push * (1.0 - h), (push_slope * (1.0 - h) - push * dh * slope) / (gap * gap));
    return by_print * 0.3 + pushed * 1.3;
}

// How unevenly pushed snow lies at `xy`: soft clumps some 20 cm across.
fn snow_clumps(xy: vec2<f32>) -> f32 {
    return 0.6 + 0.6 * snow_noise(xy * 5.0 + vec2<f32>(11.7, 4.3));
}

// `snow_mesh_carve`'s march: a step every SNOW_CARVE_STEP m along the
// ground (half a texel of the footprints' map), SNOW_CARVE_STEPS at most,
// SNOW_CARVE_REACH m at most along the view (a trench seen at a grazing
// angle); then SNOW_CARVE_REFINE halvings and a last straight-line guess.
// With 24 steps over up to 1.5 m, a step was 6 cm, twice the map's texel:
// seen low, the view stepped over a print's rim and its walls came out in
// layers, a saw along each.
const SNOW_CARVE_STEP: f32 = 0.015;
// (4.5 m and up to 96 steps: looking down a slope along a trail, the view
// sinks below the snow's top slowly, and over 1 m it met no floor: the
// trench was drawn nearly full from uphill)
const SNOW_CARVE_STEPS: i32 = 96;
const SNOW_CARVE_REFINE: i32 = 4;
const SNOW_CARVE_REACH: f32 = 4.5;

// Where the view meets deep snow's surface with the footprints pressed into
// it, from where it meets the grid's top (`top`, the snow whole there, over
// `base` with the facing `n`; `pixel` its place on the screen): the
// footprints' map is marched along the view below the top's plane until it
// meets the pressed snow (a print's floor or the far wall), as deep as
// `snow_surface` presses it. The outline is the map's own, whatever the
// cells: smooth at every distance. The march starts at a pixel's own
// fraction of a step (interleaved gradient noise): what one step still
// leaves is a fine grain the temporal AA smooths, not bands.
fn snow_mesh_carve(top: vec3<f32>, base: f32, n: vec3<f32>, pixel: vec2<f32>, dip: f32) -> vec3<f32> {
    // the snow whole over its surface (less the grid's 8 mm lift)
    // (`dip`: how far the grid is lowered into the trench already)
    let deepest = (top.z + dip - 0.008 - base) * 0.9;
    if (deepest < 0.005 || frame.snow_trail.z <= 0.0) { return top; }
    if (snow_print_at(top.xy) < 0.002) { return top; }
    let d = normalize(top - frame.camera_pos.xyz);
    // the plane of the ground under it (on a slope it rises ahead). By the
    // top's own facing, a bank's slope was carried on over the trench for
    // metres, a curved sheet over it like water
    let g = -n.xy / max(n.z, 0.3);
    // how fast the view sinks below it
    let sink = dot(d.xy, g) - d.z;
    if (deepest * snow_print_at(top.xy) <= dip) { return top; }
    // (a view that rises, from low in a trench, goes on to a wall or out
    // over the snow: stopped at the grid, it drew it whole above the line
    // where the view is level, a line across the screen)
    var reach = SNOW_CARVE_REACH;
    if (sink > 0.001) {
        reach = min((deepest - dip) / sink, reach);
    } else if (sink < -0.001) {
        reach = min(dip / -sink, reach);
    }
    let along = max(length(d.xy), 1e-3);
    let steps = clamp(i32(ceil(reach * along * 1.5 / SNOW_CARVE_STEP)), 6, SNOW_CARVE_STEPS);
    // how far above the pressed snow the view is at `t` (below it: < 0)
    let jitter = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    var lo = 0.0;
    var above_lo = deepest * snow_print_at(top.xy) - dip;
    var hi = reach;
    var above_hi = 0.0;
    var hit = false;
    for (var i = 0; i < steps; i++) {
        // (steps that lengthen with the distance: where they all met nothing, a
        // sheet was drawn in mid-air)
        let u = min((f32(i) + jitter + 0.001) / f32(steps), 1.0);
        let t = reach * u * (1.0 + 2.0 * u) / 3.0;
        let above = deepest * snow_print_at((top + d * t).xy) - dip - t * sink;
        if (above <= 0.0) {
            hi = t;
            above_hi = above;
            hit = true;
            break;
        }
        lo = t;
        above_lo = above;
    }
    // (out over the snow again: nothing here, what is past it shows)
    if (!hit && sink < 0.0) { snow_missed = true; }
    if (!hit) { return top + d * reach; }
    for (var k = 0; k < SNOW_CARVE_REFINE; k++) {
        let t = 0.5 * (lo + hi);
        let above = deepest * snow_print_at((top + d * t).xy) - dip - t * sink;
        if (above <= 0.0) { hi = t; above_hi = above; } else { lo = t; above_lo = above; }
    }
    // where the line between the last two crosses
    let t = mix(lo, hi, clamp(above_lo / max(above_lo - above_hi, 1e-6), 0.0, 1.0));
    return top + d * t;
}

// ------------------------------------------------- deep snow's base map
// What deep snow lies on round my avatar, 8 cm a texel (`SNOW_BASE_TEXEL`),
// from the shelter map: x the upper of the two level surfaces near here and
// y the lower (-1e9: none; on open ground x alone), each carried on past its
// own edge, z how far in from the upper one's edge (m, below 0: past it).
// Steep faces (past 45 degrees) are neither: a wall's, upright or leaning.
@group(0) @binding(39) var snow_base: texture_2d<f32>;
const SNOW_BASE_TEXEL: f32 = 0.08;
// How far from an edge both surfaces are known (m, and in the map z's end).
const SNOW_BASE_NEAR: f32 = 0.3;

fn snow_base_index(i: i32, j: i32) -> i32 {
    return (j + 5) * 11 + i + 5;
}

// A plane fitted to texels: their sums (weights, positions, heights).
struct SnowFit {
    w: f32,
    x: f32,
    y: f32,
    z: f32,
    xx: f32,
    xy: f32,
    yy: f32,
    xz: f32,
    yz: f32,
}

fn snow_fit_add(f: ptr<function, SnowFit>, p: vec2<f32>, z: f32, w: f32) {
    (*f).w += w;
    (*f).x += w * p.x;
    (*f).y += w * p.y;
    (*f).z += w * z;
    (*f).xx += w * p.x * p.x;
    (*f).xy += w * p.x * p.y;
    (*f).yy += w * p.y * p.y;
    (*f).xz += w * p.x * z;
    (*f).yz += w * p.y * z;
}

// Its height at `p` (m from the texel's middle).
fn snow_fit_height_at(f: SnowFit, p: vec2<f32>) -> f32 {
    if (f.w < 1e-5) { return -1e9; }
    let mx = f.x / f.w;
    let my = f.y / f.w;
    let mz = f.z / f.w;
    let a = f.xx / f.w - mx * mx + 2e-3;
    let b = f.xy / f.w - mx * my;
    let d = f.yy / f.w - my * my + 2e-3;
    let e = f.xz / f.w - mx * mz;
    let g = f.yz / f.w - my * mz;
    let det = a * d - b * b;
    let sx = clamp((e * d - b * g) / det, -1.0, 1.0);
    let sy = clamp((a * g - b * e) / det, -1.0, 1.0);
    return mz + sx * (p.x - mx) + sy * (p.y - my);
}

// Whether a level surface (its shelter map texel `at`, height `z`, at `xy`;
// `m` metres a texel) is ground for deep snow: the terrain, or a floor, a
// deck, a wide table, a roof: one plane (within 5 cm) half a metre round it,
// most ways (a seat's arms beside it are no floor).
// Deep snow is drawn as one surface over the ground; on a chair, a statue,
// a piano or a tree it hung in shards and holes over their folds and gaps,
// and their own surfaces carry the flat snow instead (games put snow on
// objects on their own surfaces, and a mesh of it only over the ground)
fn snow_base_ground(at: vec2<i32>, z: f32, xy: vec2<f32>, m: vec2<f32>) -> bool {
    let t = rain_terrain(xy);
    if (t > -1e8 && abs(z - t) < 0.1) { return true; }
    let r = 0.6;
    var flat = 0;
    for (var k = 0; k < 8; k++) {
        let dir = vec2<f32>(cos(f32(k) * 0.7853982), sin(f32(k) * 0.7853982));
        // its slope from the middle sample, at its own distance (halved in
        // whole texels it fell a texel short on a slope, and a 35° roof was
        // taken for no plane)
        let om = vec2<i32>(round(dir * r * 0.5 / abs(m)));
        let hm = rain_shelter_height_at(at + om);
        let dm = length(vec2<f32>(om) * m);
        if (hm < -1e8 || abs(hm - z) > 0.5 * r || dm < 1e-4) { continue; }
        // and straight on out at a quarter, three quarters and the end:
        // a pitched roof's or a ramp's plane is; a rock's or a hat's top
        // curves away, and a bush's leaves, cards at all heights with the
        // ground between them, do not hold a line (deep snow hung over them)
        var straight = true;
        for (var q = 1; q <= 4; q++) {
            if (q == 2) { continue; }
            let o = vec2<i32>(round(dir * r * f32(q) * 0.25 / abs(m)));
            let h = rain_shelter_height_at(at + o);
            let d = length(vec2<f32>(o) * m);
            straight = straight && h > -1e8 && abs(h - (z + (hm - z) * d / dm)) < 0.04 + 0.02 * f32(q);
        }
        if (straight) { flat += 1; }
    }
    // (three ways of eight: a floor's corner has its inside and along its
    // two edges)
    return flat >= 3;
}

@fragment
fn fs_snow_base(in: RainWetOut) -> @location(0) vec4<f32> {
    let xy = frame.snow_far.zw + in.clip.xy * SNOW_BASE_TEXEL;
    let near = frame.camera_pos.z;
    let st = rain_shelter_texel(xy, near);
    let sx = rain_shelter_texel(xy + vec2<f32>(0.25, 0.0), near);
    let sy = rain_shelter_texel(xy + vec2<f32>(0.0, 0.25), near);
    if (min(st.z, min(sx.z, sy.z)) < 0.5) { return vec4<f32>(-1e9, -1e9, 0.0, 0.0); }
    let m = vec2<f32>(0.25 / (sx.x - st.x), 0.25 / (sy.y - st.y));
    let t = abs(m.x);
    let sp = st.xy - vec2<f32>(0.5);
    let c = vec2<i32>(floor(sp + vec2<f32>(0.5)));
    var h: array<f32, 121>;
    for (var j = -5; j <= 5; j++) {
        for (var i = -5; i <= 5; i++) {
            h[snow_base_index(i, j)] = rain_shelter_height_at(c + vec2<i32>(i, j));
        }
    }
    // level: along each axis, on one side at least, no steeper than 45 degrees
    var level: array<f32, 121>;
    var seed = -1e9;
    var seed_at = vec2<f32>(0.0);
    var best = 1e9;
    for (var j = -4; j <= 4; j++) {
        for (var i = -4; i <= 4; i++) {
            let k = snow_base_index(i, j);
            let z = h[k];
            let ax = min(abs(h[snow_base_index(i + 1, j)] - z), abs(h[snow_base_index(i - 1, j)] - z));
            let ay = min(abs(h[snow_base_index(i, j + 1)] - z), abs(h[snow_base_index(i, j - 1)] - z));
            level[k] = select(0.0, 1.0, z > -1e8 && max(ax, ay) < t * 1.0 + 0.01);
        }
    }
    // the nearest that is ground for deep snow, ring by ring out from here
    // (`snow_base_ground` reads 32 texels: tried row by row, on a floor it ran
    // for most of them; a ring past the nearest found holds none nearer)
    let texel = min(abs(m.x), abs(m.y));
    for (var ring = 0; ring <= 4; ring++) {
        for (var j = -ring; j <= ring; j++) {
            for (var i = -ring; i <= ring; i++) {
                if (max(abs(i), abs(j)) != ring) { continue; }
                let k = snow_base_index(i, j);
                if (level[k] < 0.5) { continue; }
                let p = (vec2<f32>(c + vec2<i32>(i, j)) - sp) * m;
                let d = length(p);
                if (d < best && snow_base_ground(c + vec2<i32>(i, j), h[k], xy + p, m)) { best = d; seed = h[k]; seed_at = p; }
            }
        }
        if (best < (f32(ring) + 0.25) * texel) { break; }
    }
    if (best > SNOW_BASE_NEAR) { return vec4<f32>(-1e9, -1e9, 0.0, 0.0); }
    // and only on a surface wide enough to hold deep snow: a few texels of it
    // round the nearest (a tree's leaf cards seen from above were each a level
    // speck of it, with a piece of snow hanging under the leaves)
    let si = vec2<i32>(round(seed_at / m));
    var held = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let k = snow_base_index(si.x + i, si.y + j);
            let o = vec2<f32>(f32(i), f32(j)) * m;
            held += select(0.0, 1.0, level[k] > 0.5 && abs(h[k] - seed) < 0.06 + 0.9 * length(o));
        }
    }
    if (held < 4.0) { return vec4<f32>(-1e9, -1e9, 0.0, 0.0); }
    // the surface of the nearest of them, and the nearest one over or under it
    var other_best = 1e9;
    var other_z = 0.0;
    var other_at = vec2<f32>(0.0);
    for (var ring = 0; ring <= 4; ring++) {
        for (var j = -ring; j <= ring; j++) {
            for (var i = -ring; i <= ring; i++) {
                if (max(abs(i), abs(j)) != ring) { continue; }
                let k = snow_base_index(i, j);
                if (level[k] < 0.5) { continue; }
                let p = (vec2<f32>(c + vec2<i32>(i, j)) - sp) * m;
                if (abs(h[k] - seed) > 0.1 + 0.9 * length(p - seed_at) && length(p) < other_best && length(p) < SNOW_BASE_NEAR && snow_base_ground(c + vec2<i32>(i, j), h[k], xy + p, m)) {
                    other_best = length(p);
                    other_z = h[k];
                    other_at = p;
                }
            }
        }
        if (other_best < (f32(ring) + 0.25) * texel) { break; }
    }
    let pair = other_best < 1e8;
    let seed_high = !pair || seed > other_z;
    var mine: SnowFit;
    var theirs: SnowFit;
    // how much of the square round here is the upper surface's
    var total = vec2<f32>(0.0);
    var on = vec2<f32>(0.0);
    let r = 3.0;
    for (var j = -4; j <= 4; j++) {
        for (var i = -4; i <= 4; i++) {
            let k = snow_base_index(i, j);
            let o = vec2<f32>(c + vec2<i32>(i, j)) - sp;
            let p = o * m;
            let far = max(1.0 - length(p) / 0.36, 0.0);
            let w = far * far * level[k];
            let is_mine = level[k] > 0.5 && abs(h[k] - seed) <= 0.1 + 0.9 * length(p - seed_at);
            let is_theirs = pair && level[k] > 0.5 && !is_mine && abs(h[k] - other_z) < abs(h[k] - seed);
            if (is_mine) { snow_fit_add(&mine, p, h[k], w + 1e-4); }
            if (is_theirs) { snow_fit_add(&theirs, p, h[k], w + 1e-4); }
            // (the next step up counts as it, or the edge moved in under it)
            let top_z = max(seed, select(seed, other_z, pair));
            let high = select(is_theirs, is_mine, seed_high) || level[k] > 0.5 && pair && h[k] > top_z + 0.05;
            let box = clamp(vec2<f32>(r + 0.5) - abs(o), vec2<f32>(0.0), vec2<f32>(1.0));
            let band = box * clamp(vec2<f32>(1.5) - abs(o), vec2<f32>(0.0), vec2<f32>(1.0)).yx;
            total += band;
            on += band * select(0.0, 1.0, high);
        }
    }
    // (carried on level past its own last texel: along its slope, a rounded
    // top's (a statue's head, a dome) hung down past it in sheets)
    let a = snow_fit_height_at(mine, select(seed_at, vec2<f32>(0.0), best < 0.6 * t));
    // alone: open ground, or beside a face: its upper edge (what is not its
    // own lies lower) or its foot (higher)
    var below = 0.0;
    var above = 0.0;
    for (var j = -4; j <= 4; j++) {
        for (var i = -4; i <= 4; i++) {
            let o = vec2<f32>(c + vec2<i32>(i, j)) - sp;
            if (max(abs(o.x), abs(o.y)) > r) { continue; }
            let z = h[snow_base_index(i, j)] - seed;
            let lim = 0.12 + 0.9 * length(o * m - seed_at);
            below += select(0.0, 1.0, z < -lim);
            above += select(0.0, 1.0, z > lim);
        }
    }
    let on_self = select(0.5, 1.0, best < 0.6 * t);
    if (!pair && below + above < 0.5) { return vec4<f32>(a, -1e9, SNOW_BASE_NEAR, on_self); }
    if (!pair && above > below) { return vec4<f32>(-1e9, a, -SNOW_BASE_NEAR, on_self); }
    let b = snow_fit_height_at(theirs, select(other_at, vec2<f32>(0.0), other_best < 0.6 * t));
    // a straight edge at any angle: 1/d^2 = 1/dx^2 + 1/dy^2 (inside, from the
    // distances along each axis; past it, the nearer)
    let dxy = (on / max(total, vec2<f32>(1e-6)) - vec2<f32>(0.5)) * 2.0 * r * abs(m);
    let full = r * abs(m) * 0.999;
    var g = min(dxy.x, dxy.y);
    if (g > 0.0) {
        let inv = max(vec2<f32>(1.0) / max(dxy, vec2<f32>(0.004)) - vec2<f32>(1.0) / full, vec2<f32>(0.0));
        g = 1.0 / (length(inv) + 1.0 / full.x);
    }
    if (!pair) { return vec4<f32>(a, -1e9, min(g, SNOW_BASE_NEAR * 0.98), on_self); }
    return vec4<f32>(select(b, a, seed_high), select(a, b, seed_high), min(g, SNOW_BASE_NEAR * 0.98), on_self);
}

// The base map at `xy`: x the upper surface, y the lower one (-1e9: none), z
// how far in from the upper's edge, w 1 open ground (one surface, no edge
// near), 0 an edge near, -1 none.
fn snow_base_at(xy: vec2<f32>) -> vec4<f32> {
    let q = (xy - frame.snow_far.zw) / SNOW_BASE_TEXEL - vec2<f32>(0.5);
    let size = f32(textureDimensions(snow_base).x);
    if (any(q < vec2<f32>(1.0)) || any(q > vec2<f32>(size - 3.0))) { return vec4<f32>(-1e9, -1e9, 0.0, -1.0); }
    let i = vec2<i32>(floor(q));
    let f = fract(q);
    var v: array<vec4<f32>, 4>;
    v[0] = textureLoad(snow_base, i, 0);
    v[1] = textureLoad(snow_base, i + vec2<i32>(1, 0), 0);
    v[2] = textureLoad(snow_base, i + vec2<i32>(0, 1), 0);
    v[3] = textureLoad(snow_base, i + vec2<i32>(1, 1), 0);
    let w = array<f32, 4>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    // the nearest texel says which two surfaces these are; another that tells
    // of others (the next stair's edge) counts by the surface it stands on
    var near = -1;
    for (var k = 0; k < 4; k++) {
        if (v[k].w > 0.25 && (near < 0 || w[k] > w[near])) { near = k; }
    }
    if (near < 0) { return vec4<f32>(-1e9, -1e9, 0.0, -1.0); }
    var ref_v = v[near];
    var edges = 0.0;
    for (var k = 0; k < 4; k++) {
        let opened = v[k].w > 0.25 && snow_base_open(v[k]);
        if (v[k].w > 0.25 && !opened) { edges += 1.0; }
        // (an open texel nearest, an edge's beside: that one's surfaces)
        if (snow_base_open(ref_v) && v[k].w > 0.25 && !opened && abs(snow_base_own(v[k]) - snow_base_own(v[near])) < 0.15) { ref_v = v[k]; }
    }
    var hi = vec2<f32>(0.0);
    var lo = vec2<f32>(0.0);
    var g = vec2<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        if (v[k].w < 0.25) { continue; }
        let wk = w[k] + 1e-4;
        let own = snow_base_own(v[k]);
        let same_hi = v[k].x < -1e8 || ref_v.x < -1e8 || abs(v[k].x - ref_v.x) < 0.1;
        let same_lo = v[k].y < -1e8 || ref_v.y < -1e8 || abs(v[k].y - ref_v.y) < 0.1;
        var t = v[k];
        if (!same_hi || !same_lo || (snow_base_open(v[k]) && edges > 0.5)) {
            let to_hi = select(1e6, abs(own - ref_v.x), ref_v.x > -1e8);
            let to_lo = select(1e6, abs(own - ref_v.y), ref_v.y > -1e8);
            if (min(to_hi, to_lo) > 0.2) { continue; }
            t = select(vec4<f32>(-1e9, own, -SNOW_BASE_NEAR, 1.0), vec4<f32>(own, -1e9, SNOW_BASE_NEAR, 1.0), to_hi < to_lo);
        }
        if (t.x > -1e8) { hi += vec2<f32>(t.x, 1.0) * wk; }
        if (t.y > -1e8) { lo += vec2<f32>(t.y, 1.0) * wk; }
        g += vec2<f32>(t.z, 1.0) * wk;
    }
    if (g.y < 1e-6) { return vec4<f32>(-1e9, -1e9, 0.0, -1.0); }
    return vec4<f32>(
        select(-1e9, hi.x / max(hi.y, 1e-6), hi.y > 1e-5),
        select(-1e9, lo.x / max(lo.y, 1e-6), lo.y > 1e-5),
        g.x / g.y,
        select(0.0, 1.0, edges < 0.5));
}

// Whether a texel (or a reading) of the base map is open ground, and the
// surface it stands on (-1e9: none).
fn snow_base_open(v: vec4<f32>) -> bool {
    return v.x > -1e8 && v.y < -1e8 && v.z > SNOW_BASE_NEAR * 0.99;
}

fn snow_base_own(v: vec4<f32>) -> f32 {
    return select(v.y, v.x, v.z > 0.0);
}

// How much of the base map's texels round `xy` lie on a level surface
// themselves (0..1): a steep face's beside one carry its height on, but
// snow lies on none of it.
fn snow_base_on(xy: vec2<f32>) -> f32 {
    let q = (xy - frame.snow_far.zw) / SNOW_BASE_TEXEL - vec2<f32>(0.5);
    let size = f32(textureDimensions(snow_base).x);
    if (any(q < vec2<f32>(1.0)) || any(q > vec2<f32>(size - 3.0))) { return 0.0; }
    let i = vec2<i32>(floor(q));
    let f = fract(q);
    let on = vec4<f32>(
        select(0.0, 1.0, textureLoad(snow_base, i, 0).w > 0.75),
        select(0.0, 1.0, textureLoad(snow_base, i + vec2<i32>(1, 0), 0).w > 0.75),
        select(0.0, 1.0, textureLoad(snow_base, i + vec2<i32>(0, 1), 0).w > 0.75),
        select(0.0, 1.0, textureLoad(snow_base, i + vec2<i32>(1, 1), 0).w > 0.75));
    return mix(mix(on.x, on.y, f.x), mix(on.z, on.w, f.x), f.y);
}

// The terrain's own height where a surface is it (smooth, at any cell).
fn snow_base_terrain(z: f32, xy: vec2<f32>) -> vec2<f32> {
    let t = rain_terrain(xy);
    if (z < -1e8 || t < -1e8 || abs(z - t) > 0.35) { return vec2<f32>(z, 0.0); }
    // (as far as the map is off it on a slope, no more: within 35 cm, the top
    // of what is half sunk in the ground was taken for the ground, its snow
    // under it, a hole)
    let n = rain_terrain_normal(xy);
    let steep = select(0.0, length(n.xy) / max(n.z, 0.3), n.z > 0.0);
    // (a steep hill: all of it, the map is far off there, flecks of snow)
    let off = max(0.05 + 0.1 * min(steep, 1.5) + max(rain_terrain_bend(xy, t), 0.0), 0.35 * smoothstep(0.55, 0.85, steep));
    if (abs(z - t) > off) { return vec2<f32>(z, 0.0); }
    return vec2<f32>(t, 1.0);
}

// A triangle of deep snow's grid, judged once a frame for every corner that
// draws it (`fs_snow_cells`): x how bent it is (how far the surface halfway
// along a side is off the line between its ends: an edge between coarse
// corners, halfway along a slope its middle height, halfway over a step one
// side's; by the cells' own size alone, far snow bridged steps in slopes
// that sank into place as I came near), y 1 where it cannot lie on what is
// under it.
fn snow_triangle_judge(at: array<vec2<f32>, 3>, b: array<vec4<f32>, 3>, s: f32) -> vec2<f32> {
    var hi_ref = -1e9;
    var lo_ref = 1e9;
    var lone = false;
    for (var k = 0u; k < 3u; k++) {
        let own = snow_base_own(b[k]);
        lone = lone || own < -1e8;
        if (own > -1e8) {
            hi_ref = max(hi_ref, own);
            lo_ref = min(lo_ref, own);
        }
    }
    if (hi_ref < -1e8) { return vec2<f32>(0.0); }
    let reach_t = max(distance(at[0], at[1]), max(distance(at[1], at[2]), distance(at[0], at[2])));
    let apart = 0.1 + 0.6 * reach_t;
    let range = hi_ref - lo_ref;
    var bent = 0.0;
    if (range > 0.15 && range <= apart && s > 0.1) {
        for (var k = 0u; k < 3u; k++) {
            let o = (k + 1u) % 3u;
            let half_way = snow_base_own(snow_base_at(0.5 * (at[k] + at[o])));
            if (half_way > -1e8) { bent = max(bent, abs(half_way - 0.5 * (snow_base_own(b[k]) + snow_base_own(b[o])))); }
        }
    }
    let edge = range > apart || lone || bent > 0.06 + 0.2 * range;
    // a triangle that cannot lie on what is under it is left out whole: one
    // over a blanket's folds and a pillow, cut pixel by pixel, left shards
    // of it hung in the air over them. Its middle and the middles of its
    // sides against the surface there, lower than all its corners' (one
    // across a stair's step meets one or the other: its snow fills the
    // step) (by its corners' own surfaces; the
    // upper's at an edge, where what is lower is the other side of the edge
    // and the snow is cut there pixel by pixel, unless it is a third
    // surface between the two)
    // (not over open ground, one surface with no edge near, where every
    // triangle lies: most of them)
    let open_all = snow_base_open(b[0]) && snow_base_open(b[1]) && snow_base_open(b[2]);
    if (!open_all) {
        let tol = 0.06 + 0.25 * reach_t;
        for (var k = 0u; k < 4u; k++) {
            var w = vec3<f32>(1.0 / 3.0);
            if (k < 3u) { w = vec3<f32>(0.5); w[k] = 0.0; }
            var plane = 0.0;
            for (var c = 0u; c < 3u; c++) { plane += w[c] * select(snow_base_own(b[c]), hi_ref, edge); }
            let p = w.x * at[0] + w.y * at[1] + w.z * at[2];
            // (the highest within 6 cm: a gap between a table's planks, a
            // deck's boards, is bridged; dropped, it left holes along them)
            var f = snow_floor_at(p);
            for (var e = 0u; e < 4u; e++) {
                let off = select(vec2<f32>(0.0, 0.06), vec2<f32>(0.06, 0.0), e < 2u) * select(1.0, -1.0, (e & 1u) == 1u);
                let fe = snow_floor_at(p + off);
                if (fe.y > 0.5) { f = vec2<f32>(max(f.x, fe.x), 1.0); }
            }
            if (f.y > 0.5 && plane - f.x > tol && select((f.x < lo_ref - tol), (f.x > lo_ref + tol), edge)) { return vec2<f32>(bent, 1.0); }
        }
    }
    return vec2<f32>(bent, 0.0);
}

// Deep snow's grid points' shape (`fs_snow_point_shape`): the pillows'
// (x their height, 0..1; yz its slope a metre) and the snow pushed up round
// the footprints (x its height, a share of the lift; yz its slope), clumped.
@group(0) @binding(43) var snow_point_pillow: texture_2d<f32>;
@group(0) @binding(44) var snow_point_bank: texture_2d<f32>;

struct SnowPointShape {
    @location(0) pillow: vec4<f32>,
    @location(1) bank: vec4<f32>,
};

@fragment
fn fs_snow_point_shape(in: RainWetOut) -> SnowPointShape {
    var out: SnowPointShape;
    out.pillow = vec4<f32>(0.8, 0.0, 0.0, 0.0);
    out.bank = vec4<f32>(0.0);
    let g = snow_mesh_grid();
    let n = u32(g.x);
    let levels = u32(g.z);
    let px = vec2<u32>(in.clip.xy);
    if (px.x > n || px.y >= (n + 1u) * levels) { return out; }
    let level = px.y / (n + 1u);
    let point = vec2<u32>(px.x, px.y % (n + 1u));
    let q = snow_square(level, n, levels);
    if (!snow_point_used(q, n, g.y, level, point)) { return out; }
    let xy = snow_mesh_morph(q.origin + vec2<f32>(point), q.s, q.half, q.me, q.last);
    // (a cell or so: its corners' reach, as drawn)
    let d_me = abs(xy - q.me);
    let grow = select(smoothstep(SNOW_MESH_MORPH_FROM, SNOW_MESH_MORPH_TO, max(d_me.x, d_me.y) / q.half), 0.0, q.last);
    let span = q.s * (1.0 + grow);
    let b0 = snow_pillow(xy);
    // (w: the terrain a span off on four sides, summed, for the snow's sag
    // into a hollow: once a point, not at each of its corners)
    let rim = rain_terrain(xy + vec2<f32>(span, 0.0)) + rain_terrain(xy - vec2<f32>(span, 0.0))
        + rain_terrain(xy + vec2<f32>(0.0, span)) + rain_terrain(xy - vec2<f32>(0.0, span));
    out.pillow = vec4<f32>(b0, vec2<f32>(snow_pillow(xy + vec2<f32>(0.03, 0.0)) - b0, snow_pillow(xy + vec2<f32>(0.0, 0.03)) - b0) / 0.03, rim);
    if (frame.snow_trail.z > 0.0) {
        let bank = snow_bank(xy, clamp(span * 0.7, 0.09, 0.22)) * (1.0 - smoothstep(0.35, 0.64, span));
        let c0 = snow_clumps(xy);
        let slope = bank.yz * c0 + bank.x * vec2<f32>(
            snow_clumps(xy + vec2<f32>(0.03, 0.0)) - c0,
            snow_clumps(xy + vec2<f32>(0.0, 0.03)) - c0) / 0.03;
        // (w: how deep the prints a span round it are pressed, the least of
        // nine, 0 where it is not in one: how far the grid sinks into a
        // trench, `vs_snow_mesh`)
        var least = 0.0;
        if (snow_print_at(xy) > 0.05) {
            least = 1.0;
            for (var k = 0; k < 9; k++) {
                least = min(least, snow_print_at(xy + vec2<f32>(f32(k % 3 - 1), f32(k / 3 - 1)) * span));
            }
        }
        out.bank = vec4<f32>(bank.x * c0, slope, least);
    }
    return out;
}

// Deep snow's grid triangles judged this frame (`fs_snow_cells`): two texels
// a cell (its two triangles), its square's n rows under the finer one's.
@group(0) @binding(42) var snow_cells: texture_2d<f32>;

@fragment
fn fs_snow_cells(in: RainWetOut) -> @location(0) vec4<f32> {
    let g = snow_mesh_grid();
    let n = u32(g.x);
    let levels = u32(g.z);
    let px = vec2<u32>(in.clip.xy);
    if (px.x >= 2u * n || px.y >= n * levels) { return vec4<f32>(0.0); }
    let level = px.y / n;
    let cell_ij = vec2<u32>(px.x / 2u, px.y % n);
    let q = snow_square(level, n, levels);
    // (none for a cell not drawn: the finer square's, a quarter of each
    // coarser square, and past the reach)
    if (snow_cell_skipped(q, n, g.y, level, vec2<i32>(cell_ij))) { return vec4<f32>(0.0); }
    let first = (px.x % 2u) * 3u;
    let corners = array<vec2<u32>, 6>(
        vec2<u32>(0u, 0u), vec2<u32>(1u, 0u), vec2<u32>(1u, 1u),
        vec2<u32>(0u, 0u), vec2<u32>(1u, 1u), vec2<u32>(0u, 1u));
    var at: array<vec2<f32>, 3>;
    var b: array<vec4<f32>, 3>;
    for (var k = 0u; k < 3u; k++) {
        let point = cell_ij + corners[first + k];
        at[k] = snow_mesh_morph(q.origin + vec2<f32>(point), q.s, q.half, q.me, q.last);
        b[k] = textureLoad(snow_points, vec2<i32>(i32(point.x), i32(level * (n + 1u) + point.y)), 0);
        if (b[k].w < -0.5) { return vec4<f32>(0.0); }
    }
    return vec4<f32>(snow_triangle_judge(at, b, q.s), 0.0, 0.0);
}

// Deep snow's grid points this frame (`fs_snow_points`): a texel each, its
// square's (n + 1) rows under the finer one's.
@group(0) @binding(40) var snow_points: texture_2d<f32>;

// What `fs_snow_points` writes for each of deep snow's grid points
// (`vs_snow_mesh` reads it for every corner of the cells round it): `base`
// the base map at the point, after the square's morph (`snow_base_at`), w
// -1 for none; and on the surface it lies on (`ground`): xy the surface's
// slope (its rise a metre, along x and y), z its height (the terrain's own
// where it is the terrain), w how deep the snow memory lies there plus 4
// where it is the terrain (z -1e9 and w 0: no surface of its own).
struct SnowPointOut {
    @location(0) base: vec4<f32>,
    @location(1) ground: vec4<f32>,
};

@group(0) @binding(41) var snow_point_ground: texture_2d<f32>;

@fragment
fn fs_snow_points(in: RainWetOut) -> SnowPointOut {
    var out: SnowPointOut;
    out.ground = vec4<f32>(0.0, 0.0, -1e9, 0.0);
    let g = snow_mesh_grid();
    let n = u32(g.x);
    let levels = u32(g.z);
    let px = vec2<u32>(in.clip.xy);
    out.base = vec4<f32>(-1e9, -1e9, 0.0, -1.0);
    if (px.x > n || px.y >= (n + 1u) * levels) { return out; }
    let level = px.y / (n + 1u);
    let point = vec2<u32>(px.x, px.y % (n + 1u));
    let q = snow_square(level, n, levels);
    // (none for a point no drawn cell reads: inside the finer square, past
    // the reach)
    if (!snow_point_used(q, n, g.y, level, point)) { return out; }
    let at = snow_mesh_morph(q.origin + vec2<f32>(point), q.s, q.half, q.me, q.last);
    var b = snow_base_at(at);
    out.base = b;
    if (b.w < -0.5) { return out; }
    // (a point on a steep face stands on none: a statue's head was wrapped
    // in the snow of its top carried down its sides, a white hood; only
    // where the surface it takes from beside it stands over the face, a
    // top's carried down it. A wall's foot takes the ground's, under the
    // face, and the snow goes on into it, hidden)
    let face_z = rain_surface_height(at, frame.camera_pos.z);
    if (face_z > -1e8 && snow_base_own(b) > face_z + 0.05 && snow_base_on(at) < 0.5) {
        b.x = select(b.x, -1e9, b.z > 0.0);
        b.y = select(b.y, -1e9, b.z <= 0.0);
    }
    out.base = b;
    // the surface it lies on, for every corner that stands on it
    // (`vs_snow_mesh`: not one carried past an edge, or under a roof)
    let own = snow_base_own(b);
    if (own < -1e8) { return out; }
    let on_terrain = snow_base_terrain(own, at);
    out.ground = vec4<f32>(snow_ground_tilt(at, on_terrain.x, on_terrain.y > 0.5), on_terrain.x, snow_memory_depth(at) + 4.0 * on_terrain.y);
    return out;
}

// The ground's slope at `xy` under deep snow on the surface at `z` (its
// rise a metre along x and y), from the same surface 12 cm on each way (the
// terrain's own where it is the terrain).
fn snow_ground_tilt(xy: vec2<f32>, z: f32, terrain: bool) -> vec2<f32> {
    var tilt = vec2<f32>(0.0);
    for (var axis = 0; axis < 2; axis++) {
        let step = select(vec2<f32>(0.0, 0.12), vec2<f32>(0.12, 0.0), axis == 0);
        let p = snow_base_at(xy + step);
        let q = snow_base_at(xy - step);
        var ahead = select(p.y, p.x, abs(p.x - z) < abs(p.y - z));
        var back = select(q.y, q.x, abs(q.x - z) < abs(q.y - z));
        if (terrain) {
            ahead = rain_terrain(xy + step);
            back = rain_terrain(xy - step);
        }
        let ahead_on = ahead > -1e8 && abs(ahead - z) < 0.25;
        let back_on = back > -1e8 && abs(z - back) < 0.25;
        let da = select(0.0, ahead - z, ahead_on);
        let db = select(0.0, z - back, back_on);
        // (over the sides known: with one, its 12 cm alone. Over 24 cm, a
        // slope at an edge came out half as steep as it is)
        let span = 0.12 * (select(0.0, 1.0, ahead_on) + select(0.0, 1.0, back_on));
        tilt[axis] = (da + db) / max(span, 0.12);
    }
    return tilt;
}

@vertex
fn vs_snow_mesh(@builtin(vertex_index) vertex: u32, @builtin(instance_index) layer: u32) -> SnowMeshOut {
    let g = snow_mesh_grid();
    let n = u32(g.x);
    let reach = g.y;
    let levels = u32(g.z);
    let corners = array<vec2<u32>, 6>(
        vec2<u32>(0u, 0u), vec2<u32>(1u, 0u), vec2<u32>(1u, 1u),
        vec2<u32>(0u, 0u), vec2<u32>(1u, 1u), vec2<u32>(0u, 1u));
    let quad = vertex / 6u;
    let level = min(quad / (n * n), levels - 1u);
    let local = quad % (n * n);
    let cell_ij = vec2<u32>(local % n, local / n);
    // Nested squares around my avatar (not the camera: orbiting leaves
    // them still), each `n` cells a side, each level's cells twice its
    // finer one's. Each is centred on me snapped to twice its own cell, so
    // its vertices lie on the world's grid of its cells and the finer
    // square inside it covers whole cells of it: as I walk, a vertex never
    // slides over the ground (one warped grid moved its coarse cells a fine
    // cell at a time, and they changed shape: the snow's outline popped)
    let cam = frame.camera_pos.xyz;
    let q = snow_square(level, n, levels);
    let me = q.me;
    var out: SnowMeshOut;
    out.valid = 0.0;
    out.n = vec3<f32>(0.0, 0.0, 1.0);
    out.ground = vec3<f32>(0.0, 0.0, 1.0);
    out.base = -1e9;
    out.stand = 0.0;
    out.lies = 0.0;
    out.dip = 0.0;
    // the finer square's cells (drawn by it), and the cells past the
    // reach: nothing (a triangle of one point)
    if (snow_cell_skipped(q, n, reach, level, vec2<i32>(cell_ij))) {
        out.world = cam;
        out.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return out;
    }
    out.world = cam;
    out.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    // this triangle's corners on the base map. Over an edge it is drawn
    // twice: once as the lower surface's snow, on into what stands over it,
    // once as the upper's, cut pixel by pixel where that ends
    let first = (vertex % 6u) / 3u * 3u;
    var at: array<vec2<f32>, 3>;
    var b: array<vec4<f32>, 3>;
    var hi_ref = -1e9;
    var lo_ref = 1e9;
    for (var k = 0u; k < 3u; k++) {
        let point = cell_ij + corners[first + k];
        at[k] = snow_mesh_morph(q.origin + vec2<f32>(point), q.s, q.half, me, q.last);
        // (read from the grid's points, `fs_snow_points`: each worked out
        // once a frame, not again at each of the up to twelve corners that
        // share it)
        b[k] = textureLoad(snow_points, vec2<i32>(i32(point.x), i32(level * (n + 1u) + point.y)), 0);
        if (b[k].w < -0.5) { return out; }
        let own = snow_base_own(b[k]);
        if (own > -1e8) {
            hi_ref = max(hi_ref, own);
            lo_ref = min(lo_ref, own);
        }
    }
    if (hi_ref < -1e8) { return out; }
    let reach_t = max(distance(at[0], at[1]), max(distance(at[1], at[2]), distance(at[0], at[2])));
    let apart = 0.1 + 0.6 * reach_t;
    let mine = vertex % 3u;
    let xy = at[mine];
    let own_z = snow_base_own(b[mine]);
    var lone = false;
    for (var k = 0u; k < 3u; k++) { lone = lone || snow_base_own(b[k]) < -1e8; }
    // an edge runs between its corners; or past one the upper surface ends
    // with nothing known under it (a face)
    // (an edge between coarse corners too: halfway along a slope is its middle
    // height, halfway over a step is one side's. By the cells' own size alone,
    // far snow bridged steps in slopes that sank into place as I came near)
    let range = hi_ref - lo_ref;
    // (how bent it is, and whether it can lie on what is under it: the
    // triangle's own, judged once a frame, `fs_snow_cells`)
    let judged = textureLoad(snow_cells, vec2<i32>(i32(cell_ij.x * 2u + first / 3u), i32(level * n + cell_ij.y)), 0);
    let bent = judged.x;
    let edge = range > apart || lone || bent > 0.06 + 0.2 * range;
    let side = select(apart, min(apart, 0.5 * range), range > 0.15);
    // and in under an upper surface, the lower one's snow, sloping down to
    // what it lies on: a wall hides it, under a roof it is the snow's end (a
    // sheet cut off at a cell's edge hung in the air there)
    var under = !edge && layer == 1u;
    for (var k = 0u; k < 3u; k++) {
        under = under && b[k].w < 0.5 && b[k].z > 0.0 && b[k].y > -1e8 && b[k].x - b[k].y > SNOW_FILL_STEP;
    }
    // (all on one ground: under a tree's leaves the lower surface is another
    // leaf here, the ground there, and its snow hung from them in streaks)
    for (var k = 1u; k < 3u; k++) {
        under = under && abs(b[k].y - b[0].y) < apart;
    }
    if (!edge && layer == 1u && !under) { return out; }
    if (lone && layer == 0u && range <= apart && bent < 0.06 + 0.2 * range) { return out; }
    // (and one that cannot lie on what is under it, `snow_triangle_judge`)
    if ((!edge || layer == 1u) && judged.y > 0.5) { return out; }
    // (and none of it under the water, the whole triangle: its corner
    // dropped alone stood at the screen's middle, the triangle stretched
    // to it, slivers along the shores. Each corner stands on its own
    // surface or a higher one, under a roof on the lower)
    var low = lo_ref;
    if (under) {
        for (var k = 0u; k < 3u; k++) { low = min(low, b[k].y); }
    }
    if (low < frame.params.y) { return out; }
    let high = edge && layer == 1u;
    // my surface's height (carried on where it has ended) and whether I
    // stand on it
    var z = own_z;
    var mine_on = true;
    if (edge) {
        let ref_z = select(lo_ref, hi_ref, high);
        mine_on = own_z > -1e8 && abs(own_z - ref_z) <= side;
        // (the upper surface carried on past its edge, where the map knows it)
        if (!mine_on) { z = select(ref_z, b[mine].x, high && b[mine].x > -1e8 && abs(b[mine].x - ref_z) < 0.2); }
    }
    if (under) {
        z = b[mine].y;
        mine_on = false;
    }
    // how far in from the edge of the upper surface, and the step there
    var inset = b[mine].z;
    let on_hi = inset > 0.0;
    let rise = select(1e3, b[mine].x - b[mine].y, b[mine].x > -1e8 && b[mine].y > -1e8);
    // (under the water: the whole triangle left out, above)
    if (z < -1e8) { return out; }
    // the ground under it and the snow memory there: its point's
    // (`fs_snow_points`) where it stands on its own surface; a corner
    // carried past an edge or under a roof works its own out
    let point_mine = cell_ij + corners[first + mine];
    let gp = textureLoad(snow_point_ground, vec2<i32>(i32(point_mine.x), i32(level * (n + 1u) + point_mine.y)), 0);
    let gp_terrain = gp.w >= 3.5;
    var on_terrain = vec2<f32>(gp.z, select(0.0, 1.0, gp_terrain));
    var tilt = gp.xy;
    if (!(mine_on && !under) || gp.z < -1e8) {
        // (not a corner carrying an upper surface on past its edge: on a
        // hill, a low ledge's height was within the terrain's reach there
        // and taken for it, the corner dragged down to the ground, the snow
        // in spikes)
        on_terrain = snow_base_terrain(z, xy);
        if (high && !mine_on) { on_terrain = vec2<f32>(z, 0.0); }
        tilt = snow_ground_tilt(xy, on_terrain.x, on_terrain.y > 0.5);
    }
    z = on_terrain.x;
    let ground = normalize(vec3<f32>(-tilt, 1.0));
    let fade = snow_mesh_edge(xy, me, reach) * smoothstep(0.55, 0.85, ground.z) * smoothstep(0.707, 0.788, ground.z);
    // (a corner with no surface of its own, carrying the upper one on past
    // its edge into nothing known, has no memory either: the corners' that
    // stand on it. With none, the snow's outline (`lies`) fell toward it,
    // and the snow stopped short of the edge, a gap along it)
    var memory = gp.w - select(0.0, 4.0, gp_terrain);
    if (own_z < -1e8) {
        memory = 0.0;
        for (var k = 0u; k < 3u; k++) {
            if (snow_base_own(b[k]) > -1e8) {
                let p = cell_ij + corners[first + k];
                let o = textureLoad(snow_point_ground, vec2<i32>(i32(p.x), i32(level * (n + 1u) + p.y)), 0);
                memory = max(memory, o.w - select(0.0, 4.0, o.w >= 3.5));
            }
        }
    }
    let lying = memory * fade;
    let deep = lying * smoothstep(SNOW_MESH_SOLID, 0.9, lying) * SNOW_DEEP_TOP * 0.8;
    // toward its own edge snow rounds down to nothing, the same at every
    // distance; a low step it fills over instead
    var keep = 1.0;
    var fill = 0.0;
    // (nothing known under the edge: a drop)
    let open = snow_step_open(select(select(hi_ref - lo_ref, 1e3, lone || under), rise, mine_on), SNOW_FILL_STEP);
    if (mine_on && on_hi) {
        keep = mix(1.0, snow_shoulder(inset, clamp(1.6 * deep, 0.08, SNOW_BASE_NEAR * 0.95)).x, open);
        if (inset >= SNOW_BASE_NEAR * 0.95) { keep = 1.0; }
    } else if (mine_on) {
        // (down to nothing before the map stops knowing the step, 30 cm out:
        // under a blanket hung off a seat, the fill stopped there in a ledge
        // 16 cm up, a strip in the air)
        let fill_slope = max(SNOW_FILL_SLOPE, rise / (SNOW_BASE_NEAR * 0.85));
        fill = select(0.0, max(rise - max(-inset, 0.0) * fill_slope, 0.0) * (1.0 - open), rise < 100.0);
    } else if (high) {
        // (past it, on down: the edge is where it meets its surface)
        keep = mix(1.0, max(min(inset, 0.0) / max(deep, 0.05), -0.6), open);
    } else {
        fill = select(hi_ref - lo_ref, 0.0, under) * (1.0 - open);
        if (under || open > 0.5) {
            // (nothing by 26 cm in, and into the ground past it)
            let gone = select(1.0, clamp(inset / 0.26, 0.0, 1.2), b[mine].w < 0.5);
            keep = 1.0 - gone * gone * (2.0 - gone) - 0.4 * max(gone - 0.9, 0.0);
        }
    }
    var billow = 0.0;
    var billow_slope = vec2<f32>(0.0);
    let body = max(keep, 0.0);
    // its point's pillow and bank, and what the cells round it read
    // (`fs_snow_point_shape`, once a point: a bank reads the footprints'
    // map 25 times, the trench's depth 9, the terrain's sag 4)
    let at_point = vec2<i32>(i32(point_mine.x), i32(level * (n + 1u) + point_mine.y));
    let pillow = textureLoad(snow_point_pillow, at_point, 0);
    let bank = textureLoad(snow_point_bank, at_point, 0);
    if (deep > 0.0) {
        let amp = min(deep * 0.3, 0.06) * body;
        billow = (pillow.x - 0.8) * amp + min(deep * 0.7, 0.14) * body * bank.x;
        billow_slope = pillow.yz * amp + min(deep * 0.7, 0.14) * body * bank.yz;
    }
    let top = z + deep * keep + fill + billow;
    // (rounded toward the edge: lit by the edge's own way out)
    var round_slope = vec2<f32>(0.0);
    if (mine_on && on_hi && keep < 0.999) {
        let e = 0.04;
        let gx = snow_base_at(xy + vec2<f32>(e, 0.0)).z - snow_base_at(xy - vec2<f32>(e, 0.0)).z;
        let gy = snow_base_at(xy + vec2<f32>(0.0, e)).z - snow_base_at(xy - vec2<f32>(0.0, e)).z;
        let way = vec2<f32>(gx, gy) / max(length(vec2<f32>(gx, gy)), 1e-4);
        round_slope = -way * snow_shoulder(max(inset, 0.0), clamp(1.6 * deep, 0.08, SNOW_BASE_NEAR * 0.95)).y * deep * open;
    }
    let nrm = normalize(vec3<f32>(-tilt + round_slope - billow_slope, 1.0));
    var lift = 0.008;
    if (on_terrain.y > 0.5) {
        // (the terrain a span off on four sides, summed: `pillow.w`)
        let rim = pillow.w;
        let sag = select(clamp(z - rim * 0.25, 0.0, 0.3), 0.0, rim < -1e8);
        lift += smoothstep(0.0, 0.06, deep * body) * (max(rain_terrain_bend(xy, z), 0.0) + sag + clamp((distance(vec3<f32>(xy, z), cam) - 15.0) * 0.004, 0.0, 0.1));
    }
    var dip = 0.0;
    if (frame.snow_trail.z > 0.0 && deep * body > 0.03) {
        // (how deep the prints round it are, the least of nine: `bank.w`)
        dip = max(top - z, 0.0) * 0.9 * 0.85 * bank.w;
    }
    out.base = z;
    out.ground = ground;
    out.n = nrm;
    out.dip = dip;
    out.stand = top + lift - z;
    out.lies = lying;
    out.world = vec3<f32>(xy, top + lift - dip);
    out.clip = world_clip(out.world);
    // 1 plain, 3 the lower surface's at an edge, 4 the upper's
    out.valid = select(1.0, select(3.0, 4.0, high), edge || under);
    return out;
}

// Deep snow's shoulder at `edge` m from where it stops, over `shoulder` m:
// x how much of its height stands (round on top, down to nothing at the
// edge: 1 - (1 - u)^2), y how fast that falls toward the edge (per m).
fn snow_shoulder(edge: f32, shoulder: f32) -> vec2<f32> {
    let u = clamp(edge / shoulder, 0.0, 1.0);
    return vec2<f32>(1.0 - (1.0 - u) * (1.0 - u), 2.0 * (1.0 - u) / shoulder);
}

// The highest step snow fills (m).
const SNOW_FILL_STEP: f32 = 0.42;

// How much of an edge a step of `rise` m is to snow that fills steps up to
// `cap` (0: filled over, 1: a drop or a wall).
fn snow_step_open(rise: f32, cap: f32) -> f32 {
    return smoothstep(cap * 0.85, cap, rise);
}

// How steeply it lies there (m/m).
const SNOW_FILL_SLOPE: f32 = 0.8;

// How deep the snow lies (0..1) before deep snow's surface stands: where
// the cover is whole (`snow_cover_lit`: settled snow covers all from 0.65).
// Thinner, it is the flat dusting on the ground itself. The surface writes
// the depth, which the wet pass after it reads: a surface partly seen
// through showed the ground half through it, and took the wet pass's wet
// sheen and puddles as if it were the ground (a square of them around me,
// as a dusting lay or as the snow melted in rain).
const SNOW_MESH_SOLID: f32 = 0.65;

// A pixel of deep snow's own surface (`vs_snow_mesh`, drawn opaque before
// the wet pass, which reads its depth as the ground's): within the grid,
// standing over the topmost surface where the snow lies whole. The wet pass
// leaves it alone: it laid its wet sheen and its puddles (ice, in snow) on
// the snow, read as level ground.
fn on_deep_snow(world: vec3<f32>) -> bool {
    return deep_snow_over(world) > 0.5;
}

// How surely: 0 the ground, 1 deep snow's top, 0.4 within a few centimetres
// of the ground, either of the two (deep snow's thin edge, or bare ground
// the map is a little off). There the flat snow is drawn and no wet: on
// deep snow's edge, snow over snow; on the ground, the gap filled. Left
// out as deep snow, every such gap showed grass.
fn deep_snow_over(world: vec3<f32>) -> f32 {
    if (!snow_deep()) { return 0.0; }
    // the grid's square around my avatar, short of its fading rim
    let d = abs(world.xy - snow_mesh_me());
    if (max(d.x, d.y) > snow_mesh_grid().y * SNOW_MESH_EDGE_FROM) { return 0.0; }
    // (and only where deep snow's own base map holds snow: where it left a
    // surface out (too small, a steep face, nothing level near) the flat snow
    // was left off too, and the ground showed bare or through a thin veil)
    // (the base map first: a load, where the surface below reads the
    // shelter map four times and the terrain)
    let base = snow_base_at(world.xy);
    if (base.w < -0.5) { return 0.0; }
    let base_z = snow_base_own(base);
    if (base_z < -1e8) { return 0.0; }
    let surface = snow_mesh_surface(world.xy, frame.camera_pos.z);
    if (surface < -1e8 || abs(base_z - surface) > 0.15 + 0.5 * max(world.z - surface, 0.0)) { return 0.0; }
    // (and only on what deep snow lies on itself: a stair's step, too narrow
    // for it, has the ground's height carried under it within a riser, and
    // was taken for deep snow: neither drawn there, the steps bare)
    if (snow_base_on(world.xy) < 0.5 && world.z - surface < 0.35) { return 0.0; }
    // 8 mm at least: the surface's lift over what it lies on
    let up = world.z - surface;
    // (a lip past an edge: well over the ground below it, within the snow's
    // height of what is beside it)
    if (up > 0.35) {
        let side = array<vec2<f32>, 4>(vec2<f32>(0.1, 0.0), vec2<f32>(-0.1, 0.0), vec2<f32>(0.0, 0.1), vec2<f32>(0.0, -0.1));
        for (var k = 0; k < 4; k++) {
            let beside = world.z - snow_mesh_surface(world.xy + side[k], frame.camera_pos.z);
            if (beside > -0.02 && beside < SNOW_DEEP_TOP && snow_memory_depth(world.xy + side[k]) > SNOW_MESH_SOLID) { return 1.0; }
        }
    }
    // (as high as a pile stands: `SNOW_PILE_MAX` full covers)
    if (!(up > 0.005 && up < SNOW_DEEP_TOP * SNOW_PILE_MAX + 0.02)) { return 0.0; }
    // where the snow lies whole (the memory first: the ground's facing
    // below reads the surface five times)
    let lying = snow_memory_depth(world.xy);
    if (lying <= SNOW_MESH_SOLID) { return 0.0; }
    // (a footprint's floor is as low: it is deep snow's)
    let pressed = snow_print_at(world.xy);
    // (the terrain itself, by its own height: on a steep hill the shelter
    // map's surface is off it by a few centimetres, and the bare ground
    // where deep snow drew no triangle was taken for deep snow, the flat
    // snow left off it: seams of bare ground across the hill)
    // (not a footprint's floor: carved within 3 cm of the terrain, it was
    // taken for the ground, and the wet pass laid the flat snow over it)
    if (pressed < 0.2) {
        let terrain = rain_terrain(world.xy);
        let bend = rain_terrain_bend(world.xy, terrain);
        let far_off = clamp((distance(world, frame.camera_pos.xyz) - 15.0) * 0.012, 0.0, 0.4);
        if (bend >= 0.0 && abs(world.z - terrain) < 0.03 + bend + far_off) { return 0.0; }
    }
    if (lying * smoothstep(0.55, 0.85, snow_mesh_ground(world.xy).z) <= SNOW_MESH_SOLID) { return 0.0; }
    return select(1.0, 0.4, up < 0.07 && pressed < 0.2);
}

// (the depth it writes, the footprints carved, is never nearer than its
// face: the test rules out before the shader what is hidden behind a wall
// or an avatar. Without it every pixel of the grid, seen or not, marched
// the footprints' map and was lit. Taken off where the device does not
// know it, `crate::env_shader_source`)
@fragment
@early_depth_test(less_equal)
fn fs_snow_mesh(in: SnowMeshOut) -> WaterDepthOut {
    // (its own facing, from its face: the top side, whatever way it winds)
    let across = cross(dpdx(in.world), dpdy(in.world));
    let face = across * select(1.0, -1.0, across.z < 0.0);
    if (in.valid < 0.999) { discard; }
    // the snow's outline, pixel by pixel: where it lies whole (else the
    // flat snow shows), and on the surface under this very pixel. Across a
    // jump (a roof's edge, a wall's foot) the triangle runs from one height
    // to the other: what of it stands higher over the surface here than the
    // snow does is left out, so the snow ends where what holds it ends
    if (in.lies <= SNOW_MESH_SOLID) { discard; }
    // the upper surface's snow ends where that does, by its distance at this
    // very pixel (smooth at any angle, whatever the cells)
    let edge_at = snow_base_at(in.world.xy);
    let high = in.valid > 3.5;
    if (high) {
        let own = snow_base_own(edge_at);
        if (edge_at.w < -0.5 || own < in.base - 0.1) { discard; }
    }
    // and nothing hung in the air: a triangle between a high surface and a
    // low one (a chair's back and the ground in front, metres off, its cells
    // wide) stood over the open ground between them, a strip from top to
    // bottom. What stands higher over what is under this very pixel than the
    // snow does (with its fill against a low step) is left out
    let floor_at = snow_floor_smooth(in.world.xy);
    if (floor_at.y > 0.5) {
        let rise = select(0.0, edge_at.x - edge_at.y, edge_at.x > -1e8 && edge_at.y > -1e8);
        let fill_slope = max(SNOW_FILL_SLOPE, rise / (SNOW_BASE_NEAR * 0.85));
        let fill = max(rise - max(-edge_at.z, 0.0) * fill_slope, 0.0) * (1.0 - snow_step_open(rise, SNOW_FILL_STEP));
        let off = distance(in.world, frame.camera_pos.xyz);
        if (in.world.z - floor_at.x > max(in.stand, 0.0) + fill + 0.15 + 0.01 * off) { discard; }
        // (and what lies on a surface carried on past its edge, over the
        // rounded sides of a rock, a hat, an umbrella: the base map carries
        // the surface 30 cm on, the real one under it falls away. The
        // snow's own surface over the real one there, by 10 cm, is left out)
        if (in.base - floor_at.x > 0.1 + 0.01 * off) { discard; }
        // (the upper surface's snow at an edge, closer: by a step of the map
        // over its slope, past the edge it went on down 10 cm over a bed's
        // rails, a roof's trim, in curtains)
        let g = normalize(in.ground);
        if (high && in.base - floor_at.x > 0.05 + 0.08 * length(g.xy) / max(g.z, 0.3) + 0.004 * off) { discard; }
    }
    // seen from under it (the camera low, inside the snow's height): its
    // underside was drawn as its top, a band of black over the ground (by
    // its face, not its smooth facing, whose mounds turn from a low view)
    let n = normalize(in.n);
    if (dot(frame.camera_pos.xyz - in.world, face) < 0.0) { discard; }
    // the footprints carved into the snow drawn whole (`snow_mesh_carve`):
    // the view's own point on their floor or walls, at its own depth, so
    // the feet standing in them show
    let at = snow_mesh_carve(in.world, in.base, normalize(in.ground), in.clip.xy, in.dip);
    if (snow_missed) { discard; }
    // (how deep into a trench: its blue floor and walls)
    snow_sunk = clamp((in.world.z + in.dip - at.z) / 0.3, 0.0, 1.0);
    // where it lies by the level ground under it, lit by its own surface
    // (`snow_cover_lit` tilts it by the footprints' walls)
    // (judged on the ground under the point met, carried along the
    // ground's slope from the pixel's: the view runs up to
    // `SNOW_CARVE_REACH` into a trench, and judged at the pixel's own
    // height, on a slope or past a ledge, no snow lay there: the pixel was
    // dropped, and the trench
    // showed a hole down to the ground's flat snow, in and out as the view
    // turned)
    snow_shaped = 1.0;
    let ground = normalize(in.ground);
    let under = in.base + dot(at.xy - in.world.xy, -ground.xy / max(ground.z, 0.3));
    let lies_at = vec3<f32>(at.xy, under);
    snow_known = in.lies;
    let c = snow_cover_lit(in.clip.xy, at, lies_at, ground, n);
    // opaque or not drawn at all (what it writes in the depth hides the
    // ground): where it is not whole (far, at the distance's fade), the
    // ground's own snow shows instead
    if (c.a < 0.5) { discard; }
    let clip = world_clip(at);
    // AURORA_RAIN_DEBUG=deep: deep snow green; at an edge, its lower
    // surface's red, its upper's yellow
    var tint = vec3<f32>(1.0);
    if (rain_debug > 2.5) { tint = select(select(vec3<f32>(0.55, 1.0, 0.55), vec3<f32>(1.0, 0.45, 0.45), in.valid > 2.5), vec3<f32>(1.0, 1.0, 0.4), in.valid > 3.5); }
    // (never nearer than the face, as the test was promised: the carve's
    // point is along the view past it, its depth worked out again)
    return WaterDepthOut(vec4<f32>(c.rgb / c.a * tint, 1.0), min(clamp(clip.z / max(clip.w, 1e-6), 0.0, 1.0), in.clip.z));
}
