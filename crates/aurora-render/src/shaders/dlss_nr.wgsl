// SPDX-License-Identifier: GPL-3.0-only
//
// Original copyright notices of the shader code this file ports or adapts:
//   OptiScaler / OptiScaler_DLSSNR (shaders/dlssnr/dlssnr.hlsl: SoftKnee
//   proxy encoding and HDR neural resolve passes)
//     Copyright (C) OptiScaler / OptiScaler_DLSSNR contributors
//     (Dagherbou, wilsjo2, et al.) - GPL-3.0
//     https://github.com/optiscaler/OptiScaler
//     https://github.com/Dagherbou/OptiScaler_DLSSNR
//     https://github.com/wilsjo2/OptiScaler-DLSSNR-PreSR-Multipass
//   RenoDX (tone-map upgrade, OkLab hue preservation, and gamut clamping)
//     https://github.com/clshortfuse/renodx
//     Copyright (c) 2025 Carlos Lopez Jr.
//
//     Permission is hereby granted, free of charge, to any person obtaining a
//     copy of this software and associated documentation files (the
//     "Software"), to deal in the Software without restriction, including
//     without limitation the rights to use, copy, modify, merge, publish,
//     distribute, sublicense, and/or sell copies of the Software, and to
//     permit persons to whom the Software is furnished to do so, subject to
//     the following conditions:
//
//     The above copyright notice and this permission notice shall be included
//     in all copies or substantial portions of the Software.
//
//     THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
//     OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//     MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
//     IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
//     CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
//     TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
//     SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
// Ported to WGSL and adapted for Aurora Viewer by Polyhistor Serpente (2026);
// original porting and Aurora integration changes licensed under
// GPL-3.0-or-later. Combined shader distributed under GPL-3.0.
// See NOTICE.md.
//
// DLSS 5 Neural Rendering encode/resolve compute passes for Aurora Viewer.

struct Params {
    width: u32,
    height: u32,
    use_exposure: u32,
    _pad: u32,
    white_point: f32,
    trim: f32,
    transfer_strength: f32,
    colour_strength: f32,
    max_ratio: f32,
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
};

@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var model_tex: texture_2d<f32>;
@group(0) @binding(3) var keep_tex: texture_2d<f32>;
@group(0) @binding(4) var exp_tex: texture_2d<f32>;
@group(0) @binding(5) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var keep_out: texture_storage_2d<rgba16float, write>;

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const RATIO_FLOOR: f32 = 0.01;
const FINITE_MAX: f32 = 3.4e38;

fn is_finite_f32(v: f32) -> bool {
    return (v == v) && (abs(v) < FINITE_MAX);
}

fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    return select(fallback, v, is_finite_f32(v));
}

fn sanitize_vec3(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        sanitize_f32(v.x, fallback.x),
        sanitize_f32(v.y, fallback.y),
        sanitize_f32(v.z, fallback.z),
    );
}

fn safe_div(num: f32, den: f32, fallback: f32) -> f32 {
    return select(fallback, num / den, abs(den) > 1e-8);
}

fn mul_rows(r0: vec3<f32>, r1: vec3<f32>, r2: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(r0, v), dot(r1, v), dot(r2, v));
}

