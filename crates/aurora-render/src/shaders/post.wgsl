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

// Default portable precision; `renderer.rs::f16_shader_source` switches these
// aliases to native `f16` (with `enable f16;`) when `SHADER_F16` is enabled.
// Tonemapping, sRGB curves, bloom extraction and dithering remain `f32`.
alias h1 = f32;
alias h2 = vec2<f32>;
alias h3 = vec3<f32>;
alias h4 = vec4<f32>;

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
    // key color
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
    // the wave in the air around who a gift reaches (gift_light.rs `ripple`):
    // its middle (uv), how far it is and how wide (heights of the image)
    ripple: vec4<f32>,
    // how much it bends the view (heights; 0: no wave), the image's width
    // over its height, seconds since it left, what is left of it (0 to 1)
    ripple_look: vec4<f32>,
    // x: the pixels between the sharpening's taps, 1, or as many as a photo
    // is drawn times its size before it is reduced (FrameParams::photo_reduced)
    sharpen_step: vec4<f32>,
    // the local exposure (`local_gain`): x 1 while on, y its strength, z the
    // strength of what it gives the shadows back
    local_exposure: vec4<f32>,
};
@group(0) @binding(2) var<uniform> post: PostParams;
// Blurred glow (512x512, display space), see glow.wgsl.
@group(0) @binding(3) var glow_tex: texture_2d<f32>;
// The bloom levels added up (half resolution, scene units), see bloom.wgsl.
@group(1) @binding(0) var bloom_tex: texture_2d<f32>;
// The local exposure's grid (sum, count) and its wide blur (the tiles' level,
// the frame's, the stops the exposure took, the level of white), see
// local_exposure.wgsl.
@group(1) @binding(1) var le_grid: texture_3d<f32>;
@group(1) @binding(2) var le_wide: texture_2d<f32>;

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
// color, after linear_to_srgb, with the sky's raw gamma.
fn legacy_gamma_srgb(srgb: vec3<f32>) -> vec3<f32> {
    if (abs(post.legacy_gamma - 1.0) < 1e-4) {
        return srgb;
    }
    let c = vec3<f32>(1.0) - clamp(srgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec3<f32>(1.0) - pow(c, vec3<f32>(post.legacy_gamma));
}

fn legacy_gamma(m: vec3<f32>) -> vec3<f32> {
    if (abs(post.legacy_gamma - 1.0) < 1e-4) {
        return m;
    }
    return srgb_to_linear_post(legacy_gamma_srgb(linear_to_srgb(m)));
}

fn luma(c: h3) -> h1 {
    return dot(sqrt(max(c, h3(0.0))), h3(0.299, 0.587, 0.114));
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

// The range of brightness of the grid (log2), as local_exposure.wgsl's.
const LE_LOW: f32 = -10.0;
const LE_HIGH: f32 = 6.0;
// How much of a part's own level counts, against that of what is around it.
const LE_NEAR: f32 = 0.4;
// The stops under and over the frame's level left as they are, and how much
// of the rest is lifted and cut, a stop at most.
const LE_SHADOW_BAND: f32 = 1.5;
const LE_SHADOW: f32 = 0.45;
const LE_BRIGHT_BAND: f32 = 1.5;
const LE_BRIGHT: f32 = 0.4;
const LE_MOST: f32 = 1.0;

// What the local exposure multiplies the scene color `c` at `uv` by.
// Aurora's own (local_exposure.rs). The lift stays under what the automatic
// exposure took from the view (`w.b`): a dim room seen alone, at its highest
// exposure already, is not lifted, and its walls keep one brightness as a
// bright doorway comes into view.
fn local_gain(uv: vec2<f32>, c: vec3<f32>) -> f32 {
    if (post.local_exposure.x < 0.5) {
        return 1.0;
    }
    let whole = post.photo_part.xy + uv * post.photo_part.zw;
    let w = textureSampleLevel(le_wide, hdr_sampler, whole, 0.0);
    let l = clamp(log2(max(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-9)), LE_LOW, w.a);
    let g = textureSampleLevel(le_grid, hdr_sampler, vec3<f32>(whole, (l - LE_LOW) / (LE_HIGH - LE_LOW)), 0.0);
    let near = select(w.r, g.r / max(g.g, 1e-6), g.g > 1e-3);
    let d = mix(w.r, near, LE_NEAR) - w.g;
    let lift = min(LE_SHADOW * max(-d - LE_SHADOW_BAND, 0.0), w.b) * post.local_exposure.z;
    let cut = LE_BRIGHT * max(d - LE_BRIGHT_BAND, 0.0);
    return exp2(clamp((lift - cut) * post.local_exposure.y, -LE_MOST, LE_MOST));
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
        let leaves = bloom_extract(c);
        lit = c + post.bloom * (spread - leaves);
        // (the bloom that comes back is the bright parts', at their level)
        lit += (local_gain(uv, c) - 1.0) * (c - post.bloom * leaves);
    } else {
        lit = c * local_gain(uv, c);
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
    let rgb_m = h3(tap(uv));
    let l_nw = luma(h3(tap(uv + vec2<f32>(-1.0, -1.0) * texel)));
    let l_ne = luma(h3(tap(uv + vec2<f32>(1.0, -1.0) * texel)));
    let l_sw = luma(h3(tap(uv + vec2<f32>(-1.0, 1.0) * texel)));
    let l_se = luma(h3(tap(uv + vec2<f32>(1.0, 1.0) * texel)));
    let l_m = luma(rgb_m);
    let l_min = min(l_m, min(min(l_nw, l_ne), min(l_sw, l_se)));
    let l_max = max(l_m, max(max(l_nw, l_ne), max(l_sw, l_se)));
    if (l_max - l_min < max(h1(0.0312), l_max * h1(0.125))) {
        return vec3<f32>(rgb_m);
    }
    var dir = vec2<f32>(-f32((l_nw + l_ne) - (l_sw + l_se)), f32((l_nw + l_sw) - (l_ne + l_se)));
    let reduce = max(f32(l_nw + l_ne + l_sw + l_se) * (0.25 / 8.0), 1.0 / 128.0);
    let rcp_min = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * rcp_min, vec2<f32>(-8.0), vec2<f32>(8.0)) * texel;
    let rgb_a = h1(0.5) * (h3(tap(uv + dir * (1.0 / 3.0 - 0.5))) + h3(tap(uv + dir * (2.0 / 3.0 - 0.5))));
    let rgb_b = rgb_a * h1(0.5) + h1(0.25) * (h3(tap(uv + dir * -0.5)) + h3(tap(uv + dir * 0.5)));
    let l_b = luma(rgb_b);
    if (l_b < l_min || l_b > l_max) {
        return vec3<f32>(rgb_a);
    }
    return vec3<f32>(rgb_b);
}

// AMD FidelityFX CAS, no-scaling path with the diagonals (CASF.glsl, as
// Firestorm's RenderCASSharpness), in display (sRGB) space.
fn cas_tap(uv: vec2<f32>, o: vec2<f32>, texel: vec2<f32>) -> h3 {
    return h3(linear_to_srgb(tap_linear(uv + o * texel)));
}

// A photo drawn at twice its size is reduced afterwards, each of its pixels
// the mean of four: the taps are then two pixels apart, on the neighbours of
// the reduced photo. The mean of what this gives is the sharpening of the
// mean. One pixel apart, it sharpened what the reduction then averaged away,
// and the photo came out softer than its viewfinder.
fn cas(uv: vec2<f32>) -> vec3<f32> {
    let texel = max(post.sharpen_step.x, 1.0) / vec2<f32>(textureDimensions(hdr));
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
    var amp = clamp(min(mn, h3(2.0) - mx) / max(mx, h3(1e-4)), h3(0.0), h3(1.0));
    amp = sqrt(amp);
    // CasSetup: peak = -1 / lerp(8, 5, sharpness)
    let peak = h1(-1.0 / mix(8.0, 5.0, clamp(post.sharpen, 0.0, 1.0)));
    let w = amp * peak;
    let rcp_w = h1(1.0) / (h3(1.0) + h1(4.0) * w);
    return vec3<f32>(clamp((b * w + d * w + f * w + h * w + e) * rcp_w, h3(0.0), h3(1.0)));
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
    var acc = h4(0.0);
    for (var i = 0; i < 4; i++) {
        let o = vec2<f32>(f32(i & 1) - 0.5, f32(i >> 1u) - 0.5) * 0.5 * foot;
        let c = textureSampleLevel(hdr, hdr_sampler, uv + o, 0.0);
        let a = h1(clamp(c.a, 0.0, 1.0));
        acc += h4(h3(legacy_gamma_srgb(linear_to_srgb(tonemap(c.rgb)))) * a, a * a);
    }
    return vec4<f32>(acc * h1(0.25));
}

fn bloom_box(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    let m = (a + b + c + d) * 0.25;
    // Karis average: each box weighs 1 / (1 + its luma), so that one very
    // bright pixel (a specular on a moving mesh) does not flicker
    let w = 1.0 / (1.0 + dot(m, vec3<f32>(0.2126, 0.7152, 0.0722)) * exposure());
    return vec4<f32>(m * w, w);
}

fn bloom_tap(uv: vec2<f32>, o: vec2<f32>, texel: vec2<f32>) -> vec3<f32> {
    // an infinite pixel held at the largest value of the format, a NaN
    // (also what filtering gives next to an infinite one) as black: the
    // bloom chain would spread either over the whole image (#1380)
    let s = textureSampleLevel(hdr, hdr_sampler, uv + o * texel, 0.0).rgb;
    return bloom_extract(select(min(s, vec3<f32>(65504.0)), vec3<f32>(0.0), s != s));
}

// First bloom level (half resolution): the light over the threshold,
// downsampled with the 13 taps of bloom.wgsl and the Karis average.
// Written as plain locals (matching bloom.wgsl): dynamically indexing a
// 13-element var array spills to thread-private memory on Apple GPUs.
@fragment
fn fs_bloom_prefilter(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(hdr));
    let t0 = bloom_tap(in.uv, vec2<f32>(-2.0, -2.0), texel);
    let t1 = bloom_tap(in.uv, vec2<f32>(0.0, -2.0), texel);
    let t2 = bloom_tap(in.uv, vec2<f32>(2.0, -2.0), texel);
    let t3 = bloom_tap(in.uv, vec2<f32>(-2.0, 0.0), texel);
    let t4 = bloom_tap(in.uv, vec2<f32>(0.0, 0.0), texel);
    let t5 = bloom_tap(in.uv, vec2<f32>(2.0, 0.0), texel);
    let t6 = bloom_tap(in.uv, vec2<f32>(-2.0, 2.0), texel);
    let t7 = bloom_tap(in.uv, vec2<f32>(0.0, 2.0), texel);
    let t8 = bloom_tap(in.uv, vec2<f32>(2.0, 2.0), texel);
    let t9 = bloom_tap(in.uv, vec2<f32>(-1.0, -1.0), texel);
    let t10 = bloom_tap(in.uv, vec2<f32>(1.0, -1.0), texel);
    let t11 = bloom_tap(in.uv, vec2<f32>(-1.0, 1.0), texel);
    let t12 = bloom_tap(in.uv, vec2<f32>(1.0, 1.0), texel);
    var acc = bloom_box(t9, t10, t11, t12) * 0.5;
    acc += bloom_box(t0, t1, t3, t4) * 0.125;
    acc += bloom_box(t1, t2, t4, t5) * 0.125;
    acc += bloom_box(t3, t4, t6, t7) * 0.125;
    acc += bloom_box(t4, t5, t7, t8) * 0.125;
    return vec4<f32>(acc.rgb / max(acc.a, 1e-5), 1.0);
}

