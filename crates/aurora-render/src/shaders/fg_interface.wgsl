// A dragged window on a generated frame (fg_interface.rs), where it is and
// where it comes from: the generated world under the real frame's interface
// without it, then the window where this frame has it. Every input holds the
// window's 8-bit values as they are.

struct Shown {
    // how far the dragged window still is from where the real frame has it
    // (pixels, to the real frame's place)
    shift: vec2<i32>,
    pad: vec2<i32>,
    // where the real frame has it (left, top, right, bottom), outside the
    // image too
    at: vec4<i32>,
};

@group(0) @binding(0) var<uniform> shown: Shown;
// the real frame without the dragged window, its alpha what the rest of the
// interface covers; the real frame before its interface; the generated one
@group(0) @binding(1) var under: texture_2d<f32>;
@group(0) @binding(2) var world: texture_2d<f32>;
@group(0) @binding(3) var between: texture_2d<f32>;
// the dragged window alone, premultiplied
@group(0) @binding(4) var moving: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// (the same in dlss_fg_mix.wgsl and frame_gen_present.wgsl)
fn over_generated(real: vec4<f32>, world: vec3<f32>, generated: vec3<f32>) -> vec3<f32> {
    return real.rgb + (generated - world) * (1.0 - real.a);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(p.xy);
    var c = over_generated(textureLoad(under, at, 0), textureLoad(world, at, 0).rgb, textureLoad(between, at, 0).rgb);
    let source = at + shown.shift;
    // (the part of the window beyond the viewer's edge was not drawn: its
    // pixels at the edge stand for it, a few on the way across)
    let inside = clamp(source, vec2<i32>(0), vec2<i32>(textureDimensions(moving)) - 1);
    if all(source == inside) || (all(source >= shown.at.xy) && all(source < shown.at.zw)) {
        let moved = textureLoad(moving, inside, 0);
        c = moved.rgb + clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * (1.0 - moved.a);
    }
    return vec4<f32>(c, 1.0);
}