fn linear_to_srgb(v: vec3<f32>) -> vec3<f32> {
    let c = saturate(v);
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    let lo = c * 12.92;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(v: vec3<f32>) -> vec3<f32> {
    let c = saturate(v);
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    let lo = c / 12.92;
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn resolve_white_point() -> f32 {
    if (u.use_exposure != 0u) {
        let e = textureLoad(exp_tex, vec2<i32>(0, 0), 0).r;
        if (is_finite_f32(e) && e > 1e-6 && e < 1e6) {
            return clamp((1.0 / e) * u.trim, 0.01, 4096.0);
        }
    }
    return clamp(u.white_point, 0.01, 4096.0);
}

fn soft_knee(display_in: vec3<f32>) -> vec3<f32> {
    var d = display_in;
    let luma = dot(d, LUMA);
    if (luma > 0.75) {
        let rolled = 0.75 + 0.25 * (1.0 - exp(-(luma - 0.75) / 0.25));
        d *= rolled / luma;
    }
    let peak = max(d.r, max(d.g, d.b));
    if (peak > 1.0) {
        d /= peak;
    }
    return d;
}

fn lms_to_bt709(c: vec3<f32>) -> vec3<f32> {
    return mul_rows(
        vec3<f32>( 5.62059812, -4.57145756,  0.15577924),
        vec3<f32>(-1.15555585,  2.25800438, -0.15415806),
        vec3<f32>( 0.03059913, -0.19018011,  1.06820532),
        c,
    );
}

fn bt709_to_lms(c: vec3<f32>) -> vec3<f32> {
    return mul_rows(
        vec3<f32>(0.30569589, 0.62271286, 0.04528636),
        vec3<f32>(0.15776262, 0.76968599, 0.08807030),
        vec3<f32>(0.01933082, 0.11919478, 0.95053215),
        c,
    );
}

fn d65_neutral_bt709(adaptive_lms: vec3<f32>, luma: f32) -> vec3<f32> {
    let d65 = lms_to_bt709(max(adaptive_lms, vec3<f32>(1e-8)));
    let d65_y = max(dot(d65, LUMA), 1e-8);
    return d65 * (luma / d65_y);
}

fn clamp_gamut(color_in: vec3<f32>) -> vec3<f32> {
    let color = sanitize_vec3(color_in, vec3<f32>(0.0));
    let y = dot(color, LUMA);
    if (!(y > 1e-8)) {
        return max(color, vec3<f32>(0.0));
    }
    let adaptive = bt709_to_lms(vec3<f32>(0.18));
    let neutral = d65_neutral_bt709(adaptive, y);
    var scale = 1.0;
    if (color.r < 0.0 && neutral.r > color.r) {
        scale = min(scale, safe_div(neutral.r, neutral.r - color.r, 1.0));
    }
    if (color.g < 0.0 && neutral.g > color.g) {
        scale = min(scale, safe_div(neutral.g, neutral.g - color.g, 1.0));
    }
    if (color.b < 0.0 && neutral.b > color.b) {
        scale = min(scale, safe_div(neutral.b, neutral.b - color.b, 1.0));
    }
    scale = saturate(sanitize_f32(scale, 1.0));
    if (scale >= 1.0) {
        return color;
    }
    return sanitize_vec3(neutral + (color - neutral) * scale, max(neutral, vec3<f32>(0.0)));
}

fn cbrt_signed(v: vec3<f32>) -> vec3<f32> {
    return sign(v) * pow(abs(v), vec3<f32>(1.0 / 3.0));
}

fn to_oklab(c: vec3<f32>) -> vec3<f32> {
    let lms = mul_rows(
        vec3<f32>(0.4122214708, 0.5363325363, 0.0514459929),
        vec3<f32>(0.2119034982, 0.6806995451, 0.1073969566),
        vec3<f32>(0.0883024619, 0.2817188376, 0.6299787005),
        c,
    );
    return mul_rows(
        vec3<f32>(0.2104542553,  0.7936177850, -0.0040720468),
        vec3<f32>(1.9779984951, -2.4285922050,  0.4505937099),
        vec3<f32>(0.0259040371,  0.7827717662, -0.8086757660),
        cbrt_signed(lms),
    );
}

fn from_oklab(lab: vec3<f32>) -> vec3<f32> {
    let lms = mul_rows(
        vec3<f32>(1.0,  0.3963377774,  0.2158037573),
        vec3<f32>(1.0, -0.1055613458, -0.0638541728),
        vec3<f32>(1.0, -0.0894841775, -1.2914855480),
        lab,
    );
    return mul_rows(
        vec3<f32>( 4.0767416621, -3.3077115913,  0.2309699292),
        vec3<f32>(-1.2684380046,  2.6097574011, -0.3413193965),
        vec3<f32>(-0.0041960863, -0.7034186147,  1.7076147010),
        lms * lms * lms,
    );
}

fn hue_oklab(incorrect: vec3<f32>, correct: vec3<f32>) -> vec3<f32> {
    var inc_lab = to_oklab(incorrect);
    let cor_lab = to_oklab(correct);
    let inc_chroma = length(inc_lab.yz);
    let cor_chroma = length(cor_lab.yz);
    let dir = select(vec2<f32>(0.0), cor_lab.yz / cor_chroma, cor_chroma > 1e-5);
    inc_lab = vec3<f32>(inc_lab.x, dir * inc_chroma);
    return clamp_gamut(from_oklab(inc_lab));
}

@compute @workgroup_size(8, 8, 1)
fn cs_encode(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= u.width || id.y >= u.height) {
        return;
    }
    let p = vec2<i32>(id.xy);
    let src = textureLoad(src_tex, p, 0);
    let frame = max(sanitize_vec3(src.rgb, vec3<f32>(0.0)), vec3<f32>(0.0));
    textureStore(keep_out, p, vec4<f32>(frame, src.a));

    let wp = resolve_white_point();
    let display = soft_knee(frame / wp);
    textureStore(out_tex, p, vec4<f32>(linear_to_srgb(display), 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= u.width || id.y >= u.height) {
        return;
    }
    let p = vec2<i32>(id.xy);
    let proxy = srgb_to_linear(textureLoad(src_tex, p, 0).rgb);
    let model = srgb_to_linear(textureLoad(model_tex, p, 0).rgb);
    let orig_sample = textureLoad(keep_tex, p, 0);

    let wp = resolve_white_point();
    let original = orig_sample.rgb / wp;
    let orig_luma = dot(original, LUMA);
    let proxy_luma = dot(proxy, LUMA);
    let model_luma = dot(model, LUMA);

    var upgraded = original;
    if (model_luma > 1e-5) {
        var ratio: f32;
        if (orig_luma < proxy_luma) {
            ratio = orig_luma / max(proxy_luma, 1e-6);
        } else {
            ratio = (model_luma + max(0.0, orig_luma - proxy_luma)) / model_luma;
        }
        upgraded = mix(original, hue_oklab(model * ratio, model), saturate(u.transfer_strength));
    }

    let up_luma = dot(upgraded, LUMA);
    let luma_ratio = (up_luma + RATIO_FLOOR) / (orig_luma + RATIO_FLOOR);
    let amplified = pow(max(luma_ratio, 1e-6), 1.0 + max(u.transfer_strength - 1.0, 0.0));
    let guard = max(u.max_ratio, 1.0);
    let bounded_ratio = min(amplified, guard);
    upgraded *= bounded_ratio / max(luma_ratio, 1e-6);

    var result = mix(original * bounded_ratio, upgraded, min(u.colour_strength, 1.0));
    if (u.colour_strength > 1.0) {
        let lab = to_oklab(max(result, vec3<f32>(0.0)));
        result = clamp_gamut(from_oklab(vec3<f32>(lab.x, lab.yz * u.colour_strength)));
    }

    let res_luma = dot(max(result, vec3<f32>(0.0)), LUMA);
    let max_luma = orig_luma * guard;
    if (res_luma > max_luma && res_luma > 1e-6) {
        result *= max_luma / res_luma;
    }

    result = max(sanitize_vec3(result * wp, orig_sample.rgb), vec3<f32>(0.0));
    textureStore(out_tex, p, vec4<f32>(result, orig_sample.a));
}