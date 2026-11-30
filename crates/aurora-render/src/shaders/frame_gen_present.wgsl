// Frame generation's presentation (prototype): the generated or the real
// frame copied to the swapchain image. The generated frame takes the
// interface of the real frame after it where the two differ (the
// interface drawn over the scene), as the SDK's inpainting does with a
// HUD-less backbuffer (ffx_frameinterpolation_inpainting.h,
// CalculateStaticContentFactor; FidelityFX SDK 1.1.4, MIT, see NOTICE.md).
// Every input holds the window's 8-bit sRGB-encoded values as they are.

struct Present {
    // 1 when the swapchain image is sRGB: the values are decoded, the
    // target encodes them again
    srgb_target: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};

@group(0) @binding(0) var<uniform> pr: Present;
// the real frame, with its interface
@group(0) @binding(1) var real_tex: texture_2d<f32>;
// the generated frame, and the scene of the real frame before its interface
@group(0) @binding(2) var gen_tex: texture_2d<f32>;
@group(0) @binding(3) var scene_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

fn linear_from_srgb(v: vec3<f32>) -> vec3<f32> {
    return select(pow(v / 1.055 + 0.055 / 1.055, vec3<f32>(2.4)), v / 12.92, v < vec3<f32>(0.04045));
}

fn to_target(raw: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(select(raw, linear_from_srgb(raw), pr.srgb_target != 0u), 1.0);
}

fn min_divided_by_max(a: f32, b: f32) -> f32 {
    let m = max(a, b);
    return select(0.0, min(a, b) / m, m != 0.0);
}

@fragment
fn fs_real(in: VsOut) -> @location(0) vec4<f32> {
    return to_target(textureLoad(real_tex, vec2<i32>(in.pos.xy), 0).rgb);
}

@fragment
fn fs_gen(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.pos.xy);
    var color = textureLoad(gen_tex, p, 0).rgb;
    let scene = textureLoad(scene_tex, p, 0).rgb;
    let real = textureLoad(real_tex, p, 0).rgb;
    if (any(abs(scene - real) > vec3<f32>(0.0))) {
        let a = linear_from_srgb(scene);
        let b = linear_from_srgb(real);
        let f = clamp(vec3<f32>(
            (1.0 - min_divided_by_max(a.r, b.r)) / 0.1,
            (1.0 - min_divided_by_max(a.g, b.g)) / 0.1,
            (1.0 - min_divided_by_max(a.b, b.b)) / 0.1,
        ), vec3<f32>(0.0), vec3<f32>(1.0));
        color = mix(color, real, max(f.x, max(f.y, f.z)));
    }
    return to_target(color);
}
