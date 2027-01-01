// The passes of picture_sum.rs, Aurora's own: a frame kept, what another one
// has more than it, and the picture of both. In linear light, the values past
// white kept as they are.

@group(0) @binding(0) var a: texture_2d<f32>;
@group(0) @binding(1) var b: texture_2d<f32>;

// The most a half float holds: a pixel past it (or one that is no number) in
// both frames would leave a hole for good in their difference.
const MOST: f32 = 65504.0;

@vertex
fn vs_sum(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

fn light(c: vec4<f32>) -> vec3<f32> {
    return clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(MOST));
}

// `a` as it is.
@fragment
fn fs_copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(a, vec2<i32>(at.xy), 0);
}

// What the frame `a` has more than the scene `b` (blended One + One).
@fragment
fn fs_more(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(at.xy);
    return vec4<f32>(light(textureLoad(a, px, 0)) - light(textureLoad(b, px, 0)), 0.0);
}

// The picture `a` with the light `b` over it. Its alpha is the scene's glow
// amount.
@fragment
fn fs_with(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(at.xy);
    let scene = textureLoad(a, px, 0);
    return vec4<f32>(max(scene.rgb + textureLoad(b, px, 0).rgb, vec3<f32>(0.0)), scene.a);
}
