// A prim has one ID across all its material faces. Zero is background;
// the high bit selects the child color.
@group(0) @binding(0) var prims: texture_2d<u32>;
@group(0) @binding(1) var<uniform> child_rgb_and_scale: vec4<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn id_at(p: vec2<i32>, last: vec2<i32>) -> u32 {
    // Clipping at the viewport boundary does not create an object edge.
    return textureLoad(prims, clamp(p, vec2<i32>(0), last), 0).r;
}

@fragment
fn fs_outline(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pixel.xy);
    let last = vec2<i32>(textureDimensions(prims)) - vec2<i32>(1);
    let center = textureLoad(prims, p, 0).r;
    let scale = child_rgb_and_scale.w;
    // Every radius starts with the adjacent texels so a one-pixel prim or
    // hole still has a continuous outline at high DPI.
    for (var d = 1; d <= i32(ceil(scale)); d++) {
        let dx = vec2<i32>(d, 0);
        let dy = vec2<i32>(0, d);
        let neighbors = vec4<u32>(id_at(p - dx, last), id_at(p + dx, last), id_at(p - dy, last), id_at(p + dy, last));
        if (any(neighbors != vec4<u32>(center))) {
            // Inside a prim it owns its side of a shared edge. Just outside,
            // use the nearest neighbor; even an isolated texel stays visible.
            var id = center;
            if (id == 0u) {
                id = max(max(neighbors.x, neighbors.y), max(neighbors.z, neighbors.w));
            }
            let color = select(vec3<f32>(1.0, 1.0, 0.0), child_rgb_and_scale.rgb, (id & 0x80000000u) != 0u);
            return vec4<f32>(color, 0.9 * min(1.0, scale + 1.0 - f32(d)));
        }
    }
    discard;
}
