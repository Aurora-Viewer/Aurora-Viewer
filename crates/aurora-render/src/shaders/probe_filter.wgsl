// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/interface/radianceGenF.glsl
//     Copyright (C) 2022, Linden Research, Inc.
//     Copyright (c) 2018 Sascha Willems
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class2/interface/irradianceGenF.glsl,
//   llrender/llcubemaparray.cpp, llrender/llcubemaparray.h,
//   newview/llreflectionmapmanager.cpp, newview/llreflectionmapmanager.h,
//   newview/app_settings/shaders/class1/interface/reflectionmipF.glsl
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   ibl_filtering.frag of the Khronos glTF Sample Viewer, as
//   irradianceGenF.glsl derives from it
//     by The Khronos Group
//     Apache-2.0
//   Hammersley Points on the Hemisphere
//     by Holger Dammertz
//     CC BY 3.0
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Parts of this shader are taken, through Firestorm's shaders, from Sascha
// Willems' Vulkan glTF reference implementation
// (https://github.com/SaschaWillems/Vulkan-glTF-PBR), MIT License:
//
// Copyright (c) 2018 Sascha Willems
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

// Reflection probe filtering, ported from the Second Life / Firestorm viewer
// sources (LGPL 2.1, Copyright (C) 2022-2024 Linden Research, Inc. and the
// Firestorm project): interface/reflectionmipF.glsl (mip chain of the
// captured cube) and interface/radianceGenF.glsl (GGX prefiltered radiance,
// parts (c) 2018 Sascha Willems, MIT licence).
//
// Faces follow the Vulkan cube map convention (+X, -X, +Y, -Y, +Z, -Z, texel
// row 0 at the top), the world being z-up.
//
// Compute: one dispatch writes the six faces of one mip (layer = face), a
// texel per invocation, sampled at its center. The whole filtering of a probe
// uses a separate pass per dependent mip, then shares one pass for the
// independent radiance and irradiance outputs.

@group(0) @binding(0) var src_faces: texture_2d_array<f32>;
@group(0) @binding(1) var src_cube: texture_cube<f32>;
@group(0) @binding(2) var lin: sampler;
@group(0) @binding(3) var dst: texture_storage_2d_array<rgba16float, write>;

/// World direction of a texel of cube face `face` (Vulkan face selection).
fn face_dir(face: u32, uv: vec2<f32>) -> vec3<f32> {
    let sc = uv.x * 2.0 - 1.0;
    let tc = uv.y * 2.0 - 1.0;
    switch face {
        case 0u: { return normalize(vec3<f32>(1.0, -tc, -sc)); }
        case 1u: { return normalize(vec3<f32>(-1.0, -tc, sc)); }
        case 2u: { return normalize(vec3<f32>(sc, 1.0, tc)); }
        case 3u: { return normalize(vec3<f32>(sc, -1.0, -tc)); }
        case 4u: { return normalize(vec3<f32>(sc, -tc, 1.0)); }
        default: { return normalize(vec3<f32>(-sc, -tc, -1.0)); }
    }
}

// reflectionmipF.glsl: each mip is the bilinear downsample of the previous
// one (the source view holds that single mip, all six faces).
fn mip_texel(face: u32, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(src_faces, lin, uv, i32(face), 0.0);
}

// The Legacy Viewer keeps every stage of its probes (the capture, each mip,
// the filtered radiance and irradiance) in GL_R11F_G11F_B10F
// (LLReflectionMapManager, LLCubeMapArray), and the GPU truncates what is
// written there: 6 bits of mantissa for red and green, 5 for blue. Each
// write loses about half a step, twice as much in blue, so its probes come
// out a few percent darker and yellower than the light they hold
// (an RTX 4090 truncates every write, Vulkan and DX12 alike). With
// LEGACY_FORMAT (skies with a probe ambiance, which take their ambient from
// the probes) the filtering stores its values the same way.
override LEGACY_FORMAT: bool = false;
// Without "HDR and Emissive" (RenderHDREnabled off) the same stages are
// GL_RGB8 (LLReflectionMapManager::update, LLCubeMapArray::allocate):
// clamped to 1, in 256 linear steps. It replaces LEGACY_FORMAT.
override LDR_FORMAT: bool = false;

