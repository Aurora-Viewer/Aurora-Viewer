// AURORA_KEPT_SUN=check (held_cascades.rs): when a cascade's kept layer is
// drawn whole again as it stands, its tile holds the new depths and the
// layer the ones kept until then, part by part; the two are compared bit by
// bit, outside the parts this frame draws again anyway.

struct Check {
    // first texel of the tile in the atlas (x, y); the shift (z, w)
    texels: vec4<u32>,
    // x: the side of the tile and of the layer, y: the layer
    layer: vec4<u32>,
    // parts of the tile left out (x0, y0 in; x1, y1 out)
    parts: array<vec4<u32>, 8>,
    // the part of the tile no strip was drawn again in since the layer was
    // made
    first: vec4<i32>,
}

struct Found {
    // texels that differ, the nearer and the farther of them in the layer,
    // the largest difference (bits of its depth), texels a caster covers,
    // and those that differ by more than FAR_OFF
    differ: atomic<u32>,
    nearer: atomic<u32>,
    farther: atomic<u32>,
    most: atomic<u32>,
    covered: atomic<u32>,
    far_off: atomic<u32>,
    // of those far off: the nearer in the layer; the box they are in, its
    // least texel kept as what is left of the side and its last as one
    // more, so that nothing found reads 0; and those in `first`
    far_nearer: atomic<u32>,
    low_x: atomic<u32>,
    low_y: atomic<u32>,
    high_x: atomic<u32>,
    high_y: atomic<u32>,
    far_first: atomic<u32>,
    // and those on the texels of the layer whose column and row add up
    // even: all or none of them where a half-clear face's chessboard is off
    far_even: atomic<u32>,
}

// A depth drawn through a tile some texels away differs by the rounding of
// its matrix, some millionths of a millimetre; this is a centimetre of the
// shortest cascade's depths.
const FAR_OFF: f32 = 0.00001;

@group(0) @binding(0) var<uniform> check: Check;
@group(0) @binding(1) var layers: texture_depth_2d_array;
@group(0) @binding(2) var atlas: texture_depth_2d;
@group(0) @binding(3) var<storage, read_write> found: Found;

@compute @workgroup_size(8, 8)
fn cs_compare(@builtin(global_invocation_id) id: vec3<u32>) {
    let side = check.layer.x;
    if (any(id.xy >= vec2<u32>(side))) {
        return;
    }
    for (var i = 0u; i < 8u; i++) {
        let part = check.parts[i];
        if (all(id.xy >= part.xy) && all(id.xy < part.zw)) {
            return;
        }
    }
    let whole = textureLoad(atlas, vec2<i32>(check.texels.xy + id.xy), 0);
    let at = (id.xy + vec2<u32>(side) - check.texels.zw) % side;
    let held = textureLoad(layers, vec2<i32>(at), i32(check.layer.y), 0);
    if (whole < 1.0) {
        atomicAdd(&found.covered, 1u);
    }
    if (bitcast<u32>(whole) != bitcast<u32>(held)) {
        atomicAdd(&found.differ, 1u);
        let d = held - whole;
        if (d > 0.0) {
            atomicAdd(&found.farther, 1u);
        } else {
            atomicAdd(&found.nearer, 1u);
        }
        atomicMax(&found.most, bitcast<u32>(abs(d)));
        if (abs(d) > FAR_OFF) {
            atomicAdd(&found.far_off, 1u);
            if (d < 0.0) {
                atomicAdd(&found.far_nearer, 1u);
            }
            atomicMax(&found.low_x, side - id.x);
            atomicMax(&found.low_y, side - id.y);
            atomicMax(&found.high_x, id.x + 1u);
            atomicMax(&found.high_y, id.y + 1u);
            let at_tile = vec2<i32>(id.xy);
            if (all(at_tile >= check.first.xy) && all(at_tile < check.first.zw)) {
                atomicAdd(&found.far_first, 1u);
            }
            if (((at.x + at.y) & 1u) == 0u) {
                atomicAdd(&found.far_even, 1u);
            }
        }
    }
}
