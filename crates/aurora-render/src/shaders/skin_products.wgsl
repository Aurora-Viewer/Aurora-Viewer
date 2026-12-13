// One product per mesh joint and wearer, shared by every vertex and
// eye pass. The anchor stays out of the product: it is eye-relative
// and differs between views. Keep the exact operand order of joint_matrix.
struct SkinBind {
    inverse_bind: mat4x4<f32>,
    joint: vec4<u32>,
};
@group(0) @binding(0) var<storage, read> jobs: array<vec2<u32>>;
@group(0) @binding(1) var<storage, read> palettes: array<mat4x4<f32>>;
@group(0) @binding(2) var<storage, read> binds: array<SkinBind>;
@group(0) @binding(3) var<storage, read_write> products: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> previous: array<mat4x4<f32>>;

// The vertex entry points emit an @invariant position. Their products
// round before each add. A compute matrix multiply can instead contract
// a multiply and add or reassociate the sum. Preserve each intermediate
// result through an integer operation with a reserved zero bit of the job.
fn rounded(v: vec4<f32>, zero: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(bitcast<vec4<u32>>(v) | vec4<u32>(zero));
}

fn column(p: mat4x4<f32>, v: vec4<f32>, zero: u32) -> vec4<f32> {
    let xy = rounded(rounded(p[0] * v.x, zero) + rounded(p[1] * v.y, zero), zero);
    let xyz = rounded(xy + rounded(p[2] * v.z, zero), zero);
    return xyz + rounded(p[3] * v.w, zero);
}

// Four consecutive threads write a matrix, one column each. Dispatch
// the second row only when the prepass reads the previous pose.
@compute @workgroup_size(64)
fn prepare(@builtin(global_invocation_id) id: vec3<u32>) {
    let half_len = arrayLength(&products) / 2u;
    var x = id.x;
    if ((x >> 2u) >= arrayLength(&jobs) || x >= half_len) { return; }
    var job = jobs[x >> 2u];
    if (job.x == 0u) {
        // A whole empty group can stand for a live group in the tail.
        // A single unused lane in a live group never follows a redirect.
        let first = jobs[(x >> 2u) & ~15u];
        if (first.x != 0u || first.y == 0u) { return; }
        x = first.y * 4u + (x & 63u);
        if ((x >> 2u) >= arrayLength(&jobs) || x >= half_len) { return; }
        job = jobs[x >> 2u];
    }
    // The CPU stores a one-based palette index below 2^31. Exclude its
    // reserved bit from bounds checks so they cannot fold away rounded().
    let source = job.x & 0x7fffffffu;
    let zero = job.x >> 31u;
    if (source == 0u) { return; }
    let dst = x + id.y * half_len;
    if (job.y >= arrayLength(&binds)) {
        products[dst] = vec4<f32>();
        return;
    }
    let b = binds[job.y];
    let joint = source - 1u + b.joint.x;
    if (joint >= arrayLength(&palettes)) {
        products[dst] = vec4<f32>();
        return;
    }
    let v = b.inverse_bind[x & 3u];
    if (id.y == 0u) {
        products[dst] = column(palettes[joint], v, zero);
    } else {
        products[dst] = column(previous[joint], v, zero);
    }
}
