// AURORA_SHADOW_OCCLUSION=check (shadow_occlusion.rs): the cascades drawn
// without the casters the light does not reach are kept, every caster is drawn
// over them, and the two are compared bit by bit.

struct Found {
    // texels that differ, the nearer and the farther of them, the largest
    // difference (bits of its depth), texels a caster covers
    differ: atomic<u32>,
    nearer: atomic<u32>,
    farther: atomic<u32>,
    most: atomic<u32>,
    covered: atomic<u32>,
}

@group(0) @binding(0) var atlas: texture_depth_2d;
@group(0) @binding(1) var<storage, read_write> kept: array<u32>;
@group(0) @binding(2) var<storage, read_write> found: Found;

fn side() -> u32 {
    return textureDimensions(atlas).x / 2u;
}

fn texel(id: vec3<u32>) -> f32 {
    return textureLoad(atlas, vec2<i32>(id.xy + vec2<u32>(id.z % 2u, id.z / 2u) * side()), 0);
}

@compute @workgroup_size(8, 8)
fn cs_keep(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = side();
    if (any(id.xy >= vec2<u32>(n))) {
        return;
    }
    kept[(id.z * n + id.y) * n + id.x] = bitcast<u32>(texel(id));
}

@compute @workgroup_size(8, 8)
fn cs_compare(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = side();
    if (any(id.xy >= vec2<u32>(n))) {
        return;
    }
    let whole = kept[(id.z * n + id.y) * n + id.x];
    let now = texel(id);
    if (bitcast<f32>(whole) < 1.0) {
        atomicAdd(&found.covered, 1u);
    }
    if (whole != bitcast<u32>(now)) {
        atomicAdd(&found.differ, 1u);
        let d = now - bitcast<f32>(whole);
        if (d > 0.0) {
            atomicAdd(&found.farther, 1u);
        } else {
            atomicAdd(&found.nearer, 1u);
        }
        atomicMax(&found.most, bitcast<u32>(abs(d)));
    }
}