// Where the view is read for the place `uv`, and how much of the wave's
// crest is there: a soft swell of the air, uneven all around, that leaves a
// little haze behind it.
fn rippled(uv: vec2<f32>) -> vec3<f32> {
    let look = post.ripple_look;
    if (look.x <= 0.0) {
        return vec3<f32>(uv, 0.0);
    }
    let from_middle = (uv - post.ripple.xy) * vec2<f32>(look.y, 1.0);
    let far = max(length(from_middle), 1e-4);
    let way = from_middle / far;
    let uneven = sin(way.x * 3.1 + way.y * 2.3 + look.z * 1.9) * 0.55
        + sin(way.x * 5.7 - way.y * 4.9 - look.z * 2.7 + 1.0) * 0.3;
    let wide = post.ripple.w;
    let x = (far - post.ripple.z - uneven * wide * 0.45) / wide;
    let crest = exp(-x * x);
    // the haze: the air it went through, still moving
    let inside = (1.0 - smoothstep(-1.6, 0.2, x)) * 0.16;
    let q = from_middle * (2.6 / wide);
    let haze = vec2<f32>(sin(q.y * 2.1 + look.z * 5.0 + sin(q.x * 1.3)), cos(q.x * 1.9 - look.z * 4.3 + sin(q.y * 1.6)));
    let bend = (way * (x * crest * 2.3 * (0.8 + 0.3 * uneven)) + haze * inside) * look.x;
    return vec3<f32>(clamp(uv - bend / vec2<f32>(look.y, 1.0), vec2<f32>(0.0), vec2<f32>(1.0)), crest * look.w);
}

