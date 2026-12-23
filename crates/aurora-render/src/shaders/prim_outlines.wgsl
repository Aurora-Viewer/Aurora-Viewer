// A prim has one ID across all its material faces. Zero is background;
// the high bit selects the child color.
@group(0) @binding(0) var prims: texture_2d<u32>;
struct OutlineParams {
    child_rgb_and_scale: vec4<f32>,
    mask_per_display_pixel: vec2<f32>,
};
@group(0) @binding(1) var<uniform> params: OutlineParams;

@vertex
fn vs_fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn ids_at(p: vec2<f32>, last: vec2<i32>) -> vec4<u32> {
    // Clipping at the viewport boundary does not create an object edge.
    return textureLoad(prims, clamp(vec2<i32>(p), vec2<i32>(0), last), 0);
}

fn outline_color(child: bool, coverage: f32) -> vec4<f32> {
    return vec4<f32>(select(vec3<f32>(1.0, 1.0, 0.0), params.child_rgb_and_scale.rgb, child), 0.9 * coverage);
}

@fragment
fn fs_outline(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pixel.xy * params.mask_per_display_pixel;
    let last = vec2<i32>(textureDimensions(prims)) - vec2<i32>(1);
    let center = ids_at(p, last).r;
    let scale = params.child_rgb_and_scale.w;
    // Every radius starts with the adjacent texels so a one-pixel prim or
    // hole still has a continuous outline at high DPI.
    for (var d = 1; d <= i32(ceil(scale)); d++) {
        let dx = vec2<f32>(f32(d) * params.mask_per_display_pixel.x, 0.0);
        let dy = vec2<f32>(0.0, f32(d) * params.mask_per_display_pixel.y);
        let neighbors = vec4<u32>(ids_at(p - dx, last).r, ids_at(p + dx, last).r, ids_at(p - dy, last).r, ids_at(p + dy, last).r);
        if (any(neighbors != vec4<u32>(center))) {
            // Inside a prim it owns its side of a shared edge. Just outside,
            // use the nearest neighbor; even an isolated texel stays visible.
            var id = center;
            if (id == 0u) {
                id = max(max(neighbors.x, neighbors.y), max(neighbors.z, neighbors.w));
            }
            return outline_color((id & 0x80000000u) != 0u, min(1.0, scale + 1.0 - f32(d)));
        }
    }
    discard;
}

// Each channel contains silhouettes that have room between them on screen.
// Compare all four independently so an enclosing prim cannot fill in an edge
// on a different channel. The inside of a silhouette owns its side of a join.
@fragment
fn fs_transparent_outlines(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pixel.xy * params.mask_per_display_pixel;
    let last = vec2<i32>(textureDimensions(prims)) - vec2<i32>(1);
    let center = ids_at(p, last);
    let scale = params.child_rgb_and_scale.w;
    for (var d = 1; d <= i32(ceil(scale)); d++) {
        let dx = vec2<f32>(f32(d) * params.mask_per_display_pixel.x, 0.0);
        let dy = vec2<f32>(0.0, f32(d) * params.mask_per_display_pixel.y);
        let left = ids_at(p - dx, last);
        let right = ids_at(p + dx, last);
        let up = ids_at(p - dy, last);
        let down = ids_at(p + dy, last);
        let smallest = min(min(left, right), min(up, down));
        let largest = max(max(left, right), max(up, down));
        let changed = (smallest != center) | (largest != center);
        if (any(changed)) {
            let inside = select(vec4<u32>(0), center, changed);
            let outside_child = any((largest == vec4<u32>(2u)) & changed);
            let child = select(outside_child, any(inside == vec4<u32>(2u)), any(inside != vec4<u32>(0u)));
            return outline_color(child, min(1.0, scale + 1.0 - f32(d)));
        }
    }
    discard;
}
