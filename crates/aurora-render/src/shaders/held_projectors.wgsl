// A projector's shadow map copied whole, depth for depth, between its tile
// of the shadow atlas and a layer kept aside (held_projectors.rs): a draw,
// since a depth texture is copied whole or not at all. Each fragment writes
// the depth of the texel it stands for, with no test.

struct Copy {
    // first texel read (x, y), first texel written (z, w)
    texels: vec4<u32>,
    // x: the layer read (fs_from_layer)
    layer: vec4<u32>,
}

@group(0) @binding(0) var<uniform> copy: Copy;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn texel(pos: vec4<f32>) -> vec2<i32> {
    return vec2<i32>(floor(pos.xy)) - vec2<i32>(copy.texels.zw) + vec2<i32>(copy.texels.xy);
}

// the layers kept aside
@group(0) @binding(1) var layers: texture_depth_2d_array;
// the shadow atlas
@group(0) @binding(2) var atlas: texture_depth_2d;

// A kept layer, or the spare one, over the map's tile.
@fragment
fn fs_from_layer(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(layers, texel(pos), i32(copy.layer.x), 0);
}

// The map's tile to the spare layer.
@fragment
fn fs_from_atlas(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(atlas, texel(pos), 0);
}