@fragment
fn fs_post(screen: Out) -> @location(0) vec4<f32> {
    var in = screen;
    let wave = rippled(in.uv);
    in.uv = wave.xy;
    // Track whether `m` is currently display-encoded (sRGB) or linear so that
    // CAS, legacy_gamma, glow combine, and dithering share one sRGB stage
    // without redundant srgb <-> linear pow() round trips at full output res.
    var m: vec3<f32>;
    var in_srgb = false;
    if (post.fxaa > 0.5) {
        m = fxaa(in.uv);
    } else if (post.sharpen > 0.001) {
        // CASF.glsl: sharpening, then linear_to_srgb and legacyGamma
        m = legacy_gamma_srgb(cas(in.uv));
        in_srgb = true;
    } else {
        m = tap_linear(in.uv);
        if (abs(post.legacy_gamma - 1.0) >= 1e-4) {
            m = legacy_gamma_srgb(linear_to_srgb(m));
            in_srgb = true;
        }
    }
    if (post.glow > 0.5) {
        // glowcombineF.glsl: added in display space, then clamped by the 8-bit target
        if (!in_srgb) {
            m = linear_to_srgb(m);
            in_srgb = true;
        }
        let g = textureSampleLevel(glow_tex, hdr_sampler, post.photo_part.xy + in.uv * post.photo_part.zw, 0.0).rgb;
        m = min(m + g, vec3<f32>(1.0));
    }
    if (wave.z != 0.0 || post.debug_glow > 0.5 || post.cutout > 0.5) {
        if (in_srgb) {
            m = srgb_to_linear_post(m);
            in_srgb = false;
        }
        m += (vec3<f32>(1.0) - m) * m * wave.z * 0.16;
        if (post.debug_glow > 0.5) {
            // red: glow x 10 (0.1 saturates), green: glow x 2, blue: dimmed scene
            let a = textureSampleLevel(hdr, hdr_sampler, in.uv, 0.0).a;
            let l = dot(m, vec3<f32>(0.2126, 0.7152, 0.0722));
            m = vec3<f32>(clamp(a * 10.0, 0.0, 1.0), clamp(a * 2.0, 0.0, 1.0), l * 0.5);
        }
    }
    var alpha = 1.0;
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
    if (steps > 0.0) {
        if (!in_srgb) {
            m = linear_to_srgb(m);
            in_srgb = true;
        }
        m = dithered(m, in.clip.xy);
    }
    if (post.output_srgb < 0.5) {
        // target is not an sRGB format: encode manually
        if (!in_srgb) {
            m = linear_to_srgb(m);
        }
    } else if (in_srgb) {
        // target encodes in hardware: convert back to linear once
        m = srgb_to_linear_post(m);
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
    var sum = h3(0.0);
    for (var i = 0u; i < SHAFT_TAPS; i++) {
        let uv = shafts.sun.xy + offset * exp(-shafts.sun.w * f32(i) / f32(SHAFT_TAPS));
        let inside = all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
        let s = h3(textureSampleLevel(shafts_src, hdr_sampler, uv, 0.0).rgb);
        sum += select(h3(0.0), s, inside);
    }
    return vec4<f32>(vec3<f32>(sum / h1(f32(SHAFT_TAPS))), 1.0);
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