fn legacy_store(c: vec3<f32>) -> vec3<f32> {
    if (LDR_FORMAT) {
        return round(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0) / 255.0;
    }
    if (!LEGACY_FORMAT) {
        return c;
    }
    let bits = bitcast<vec3<u32>>(max(c, vec3<f32>(0.0))) & vec3<u32>(0xFFFE0000u, 0xFFFE0000u, 0xFFFC0000u);
    // the largest finite value of the format
    return min(bitcast<vec3<f32>>(bits), vec3<f32>(65024.0, 65024.0, 64512.0));
}

// A stored alpha, the luminance of the sky's part of an irradiance capture
// (common.wgsl `capture_sky`): as red is stored, so that it stays level with
// the colour it is taken from.
fn legacy_store_part(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(legacy_store(texel.rgb), legacy_store(vec3<f32>(texel.a)).r);
}

const PI: f32 = 3.1415926536;
// RenderReflectionProbeResolution 128: mips 128 .. 2, max_probe_lod = log2(128) - 1
const MAX_PROBE_LOD: f32 = 6.0;
// PROBE_RES of probes.rs (the radiance mip being written is known by its size)
const PROBE_RES: u32 = 128u;
// The capture is twice the probe resolution: its mip 1 matches probe mip 0.
const CAPTURE_LOD_OFFSET: f32 = 1.0;
// gRadianceGenProgram PROBE_FILTER_SAMPLES
const FILTER_SAMPLES: f32 = 32.0;

fn random(co: vec2<f32>) -> f32 {
    let dt = dot(co, vec2<f32>(12.9898, 78.233));
    let sn = dt - 3.14 * floor(dt / 3.14);
    return fract(sin(sn) * 43758.5453);
}

fn hammersley2d(i: u32, n: u32) -> vec2<f32> {
    var bits = (i << 16u) | (i >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return vec2<f32>(f32(i) / f32(n), f32(bits) * 2.3283064365386963e-10);
}

fn importance_sample_ggx(xi: vec2<f32>, roughness: f32, normal: vec3<f32>) -> vec3<f32> {
    let alpha = roughness * roughness;
    let phi = 2.0 * PI * xi.x + random(normal.xz) * 0.1;
    let cos_theta = sqrt((1.0 - xi.y) / (1.0 + (alpha * alpha - 1.0) * xi.y));
    let sin_theta = sqrt(1.0 - cos_theta * cos_theta);
    let h = vec3<f32>(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(normal.z) < 0.999);
    let tx = normalize(cross(up, normal));
    let ty = normalize(cross(normal, tx));
    return normalize(tx * h.x + ty * h.y + normal * h.z);
}

fn d_ggx(nh: f32, roughness: f32) -> f32 {
    let alpha = roughness * roughness;
    let a2 = alpha * alpha;
    let denom = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * denom * denom);
}

// radianceGenF.glsl prefilterEnvMap
fn radiance_texel(face: u32, mip: f32, uv: vec2<f32>) -> vec4<f32> {
    let n = face_dir(face, uv);
    let v = n;
    let env_dim = f32(textureDimensions(src_cube).x) * 0.5;
    let roughness = mip / MAX_PROBE_LOD;
    let num = u32(max(FILTER_SAMPLES * roughness, 1.0));
    var color = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < num; i++) {
        let xi = hammersley2d(i, num);
        let h = importance_sample_ggx(xi, roughness, n);
        let l = 2.0 * dot(v, h) * h - v;
        let nl = clamp(dot(n, l), 0.0, 1.0);
        if (nl > 0.0) {
            let nh = clamp(dot(n, h), 0.0, 1.0);
            let vh = clamp(dot(v, h), 0.0, 1.0);
            let pdf = d_ggx(nh, roughness) * nh / (4.0 * vh) + 0.0001;
            let omega_s = 1.0 / (f32(num) * pdf);
            let omega_p = 4.0 * PI / (6.0 * env_dim * env_dim);
            var lod = 0.0;
            if (roughness > 0.0) {
                lod = clamp(0.5 * log2(omega_s / omega_p) + 1.0, 0.0, MAX_PROBE_LOD);
            }
            color += textureSampleLevel(src_cube, lin, l, lod + CAPTURE_LOD_OFFSET).rgb * nl;
            total += nl;
        }
    }
    return vec4<f32>(max(color / max(total, 1e-4), vec3<f32>(0.0)), 1.0);
}

