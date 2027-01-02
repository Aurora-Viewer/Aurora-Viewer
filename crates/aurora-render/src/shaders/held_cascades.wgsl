// A cascade's kept layer and its tile of the shadow atlas, copied depth for
// depth both ways (held_cascades.rs): a draw, since a depth texture is
// copied whole or not at all. The layer is anchored on the world and the
// tile follows the camera: texel (x, y) of the tile is texel (x, y) - shift
// of the layer, around its edges.

struct Copy {
    // first texel of the tile in the atlas (x, y); the shift (z, w)
    texels: vec4<u32>,
    // x: the side of the tile and of the layer, y: the layer
    layer: vec4<u32>,
    // x: what the frame's depth of a texel is over the layer's
    lift: vec4<f32>,
}

@group(0) @binding(0) var<uniform> copy: Copy;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// the layers kept aside
@group(0) @binding(1) var layers: texture_depth_2d_array;
// the shadow atlas
@group(0) @binding(2) var atlas: texture_depth_2d;

// The layer over its tile, in a pass on the atlas: the depths of this
// frame. A texel no caster covers stays so; a caster past the near end of
// the frame's depths stands at it (it is before all the frame lights), one
// past the far end is behind all of it.
@fragment
fn fs_lay(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let side = copy.layer.x;
    let tile = vec2<u32>(floor(pos.xy)) - copy.texels.xy;
    let at = (tile + vec2<u32>(side) - copy.texels.zw) % side;
    let depth = textureLoad(layers, vec2<i32>(at), i32(copy.layer.y), 0);
    return select(clamp(depth + copy.lift.x, 0.0, 1.0), 1.0, depth >= 1.0);
}

// A part of the tile its layer no longer holds, while another layer is made
// beside it: no caster, until the frame draws those that touch it.
@fragment
fn fs_none() -> @builtin(frag_depth) f32 {
    return 1.0;
}

// A part of the tile to the layer, in a pass on the layer, as it was drawn
// with the layer's own depths.
@fragment
fn fs_save(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let side = copy.layer.x;
    let tile = (vec2<u32>(floor(pos.xy)) + copy.texels.zw) % side;
    return textureLoad(atlas, vec2<i32>(copy.texels.xy + tile), 0);
}
