// DLSS frame generation's shown frame (dlss_fg.rs): the interface of the
// real frame over the frame NGX generated without it. `fs_apart` lays it over
// by its own coverage, kept in the real frame's alpha (fg_interface.rs). `fs`
// is for a frame whose coverage is not kept: a pixel the interface
// drew on differs between the frame as shown and the frame before the
// interface (the rest are the same image, copied twice); it takes the real
// frame's pixel, the others the generated one.

@group(0) @binding(0) var shown: texture_2d<f32>;
@group(0) @binding(1) var hudless: texture_2d<f32>;
@group(0) @binding(2) var between: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(p.xy);
    let real = textureLoad(shown, at, 0);
    if any(real.rgb != textureLoad(hudless, at, 0).rgb) {
        return real;
    }
    return vec4<f32>(textureLoad(between, at, 0).rgb, real.a);
}

// The real frame's interface over the generated frame, where the real
// frame's alpha holds what it covers (fg_interface.rs): a window's shadow
// lies over the generated world, not over a strip of the real one, and a glow
// that covers nothing is added to it. (The same in
// frame_gen_present.wgsl and fg_interface.wgsl)
fn over_generated(real: vec4<f32>, world: vec3<f32>, generated: vec3<f32>) -> vec3<f32> {
    return real.rgb + (generated - world) * (1.0 - real.a);
}

@fragment
fn fs_apart(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(p.xy);
    let c = over_generated(textureLoad(shown, at, 0), textureLoad(hudless, at, 0).rgb, textureLoad(between, at, 0).rgb);
    return vec4<f32>(c, 1.0);
}