// irradianceGenF.glsl (from the Khronos glTF Sample Viewer ibl_filtering):
// cosine weighted hemisphere, mip chosen from the sample's solid angle,
// written into the 16x16 irradiance cube of the slot.
const IRR_SAMPLES: u32 = 32u;
// u_width / u_lodBias of irradianceGenF
const IRR_WIDTH: f32 = 64.0;
const IRR_LOD_BIAS: f32 = 2.0;

// The irradiance capture of skies with a probe ambiance is drawn at half
// the radiance capture's size (IRR_CAPTURE_RES of probes.rs): its mip `m`
// is the radiance capture's `m + 1`.
const IRR_CAPTURE_LOD_OFFSET: f32 = CAPTURE_LOD_OFFSET - 1.0;

fn irradiance_texel(face: u32, uv: vec2<f32>, lod_offset: f32) -> vec4<f32> {
    let n = face_dir(face, uv);
    // generateTBN (with the robust bitangent near +-Y LL leaves commented out)
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.y) > 0.999);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    var color = vec4<f32>(0.0);
    for (var i = 0u; i < IRR_SAMPLES; i++) {
        let xi = hammersley2d(i, IRR_SAMPLES);
        let cos_t = sqrt(1.0 - xi.y);
        let sin_t = sqrt(xi.y);
        let phi = 2.0 * PI * xi.x;
        let pdf = cos_t / PI;
        let dir = normalize(t * (sin_t * cos(phi)) + b * (sin_t * sin(phi)) + n * cos_t);
        var lod = 0.5 * log2(6.0 * IRR_WIDTH * IRR_WIDTH / (f32(IRR_SAMPLES) * pdf)) + IRR_LOD_BIAS;
        lod = clamp(lod, 0.0, MAX_PROBE_LOD);
        color += textureSampleLevel(src_cube, lin, dir, max(lod + lod_offset, 0.0));
    }
    return max(color / f32(IRR_SAMPLES), vec4<f32>(0.0));
}

fn texel_uv(id: vec3<u32>, dims: vec2<u32>) -> vec2<f32> {
    return (vec2<f32>(id.xy) + 0.5) / vec2<f32>(dims);
}

@compute @workgroup_size(8, 8, 1)
fn cs_mip(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(dst);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    var c = mip_texel(id.z, texel_uv(id, dims));
    if (LEGACY_FORMAT || LDR_FORMAT) {
        // the four texels averaged, each as it was stored (the capture
        // included: the Legacy Viewer draws it into that format too)
        let p = vec2<i32>(id.xy) * 2;
        let f = i32(id.z);
        c = (legacy_store_part(textureLoad(src_faces, p, f, 0)) + legacy_store_part(textureLoad(src_faces, p + vec2<i32>(1, 0), f, 0))
            + legacy_store_part(textureLoad(src_faces, p + vec2<i32>(0, 1), f, 0)) + legacy_store_part(textureLoad(src_faces, p + vec2<i32>(1, 1), f, 0))) * 0.25;
    }
    textureStore(dst, vec2<i32>(id.xy), i32(id.z), legacy_store_part(c));
}

// The mip being written gives the roughness: its size against PROBE_RES.
@compute @workgroup_size(8, 8, 1)
fn cs_radiance(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(dst);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    let mip = f32(firstTrailingBit(PROBE_RES / dims.x));
    textureStore(dst, vec2<i32>(id.xy), i32(id.z), vec4<f32>(legacy_store(radiance_texel(id.z, mip, texel_uv(id, dims)).rgb), 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_irradiance(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(dst);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    textureStore(dst, vec2<i32>(id.xy), i32(id.z), vec4<f32>(legacy_store(irradiance_texel(id.z, texel_uv(id, dims), CAPTURE_LOD_OFFSET).rgb), 0.0));
}

// The same from the irradiance capture. Alpha: the luminance of the part
// that does not come from the sky (common.wgsl `irradiance_lit`).
@compute @workgroup_size(8, 8, 1)
fn cs_irradiance_capture(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(dst);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    let texel = legacy_store_part(irradiance_texel(id.z, texel_uv(id, dims), IRR_CAPTURE_LOD_OFFSET));
    let lit = max(dot(texel.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) - texel.a, 0.0);
    textureStore(dst, vec2<i32>(id.xy), i32(id.z), vec4<f32>(texel.rgb, lit));
}
