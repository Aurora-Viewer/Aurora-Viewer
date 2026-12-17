// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/CASF.glsl
//     Copyright (C) 2024, Linden Research, Inc.
//     Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class1/interface/glowcombineF.glsl,
//   newview/app_settings/shaders/class1/effects/glowExtractF.glsl,
//   newview/app_settings/shaders/class1/deferred/postDeferredGammaCorrect.glsl,
//   newview/app_settings/shaders/class1/deferred/postDeferredTonemap.glsl,
//   newview/app_settings/shaders/class1/deferred/tonemapUtilF.glsl
//     Copyright (C) 2007-2024, Linden Research, Inc.
//     originally LGPL 2.1 only
//   Khronos PBR Neutral tone mapper (KhronosGroup/ToneMapping), as
//   tonemapUtilF.glsl ships it
//     by The Khronos Group
//     Apache-2.0
//   ACES.hlsl of BakingLab (TheRealMJP/BakingLab), fit by Stephen Hill
//     Copyright (c) 2016 MJP
//     MIT
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// The sharpening follows the no-scaling path of AMD FidelityFX CAS
// (https://github.com/GPUOpen-Effects/FidelityFX-CAS) as Firestorm ships it in
// CASF.glsl, MIT License:
//
// Copyright (c) 2017-2019 Advanced Micro Devices, Inc. All rights reserved.
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
// Copyright (c) 2014 Michal Drobot (for concepts used in "FLOAT APPROXIMATIONS").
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

// Tonemapping (Khronos PBR Neutral or ACES), optional FXAA, output encoding.

@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var hdr_sampler: sampler;

struct PostParams {
    exposure: f32,
    output_srgb: f32,
    tonemapper: f32, // 0 Khronos PBR Neutral, 1 ACES, 2 none (classic skies)
    fxaa: f32,
    sharpen: f32, // AMD CAS sharpness (0 = off)
    glow: f32,    // 1: add the blurred glow (glowcombineF.glsl)
    debug_glow: f32, // AURORA_DEBUG_GLOW: show the glow amount of each pixel
    legacy_gamma: f32, // sky gamma on skies without probe ambiance, else 1
    // Aurora's bloom (bloom.wgsl): the share of the light above the
    // threshold spread around (0 = off), the threshold and its soft knee in
    // exposed units (1 = white), the gain / the number of bloom levels
    bloom: f32,
    bloom_threshold: f32,
    bloom_knee: f32,
    bloom_norm: f32,
    // RenderTonemapMix: share of the tone mapped color over the exposed
    // linear one (tonemapUtilF.glsl), 0 on classic skies
    tonemap_mix: f32,
    // the automatic exposure (exposure.wgsl), copied here on the GPU before
    // the glow, the bloom and this pass
    auto_exposure: f32,
    // a cut-out photo (FrameParams::cutout): the scene's alpha holds what
    // shows through each pixel; 1: the photo, straight color and coverage,
    // 2: the live view, over a checkerboard, 3: the live view, over the
    // key color; -1: no cut-out, and the frame's alpha left at 0 for the
    // passes drawn over the world's image to leave their cover in (HDR
    // screen output, `fs_edr`)
    cutout: f32,
    // one step of a color channel of the target (1 / 255 for 8 bits), 0
    // where it has none to hide (`dithered`)
    dither: f32,
    // the part of the photo this frame draws, in fractions of the photo
    // (left, top, width, height; 0, 0, 1, 1 outside a tiled photo): the
    // glow's 512 x 512 texels are the whole photo's, as in one pass
    photo_part: vec4<f32>,
    // the key color of a cut-out live view (FrameParams::cutout_key), linear
    cutout_key: vec4<f32>,
};
@group(0) @binding(2) var<uniform> post: PostParams;
// Blurred glow (512x512, display space), see glow.wgsl.
@group(0) @binding(3) var glow_tex: texture_2d<f32>;
// The bloom levels added up (half resolution, scene units), see bloom.wgsl.
@group(1) @binding(0) var bloom_tex: texture_2d<f32>;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_post(@builtin(vertex_index) vi: u32) -> Out {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: Out;
    o.clip = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, 1.0 - y);
    return o;
}

