// AMD FidelityFX CAS (https://github.com/GPUOpen-Effects/FidelityFX-CAS),
// MIT License:
//
// Copyright (c) 2017-2019 Advanced Micro Devices, Inc. All rights reserved.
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

// Spatial filter derived from AMD FidelityFX CAS 1.20190610, CasFilter's
// scaling path (ffx-cas/ffx_cas.h). Copyright (c) 2017-2019 AMD, Inc.
// MIT license and attribution in NOTICE.md.
@group(0) @binding(0) var scene: texture_2d<f32>;
struct Upscale { sharpness: f32 };
@group(0) @binding(1) var<uniform> upscale: Upscale;
override spatial_upscale: bool = false;
// The reduced world holds sRGB values. Where the texture is read through an
// sRGB view the GPU has decoded them already (decode_input off) and only the
// result is encoded here; into an sRGB target the GPU encodes it too.
override decode_input: bool = false;
override encode_output: bool = false;
struct Vertex { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Vertex {
    let p = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var v: Vertex;
    v.position = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    v.uv = vec2<f32>(p.x, 1.0 - p.y);
    return v;
}
fn decode(c: vec3<f32>) -> vec3<f32> {
    if (!decode_input) { return c; }
    return select(pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}
fn encode(c: vec3<f32>) -> vec3<f32> {
    if (!encode_output) { return c; }
    return select(1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}
fn load(p: vec2<i32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(scene)) - 1;
    let c = textureLoad(scene, clamp(p, vec2<i32>(0), last), 0);
    return vec4<f32>(decode(c.rgb), c.a);
}
fn cubic_weights(t: f32) -> vec4<f32> {
    return vec4<f32>(
        t * (-0.5 + t * (1.0 - 0.5 * t)),
        1.0 + t * t * (-2.5 + 1.5 * t),
        t * (0.5 + t * (2.0 - 1.5 * t)),
        t * t * (-0.5 + 0.5 * t));
}
struct Cross { center: vec3<f32>, neighbors: vec3<f32>, lo: vec3<f32>, hi: vec3<f32> };
fn cross(n: vec3<f32>, w: vec3<f32>, c: vec3<f32>, e: vec3<f32>, s: vec3<f32>) -> Cross {
    return Cross(c, n + w + e + s, min(min(min(n, w), min(e, s)), c), max(max(max(n, w), max(e, s)), c));
}
// A kernel's share of the pixel: its sharpened colour and its weight, both
// times its share of the blend.
struct Weighed { sum: vec3<f32>, weight: vec3<f32> };
fn weigh(c: Cross, blend: f32, peak: f32) -> Weighed {
    let amplitude = sqrt(clamp(min(c.lo, vec3<f32>(1.0) - c.hi) / max(c.hi, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
    let w = amplitude * peak;
    let b = blend / (1.0 / 32.0 + c.hi.g - c.lo.g);
    return Weighed((c.center + c.neighbors * w) * b, (vec3<f32>(1.0) + 4.0 * w) * b);
}
@fragment fn fs_main(v: Vertex) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(scene));
    if (!spatial_upscale) {
        let p = clamp(vec2<i32>(v.uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
        return textureLoad(scene, p, 0);
    }
    let pos = v.uv * vec2<f32>(size) - 0.5;
    let p = vec2<i32>(floor(pos));
    let phase = fract(pos);
    let f = load(p);
    let g = load(p + vec2<i32>(1, 0));
    let j = load(p + vec2<i32>(0, 1));
    let k = load(p + vec2<i32>(1, 1));
    let bilinear = mix(mix(f, g, phase.x), mix(j, k, phase.x), phase.y);
    if (upscale.sharpness <= 0.001) {
        // No sharpening asked (Sharpness 0, or HDR off as the Legacy
        // Viewer's gammaCorrect): Catmull-Rom keeps the reduced world as
        // crisp as before CAS moved here, where bilinear would blur it.
        // Clamped to the four nearest texels: no halo, flat edges stay flat.
        // The sixteen texels written out, in the order a loop over the
        // rows would add them: a loop indexing the weights by its counters
        // leaves the registers for memory on Apple GPUs (this pass took
        // more of a Mac's frame than the world it upscales).
        let wx = cubic_weights(phase.x);
        let wy = cubic_weights(phase.y);
        var color = load(p + vec2<i32>(-1, -1)).rgb * wx.x * wy.x;
        color += load(p + vec2<i32>(0, -1)).rgb * wx.y * wy.x;
        color += load(p + vec2<i32>(1, -1)).rgb * wx.z * wy.x;
        color += load(p + vec2<i32>(2, -1)).rgb * wx.w * wy.x;
        color += load(p + vec2<i32>(-1, 0)).rgb * wx.x * wy.y;
        color += f.rgb * wx.y * wy.y;
        color += g.rgb * wx.z * wy.y;
        color += load(p + vec2<i32>(2, 0)).rgb * wx.w * wy.y;
        color += load(p + vec2<i32>(-1, 1)).rgb * wx.x * wy.z;
        color += j.rgb * wx.y * wy.z;
        color += k.rgb * wx.z * wy.z;
        color += load(p + vec2<i32>(2, 1)).rgb * wx.w * wy.z;
        color += load(p + vec2<i32>(-1, 2)).rgb * wx.x * wy.w;
        color += load(p + vec2<i32>(0, 2)).rgb * wx.y * wy.w;
        color += load(p + vec2<i32>(1, 2)).rgb * wx.z * wy.w;
        color += load(p + vec2<i32>(2, 2)).rgb * wx.w * wy.w;
        let lo = min(min(f.rgb, g.rgb), min(j.rgb, k.rgb));
        let hi = max(max(f.rgb, g.rgb), max(j.rgb, k.rgb));
        return vec4<f32>(encode(clamp(color, lo, hi)), bilinear.a);
    }
    // Four overlapping five-tap CAS kernels share twelve source texels.
    // Adaptive interpolation keeps thin edges; sharpening happens only here.
    // (each kernel written out, as the texels above: no array of them
    // indexed in a loop)
    let peak = -1.0 / mix(8.0, 5.0, clamp(upscale.sharpness, 0.0, 1.0));
    let a = weigh(cross(load(p + vec2<i32>(0, -1)).rgb, load(p + vec2<i32>(-1, 0)).rgb, f.rgb, g.rgb, j.rgb),
                  (1.0 - phase.x) * (1.0 - phase.y), peak);
    let b = weigh(cross(load(p + vec2<i32>(1, -1)).rgb, f.rgb, g.rgb, load(p + vec2<i32>(2, 0)).rgb, k.rgb),
                  phase.x * (1.0 - phase.y), peak);
    let c = weigh(cross(f.rgb, load(p + vec2<i32>(-1, 1)).rgb, j.rgb, k.rgb, load(p + vec2<i32>(0, 2)).rgb),
                  (1.0 - phase.x) * phase.y, peak);
    let d = weigh(cross(g.rgb, j.rgb, k.rgb, load(p + vec2<i32>(2, 1)).rgb, load(p + vec2<i32>(1, 2)).rgb),
                  phase.x * phase.y, peak);
    let sum = a.sum + b.sum + c.sum + d.sum;
    let weight = a.weight + b.weight + c.weight + d.weight;
    return vec4<f32>(encode(clamp(sum / max(weight, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0))), bilinear.a);
}
