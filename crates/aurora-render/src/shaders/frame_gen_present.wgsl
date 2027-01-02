// FSR frame generation's presentation (frame_gen_present.rs): the
// generated or the real frame copied to the swapchain image. `fs_apart` lays
// the real frame's interface over the generated frame by its own coverage,
// kept in the real frame's alpha (fg_interface.rs). In `fs_gen`, for a frame
// whose coverage is not kept, it takes the real frame's pixel wherever the
// interface drew (the real frame differs there from its scene before the
// interface: elsewhere they are the same image, copied twice), as DLSS
// frame generation's mix does (dlss_fg_mix.wgsl). The SDK blends by how much they differ
// (ffx_frameinterpolation_inpainting.h, CalculateStaticContentFactor),
// which left faint interface pixels (text edges, glass, a name tag fading
// with distance) partly generated: weaker in the generated frames than in
// the real ones, the name tags flickered while the camera moved (seen on
// the grid, 2026-11-29). Every input holds the window's 8-bit sRGB-encoded
// values as they are.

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
// the generated frame, and the scene of the real frame before its interface;
// or, the world labels moved onto the generated frame (fg_labels.rs), that
// frame with them and the real frame's image right after its labels: the
// labels are then the generated frame's, the rest of the interface the real
// frame's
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

@fragment
fn fs_real(in: VsOut) -> @location(0) vec4<f32> {
    return to_target(textureLoad(real_tex, vec2<i32>(in.pos.xy), 0).rgb);
}

@fragment
fn fs_gen(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.pos.xy);
    let real = textureLoad(real_tex, p, 0).rgb;
    if (any(real != textureLoad(scene_tex, p, 0).rgb)) {
        return to_target(real);
    }
    return to_target(textureLoad(gen_tex, p, 0).rgb);
}

// The real frame's interface over the generated frame, where the real
// frame's alpha holds what it covers (fg_interface.rs): a window's shadow
// lies over the generated world, not over a strip of the real one, and a glow
// that covers nothing is added to it. (The same in
// dlss_fg_mix.wgsl and fg_interface.wgsl)
fn over_generated(real: vec4<f32>, world: vec3<f32>, generated: vec3<f32>) -> vec3<f32> {
    return real.rgb + (generated - world) * (1.0 - real.a);
}

// (never to an sRGB image)
@fragment
fn fs_apart(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.pos.xy);
    let c = over_generated(textureLoad(real_tex, p, 0), textureLoad(scene_tex, p, 0).rgb, textureLoad(gen_tex, p, 0).rgb);
    return vec4<f32>(c, 1.0);
}