// Khronos PBR Neutral tone mapper (the one Second Life uses).
fn neutral(color_in: vec3<f32>) -> vec3<f32> {
    let start = 0.8 - 0.04;
    let desat = 0.15;
    let x = min(color_in.r, min(color_in.g, color_in.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var color = color_in - vec3<f32>(offset);
    let peak = max(color.r, max(color.g, color.b));
    if (peak < start) {
        return color;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    color = color * (new_peak / peak);
    let g = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
    return mix(color, vec3<f32>(new_peak), g);
}

// ACES filmic, Stephen Hill's fit (toneMapACES_Hill, tonemapUtilF.glsl,
// from MJP's BakingLab): sRGB to the RRT's space, the RRT and ODT curve,
// and back. WGSL matrices are column-major like GLSL's.
const ACES_INPUT = mat3x3<f32>(
    vec3<f32>(0.59719, 0.07600, 0.02840),
    vec3<f32>(0.35458, 0.90834, 0.13383),
    vec3<f32>(0.04823, 0.01566, 0.83777),
);
const ACES_OUTPUT = mat3x3<f32>(
    vec3<f32>(1.60475, -0.10208, -0.00327),
    vec3<f32>(-0.53108, 1.10813, -0.07276),
    vec3<f32>(-0.07367, -0.00605, 1.07602),
);

fn aces(x: vec3<f32>) -> vec3<f32> {
    let c = ACES_INPUT * x;
    let a = c * (c + 0.0245786) - 0.000090537;
    let b = c * (0.983729 * c + 0.4329510) + 0.238081;
    return clamp(ACES_OUTPUT * (a / b), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Preferences' exposure times the automatic one (final_exposure).
fn exposure() -> f32 {
    return post.exposure * post.auto_exposure;
}

// toneMap (tonemapUtilF.glsl): exposed, tone mapped, mixed back with the
// exposed linear color by RenderTonemapMix, clamped.
fn tonemap(c: vec3<f32>) -> vec3<f32> {
    let e = max(c * exposure(), vec3<f32>(0.0));
    var m: vec3<f32>;
    if (post.tonemapper > 1.5) {
        // classic skies (tonemapUtilF NO_POST): exposure, then clamp
        m = e;
    } else {
        var t: vec3<f32>;
        if (post.tonemapper > 0.5) {
            t = aces(e);
        } else {
            t = neutral(e);
        }
        m = mix(e, t, post.tonemap_mix);
    }
    return clamp(m, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn srgb_to_linear_post(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// legacyGamma (postDeferredTonemap.glsl, postDeferredGammaCorrect.glsl,
// CASF.glsl with LEGACY_GAMMA): 1 - (1 - c)^gamma on the sRGB-encoded
// color, after linear_to_srgb, with the sky's raw gamma. Our pipeline
// stays linear until the output, hence the round trip.
fn legacy_gamma(m: vec3<f32>) -> vec3<f32> {
    if (abs(post.legacy_gamma - 1.0) < 1e-4) {
        return m;
    }
    let c = vec3<f32>(1.0) - clamp(linear_to_srgb(m), vec3<f32>(0.0), vec3<f32>(1.0));
    return srgb_to_linear_post(vec3<f32>(1.0) - pow(c, vec3<f32>(post.legacy_gamma)));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(sqrt(c), vec3<f32>(0.299, 0.587, 0.114));
}

// The part of a scene color the bloom spreads: what goes over the
// threshold once exposed, with a quadratic knee below it (scene units).
fn bloom_extract(c: vec3<f32>) -> vec3<f32> {
    let lit = max(c, vec3<f32>(0.0));
    let b = max(lit.r, max(lit.g, lit.b)) * exposure();
    let knee = max(post.bloom_knee, 1e-4);
    var soft = clamp(b - post.bloom_threshold + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee);
    return lit * (max(soft, b - post.bloom_threshold) / max(b, 1e-5));
}

// The scene color with the bloom: the share `bloom` of the light over the
// threshold leaves the pixel and comes back spread by the levels (brighter
// by bloom.rs GAIN, folded into bloom_norm): bright spots keep their
// shape, gain a soft halo, and nothing far under the threshold moves.
fn scene(uv: vec2<f32>) -> vec3<f32> {
    let px = textureSampleLevel(hdr, hdr_sampler, uv, 0.0);
    let c = px.rgb;
    var lit = c;
    if (post.bloom > 0.0) {
        let spread = textureSampleLevel(bloom_tex, hdr_sampler, uv, 0.0).rgb * post.bloom_norm;
        lit = c + post.bloom * (spread - bloom_extract(c));
    }
    if (post.cutout > 0.5) {
        // drawn over black: premultiplied by the coverage, tone mapped as
        // the surface's own color
        let cover = 1.0 - px.a;
        return select(vec3<f32>(0.0), lit / max(cover, 1e-4), cover > 1.0 / 1024.0);
    }
    return lit;
}

// What a cut-out photo covers at `uv` (0 where nothing is drawn).
fn cutout_cover(uv: vec2<f32>) -> f32 {
    return clamp(1.0 - textureSampleLevel(hdr, hdr_sampler, uv, 0.0).a, 0.0, 1.0);
}

// Tone mapped color, before legacyGamma (CAS input).
fn tap_linear(uv: vec2<f32>) -> vec3<f32> {
    return tonemap(scene(uv));
}

// Final color as LLPipeline::tonemap writes it (legacyGamma included): what
// the glow, FXAA and SMAA work on.
fn tap(uv: vec2<f32>) -> vec3<f32> {
    return legacy_gamma(tap_linear(uv));
}

// FXAA (Lottes, "FXAA 2" PC variant) on tonemapped color.
fn fxaa(uv: vec2<f32>) -> vec3<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(hdr));
    let rgb_m = tap(uv);
    let l_nw = luma(tap(uv + vec2<f32>(-1.0, -1.0) * texel));
    let l_ne = luma(tap(uv + vec2<f32>(1.0, -1.0) * texel));
    let l_sw = luma(tap(uv + vec2<f32>(-1.0, 1.0) * texel));
    let l_se = luma(tap(uv + vec2<f32>(1.0, 1.0) * texel));
    let l_m = luma(rgb_m);
    let l_min = min(l_m, min(min(l_nw, l_ne), min(l_sw, l_se)));
    let l_max = max(l_m, max(max(l_nw, l_ne), max(l_sw, l_se)));
    if (l_max - l_min < max(0.0312, l_max * 0.125)) {
        return rgb_m;
    }
    var dir = vec2<f32>(-((l_nw + l_ne) - (l_sw + l_se)), (l_nw + l_sw) - (l_ne + l_se));
    let reduce = max((l_nw + l_ne + l_sw + l_se) * (0.25 / 8.0), 1.0 / 128.0);
    let rcp_min = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * rcp_min, vec2<f32>(-8.0), vec2<f32>(8.0)) * texel;
    let rgb_a = 0.5 * (tap(uv + dir * (1.0 / 3.0 - 0.5)) + tap(uv + dir * (2.0 / 3.0 - 0.5)));
    let rgb_b = rgb_a * 0.5 + 0.25 * (tap(uv + dir * -0.5) + tap(uv + dir * 0.5));
    let l_b = luma(rgb_b);
    if (l_b < l_min || l_b > l_max) {
        return rgb_a;
    }
    return rgb_b;
}

// AMD FidelityFX CAS, no-scaling path with the diagonals (CASF.glsl, as
// Firestorm's RenderCASSharpness), in display (sRGB) space.
fn cas_tap(uv: vec2<f32>, o: vec2<f32>, texel: vec2<f32>) -> vec3<f32> {
    return linear_to_srgb(tap_linear(uv + o * texel));
}

fn cas(uv: vec2<f32>) -> vec3<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(hdr));
    let a = cas_tap(uv, vec2<f32>(-1.0, -1.0), texel);
    let b = cas_tap(uv, vec2<f32>(0.0, -1.0), texel);
    let c = cas_tap(uv, vec2<f32>(1.0, -1.0), texel);
    let d = cas_tap(uv, vec2<f32>(-1.0, 0.0), texel);
    let e = cas_tap(uv, vec2<f32>(0.0, 0.0), texel);
    let f = cas_tap(uv, vec2<f32>(1.0, 0.0), texel);
    let g = cas_tap(uv, vec2<f32>(-1.0, 1.0), texel);
    let h = cas_tap(uv, vec2<f32>(0.0, 1.0), texel);
    let i = cas_tap(uv, vec2<f32>(1.0, 1.0), texel);
    // soft min / max over the cross, plus the diagonals
    var mn = min(min(min(d, e), min(f, b)), h);
    let mn2 = min(mn, min(min(a, c), min(g, i)));
    mn = mn + mn2;
    var mx = max(max(max(d, e), max(f, b)), h);
    let mx2 = max(mx, max(max(a, c), max(g, i)));
    mx = mx + mx2;
    // smooth minimum distance to the signal limit divided by the maximum
    var amp = clamp(min(mn, vec3<f32>(2.0) - mx) / max(mx, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0));
    amp = sqrt(amp);
    // CasSetup: peak = -1 / lerp(8, 5, sharpness)
    let peak = -1.0 / mix(8.0, 5.0, clamp(post.sharpen, 0.0, 1.0));
    let w = amp * peak;
    let rcp_w = 1.0 / (vec3<f32>(1.0) + 4.0 * w);
    return clamp((b * w + d * w + f * w + h * w + e) * rcp_w, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Interleaved gradient noise (Jimenez 2014), 0 to 1, the same at a pixel on
// every frame.
fn post_noise(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

// `c` (display-encoded) with a noise of one step of the target each way
// added before the target rounds it: a slow gradient, which spans a handful
// of the 8-bit steps over hundreds of pixels (the floor in the shade under
// a parked vehicle, a sky at dusk), then shows as an even grain one step
// deep in place of bands, whose edges crawled as the indirect light under
// them wavered by a fraction of a step (2026-12-03, grid report: "noise"
// in the shade that grew as the camera moved). The noise's spread is a
// triangle (`triangular`; Lottes 2016 "Fix your banding"), so the
// rounding's error neither shifts the mean nor changes with the level: half
// a step at every level, where an even spread leaves none on a level the
// target holds and half a step between two, bands of grain along a
// gradient. Each channel reads the pattern in a frame of its own (`at`, its
// axes swapped, its diagonals), three patterns that owe each other nothing:
// one moved over itself is the same noise with a constant added, which two
// channels would then share. It is still, so a still image stays still. It
// fades within a step of black and of white, which stay exact. The Legacy
// Viewer writes its 8 bits without it and shows the bands.
fn dithered(c: vec3<f32>, at: vec2<f32>) -> vec3<f32> {
    if (post.dither <= 0.0) {
        return c;
    }
    let noise = vec3<f32>(
        triangular(post_noise(at)),
        triangular(post_noise(at.yx)),
        triangular(post_noise(vec2<f32>(at.x + at.y, at.x - at.y))),
    );
    let room = clamp(min(c, vec3<f32>(1.0) - c) / post.dither, vec3<f32>(0.0), vec3<f32>(1.0));
    return clamp(c + noise * post.dither * room, vec3<f32>(0.0), vec3<f32>(1.0));
}

// An even noise `u` (0 to 1) as one from -1 to 1 whose spread is a
// triangle, the sum of two independent even noises' without a second one.
fn triangular(u: f32) -> f32 {
    let r = 2.0 * u - 1.0;
    return sign(r) * (1.0 - sqrt(max(1.0 - abs(r), 0.0)));
}

// glowExtractF.glsl (RenderGlowMinLuminance 9999: only the glow amount
// accumulated in the scene alpha counts) on the gamma-corrected image,
// blended with BT_ADD_WITH_ALPHA: rgb x alpha. LL takes one tap per glow
// texel; four bilinear taps over the footprint keep it from shimmering.
@fragment
fn fs_glow_extract(in: Out) -> @location(0) vec4<f32> {
    // in.uv is a place in the whole photo; one glow texel in the image's uv
    // (texels off the part drawn clamp to its edge: the guard band, cropped)
    let part = post.photo_part;
    let uv = (in.uv - part.xy) / part.zw;
    let foot = vec2<f32>(1.0 / 512.0) / part.zw;
    var acc = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let o = vec2<f32>(f32(i & 1) - 0.5, f32(i >> 1u) - 0.5) * 0.5 * foot;
        let c = textureSampleLevel(hdr, hdr_sampler, uv + o, 0.0);
        let a = clamp(c.a, 0.0, 1.0);
        acc += vec4<f32>(linear_to_srgb(legacy_gamma(tonemap(c.rgb))) * a, a * a);
    }
    return acc * 0.25;
}

fn bloom_box(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    let m = (a + b + c + d) * 0.25;
    // Karis average: each box weighs 1 / (1 + its luma), so that one very
    // bright pixel (a specular on a moving mesh) does not flicker
    let w = 1.0 / (1.0 + dot(m, vec3<f32>(0.2126, 0.7152, 0.0722)) * exposure());
    return vec4<f32>(m * w, w);
}

// First bloom level (half resolution): the light over the threshold,
// downsampled with the 13 taps of bloom.wgsl and the Karis average.
@fragment
fn fs_bloom_prefilter(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(hdr));
    var t: array<vec3<f32>, 13>;
    let offs = array<vec2<f32>, 13>(
        vec2<f32>(-2.0, -2.0), vec2<f32>(0.0, -2.0), vec2<f32>(2.0, -2.0),
        vec2<f32>(-2.0, 0.0), vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0),
        vec2<f32>(-2.0, 2.0), vec2<f32>(0.0, 2.0), vec2<f32>(2.0, 2.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, 1.0),
    );
    for (var i = 0; i < 13; i++) {
        // an infinite pixel held at the largest value of the format, a NaN
        // (also what filtering gives next to an infinite one) as black: the
        // bloom chain would spread either over the whole image (#1380)
        let s = textureSampleLevel(hdr, hdr_sampler, in.uv + offs[i] * texel, 0.0).rgb;
        t[i] = bloom_extract(select(min(s, vec3<f32>(65504.0)), vec3<f32>(0.0), s != s));
    }
    var acc = bloom_box(t[9], t[10], t[11], t[12]) * 0.5;
    acc += bloom_box(t[0], t[1], t[3], t[4]) * 0.125;
    acc += bloom_box(t[1], t[2], t[4], t[5]) * 0.125;
    acc += bloom_box(t[3], t[4], t[6], t[7]) * 0.125;
    acc += bloom_box(t[4], t[5], t[7], t[8]) * 0.125;
    return vec4<f32>(acc.rgb / max(acc.a, 1e-5), 1.0);
}

@fragment
fn fs_post(in: Out) -> @location(0) vec4<f32> {
    var m: vec3<f32>;
    if (post.fxaa > 0.5) {
        m = fxaa(in.uv);
    } else if (post.sharpen > 0.001) {
        // CASF.glsl: sharpening, then linear_to_srgb and legacyGamma
        m = legacy_gamma(srgb_to_linear_post(cas(in.uv)));
    } else {
        m = tap(in.uv);
    }
    if (post.glow > 0.5) {
        // glowcombineF.glsl: added in display space, then clamped by the 8-bit target
        let g = textureSampleLevel(glow_tex, hdr_sampler, post.photo_part.xy + in.uv * post.photo_part.zw, 0.0).rgb;
        m = srgb_to_linear_post(min(linear_to_srgb(m) + g, vec3<f32>(1.0)));
    }
    if (post.debug_glow > 0.5) {
        // red: glow x 10 (0.1 saturates), green: glow x 2, blue: dimmed scene
        let a = textureSampleLevel(hdr, hdr_sampler, in.uv, 0.0).a;
        let l = dot(m, vec3<f32>(0.2126, 0.7152, 0.0722));
        m = vec3<f32>(clamp(a * 10.0, 0.0, 1.0), clamp(a * 2.0, 0.0, 1.0), l * 0.5);
    }
    // (-1: no cover yet, what is drawn over the world's image adds its own)
    var alpha = select(1.0, 0.0, post.cutout < -0.5);
    if (post.cutout > 2.5) {
        // the live view against a key color (a green screen to film
        // against): what is left empty shows that color, flat
        m = mix(post.cutout_key.rgb, m, cutout_cover(in.uv));
    } else if (post.cutout > 1.5) {
        // the live view: what the photo leaves empty shows as a checkerboard
        let cell = vec2<u32>(in.clip.xy / 12.0);
        let light = ((cell.x + cell.y) & 1u) == 0u;
        let checker = select(vec3<f32>(0.16), vec3<f32>(0.32), light);
        m = mix(checker, m, cutout_cover(in.uv));
    } else if (post.cutout > 0.5) {
        alpha = cutout_cover(in.uv);
    }
    // (the debug view is read by its numbers: no noise on it)
    let steps = select(post.dither, 0.0, post.debug_glow > 0.5);
    if (post.output_srgb < 0.5) {
        // target is not an sRGB format: encode manually
        m = linear_to_srgb(m);
        if (steps > 0.0) {
            m = dithered(m, in.clip.xy);
        }
    } else if (steps > 0.0) {
        // (the target encodes: its steps are the encoded color's)
        m = srgb_to_linear_post(dithered(linear_to_srgb(m), in.clip.xy));
    }
    return vec4<f32>(m, alpha);
}

// ---- Aurora's sun and moon shafts (sun_shafts.rs): the sky around the
// light, blurred toward it across the image (Mitchell, GPU Gems 3 ch. 13).
struct ShaftsParams {
    // xy the light's place on the image (uv, may lie off it), z the gain of
    // the composite, w this blur pass's span of the logarithm of the
    // offset's scale
    sun: vec4<f32>,
    // x width / height, y the sky's radius around the light that feeds the
    // shafts (in heights of the image), z the brightest a sky pixel counts
    // (exposed), w the sky's light under which it feeds none (exposed)
    shape: vec4<f32>,
    // x how far the shafts reach from the light (in heights of the image),
    // y the share laid over an object in front of the sky
    reach: vec4<f32>,
};
@group(2) @binding(0) var shafts_depth: texture_depth_2d;
@group(2) @binding(1) var shafts_src: texture_2d<f32>;
@group(2) @binding(2) var<uniform> shafts: ShaftsParams;

// Taps of each blur pass (sun_shafts.rs TAPS).
const SHAFT_TAPS: u32 = 8u;

// The sky near the light, half resolution, exposed: the empty pixels of the
// depth (reverse Z: 0), fading with the distance to the light; whatever
// stands in front of it is black, and cuts the shafts.
@fragment
fn fs_shafts_mask(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(shafts_depth));
    // the darkest of the four full pixels: an edge belongs to what is in
    // front (the depth is not antialiased)
    let p = vec2<i32>(in.uv * size - 0.5);
    let hi = vec2<i32>(size) - 1;
    var d = 0.0;
    for (var i = 0; i < 4; i++) {
        let q = clamp(p + vec2<i32>(i & 1, i >> 1u), vec2<i32>(0), hi);
        d = max(d, textureLoad(shafts_depth, q, 0));
    }
    if (d > 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let sky = min(textureSampleLevel(hdr, hdr_sampler, in.uv, 0.0).rgb * exposure(), vec3<f32>(shafts.shape.z));
    // the glow around the light, not the whole sky: what passes the
    // threshold, in the sky's own colour
    let lit = max(sky.r, max(sky.g, sky.b));
    let c = sky * (max(lit - shafts.shape.w, 0.0) / max(lit, 1e-5));
    let off = (in.uv - shafts.sun.xy) * vec2<f32>(shafts.shape.x, 1.0);
    let near = clamp(1.0 - length(off) / shafts.shape.y, 0.0, 1.0);
    return vec4<f32>(max(c, vec3<f32>(0.0)) * near * near, 1.0);
}

// The mean of SHAFT_TAPS taps from the pixel toward the light, its offset
// from the light scaled evenly in its logarithm over this pass's span (the
// passes together: 512 even steps, no ghost of a bright gap between the
// first pass's taps); nothing off the image (its edge would streak).
@fragment
fn fs_shafts_blur(in: Out) -> @location(0) vec4<f32> {
    let offset = in.uv - shafts.sun.xy;
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < SHAFT_TAPS; i++) {
        let uv = shafts.sun.xy + offset * exp(-shafts.sun.w * f32(i) / f32(SHAFT_TAPS));
        let inside = all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
        let s = textureSampleLevel(shafts_src, hdr_sampler, uv, 0.0).rgb;
        sum += select(vec3<f32>(0.0), s, inside);
    }
    return vec4<f32>(sum / f32(SHAFT_TAPS), 1.0);
}

// The image with the shafts added (back in scene units), its alpha (the
// glow's amount) kept.
@fragment
fn fs_shafts_composite(in: Out) -> @location(0) vec4<f32> {
    let px = textureLoad(hdr, vec2<i32>(in.clip.xy), 0);
    let s = textureSampleLevel(shafts_src, hdr_sampler, in.uv, 0.0).rgb;
    // fading away from the light: no veil over the far side of the image
    let off = (in.uv - shafts.sun.xy) * vec2<f32>(shafts.shape.x, 1.0);
    let near = clamp(1.0 - length(off) / shafts.reach.x, 0.0, 1.0);
    // fainter over what stands in front of the sky (the spill over its edge)
    let dims = vec2<f32>(textureDimensions(shafts_depth));
    let q = clamp(vec2<i32>(in.uv * dims), vec2<i32>(0), vec2<i32>(dims) - 1);
    let over = select(1.0, shafts.reach.y, textureLoad(shafts_depth, q, 0) > 0.0);
    return vec4<f32>(px.rgb + s * (shafts.sun.z * near * near * over / max(exposure(), 1e-6)), px.a);
}

// ---- HDR screen output (edr.rs): the frame, drawn as on a standard screen,
// laid into the window's extended-range image (linear, 1 = the interface's
// white), with the light the tone mapping squeezed under white shown over
// it as far as the screen's headroom goes.
struct EdrParams {
    // the headroom the highlights are mapped into, in whites
    headroom: f32,
    // 1: the light added is filtered over the pixel's four neighbours (the
    // scene image is not anti-aliased before the tone mapping)
    soft: f32,
    // the steps of the frame's 8 bits a pixel may differ from the world's
    // image before its highlight is hidden (edr.rs `kept`)
    ramp: f32,
    // 1: the frame holds encoded colours, decoded here
    encoded: f32,
};
// The frame, and the world's image as the tone mapping and the
// anti-aliasing left it.
@group(3) @binding(0) var edr_frame: texture_2d<f32>;
@group(3) @binding(1) var edr_world: texture_2d<f32>;
@group(3) @binding(2) var<uniform> edr: EdrParams;

// Where the tone mapping's shoulder begins (neutral's `start`).
const EDR_KNEE: f32 = 0.8 - 0.04;

// neutral() with its shoulder ending at `h` instead of at white (edr.rs
// `shoulder`): the same below the knee, the same at a headroom of 1.
fn neutral_edr(color_in: vec3<f32>, h: f32) -> vec3<f32> {
    let desat = 0.15;
    let x = min(color_in.r, min(color_in.g, color_in.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var color = color_in - vec3<f32>(offset);
    let peak = max(color.r, max(color.g, color.b));
    if (peak < EDR_KNEE) {
        return color;
    }
    let d = h - EDR_KNEE;
    let new_peak = h - d * d / (peak + d - EDR_KNEE);
    color = color * (new_peak / peak);
    let g = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
    return mix(color, vec3<f32>(new_peak), g);
}

// A tone mapped color (0 to 1) whose shoulder is stretched to end at `h`
// (edr.rs `stretch`): for ACES, which has no headroom of its own. Its hue
// is kept: the channels follow the peak.
fn stretch_edr(t: vec3<f32>, h: f32) -> vec3<f32> {
    let peak = max(t.r, max(t.g, t.b));
    if (peak <= EDR_KNEE) {
        return t;
    }
    let over = peak - EDR_KNEE;
    let light = over / max(1.0 - over / (1.0 - EDR_KNEE), 1e-4);
    let new_peak = EDR_KNEE + light / (1.0 + light / (h - EDR_KNEE));
    return t * (new_peak / peak);
}

// tonemap() into the headroom `h`: the same mix with the exposed linear
// color, held at the headroom as tonemap() holds it at white.
fn tonemap_edr(c: vec3<f32>, h: f32) -> vec3<f32> {
    let e = max(c * exposure(), vec3<f32>(0.0));
    var t: vec3<f32>;
    if (post.tonemapper > 0.5) {
        t = stretch_edr(aces(e), h);
    } else {
        t = neutral_edr(e, h);
    }
    return clamp(mix(e, t, post.tonemap_mix), vec3<f32>(0.0), vec3<f32>(h));
}

// The light the screen can show at `uv` over what the frame holds there
// (linear): the scene's color through the longer shoulder, less the same
// through tonemap(); the glow added to both as fs_post adds it, what it
// pushes past white kept instead of cut.
fn edr_over(uv: vec2<f32>) -> vec3<f32> {
    let c = scene(uv);
    var sdr = tonemap(c);
    var hdr = tonemap_edr(c, edr.headroom);
    if (post.glow > 0.5) {
        let g = textureSampleLevel(glow_tex, hdr_sampler, post.photo_part.xy + uv * post.photo_part.zw, 0.0).rgb;
        sdr = srgb_to_linear_post(min(linear_to_srgb(sdr) + g, vec3<f32>(1.0)));
        hdr = min(srgb_to_linear_post(linear_to_srgb(hdr) + g), vec3<f32>(edr.headroom));
    }
    let over = max(hdr - sdr, vec3<f32>(0.0));
    // (a pixel that is not a number adds nothing: the frame's 8 bits hold
    // none, this image's floats would)
    return select(over, vec3<f32>(0.0), over != over);
}

// The frame's color at a pixel, linear.
fn edr_shown(shown: vec3<f32>) -> vec3<f32> {
    if (edr.encoded > 0.5) {
        return srgb_to_linear_post(shown);
    }
    return shown;
}

// The frame as it is: no light to add (no headroom now, or a frame whose
// world image is not the tone mapping's own).
@fragment
fn fs_edr_plain(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(edr_shown(textureLoad(edr_frame, vec2<i32>(in.clip.xy), 0).rgb), 1.0);
}

// The frame, and over each pixel that still holds the world's image the
// light the screen can show above it.
@fragment
fn fs_edr(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let frame = textureLoad(edr_frame, px, 0);
    let shown = frame.rgb;
    let d = abs(shown - textureLoad(edr_world, px, 0).rgb);
    // whatever was drawn over the world's image hides the highlight under
    // it: a window, a name tag, an outline, a HUD attachment. Two signs of
    // it, the stronger one taken: the frame's alpha, 0 where the tone
    // mapping drew (`PostParams::cutout` -1) and the cover of what was
    // blended over it since (the selection's marks, the interface, the
    // HUDs), which hides a highlight under a pixel of its own colour too;
    // and the colour's change, for a pass that leaves no cover (a
    // developer's view)
    let same = 1.0 - clamp(max(d.r, max(d.g, d.b)) * 255.0 / edr.ramp, 0.0, 1.0);
    let keep = min(1.0 - frame.a, same);
    var over = vec3<f32>(0.0);
    if (keep > 0.0) {
        over = edr_over(in.uv);
        if (edr.soft > 0.5) {
            let texel = 1.0 / vec2<f32>(textureDimensions(hdr));
            over = 0.5 * over + 0.125 * (
                edr_over(in.uv + vec2<f32>(texel.x, 0.0)) + edr_over(in.uv - vec2<f32>(texel.x, 0.0))
                + edr_over(in.uv + vec2<f32>(0.0, texel.y)) + edr_over(in.uv - vec2<f32>(0.0, texel.y)));
        }
    }
    return vec4<f32>(edr_shown(shown) + over * keep, 1.0);
}
