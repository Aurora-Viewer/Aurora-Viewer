// The posed faces of the ray-traced shadows (rt_shadows.rs): rigged and worn
// faces have their world positions only in the vertex shaders, so on the
// frames a skeleton's bottom level is built again this pass writes them,
// one vertex per index (unindexed triangles), placed as rt_common.wgsl's
// `placed_world_pos` places them, including live morphs and physics deformation.
// After rt_common.wgsl (rt_shadows.rs `source`).
//
// A thread poses a triangle, so that it can write it whole: a skeleton's
// level is updated in place (rt_levels.rs `blas_update`), and an update
// must be given the triangles of the build it updates. A build leaves out
// a triangle with a corner that is not a number, so one whose joint is not
// a number on some frames only would come and go between two updates,
// which a driver need not survive. Such a triangle is written as a point:
// no ray meets it, and it is there at every build.

struct Face {
    // The face's draw record, its first vertex and index in the arena,
    // its index count, and where its vertices start in `posed`.
    record: u32,
    base_vertex: u32,
    first_index: u32,
    index_count: u32,
    out_offset: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

struct Params {
    // x: faces, y: indices in all (three a triangle: every face's count is
    // a multiple of three, rt_shadows.rs `gather`), z: unused, w: threads a
    // row of workgroups covers.
    counts: vec4<u32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> faces: array<Face>;
@group(0) @binding(2) var<storage, read_write> posed: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> hair_result: array<vec4<u32>>;

// Whether `p` is three finite numbers: none has every bit of its exponent
// set. Read from the bits, which no compiler may fold away as it may a
// comparison of a number with itself.
fn finite(p: vec3<f32>) -> bool {
    let exponent = bitcast<vec3<u32>>(p) & vec3<u32>(0x7f800000u);
    return all(exponent != vec3<u32>(0x7f800000u));
}

// The triangle whose corners are `t`'s columns as every build is given it:
// itself, or a point when a corner is not three finite numbers (its first
// corner that is, or the world's origin).
fn sound(t: mat3x3<f32>) -> mat3x3<f32> {
    let whole = vec3<bool>(finite(t[0]), finite(t[1]), finite(t[2]));
    if (all(whole)) {
        return t;
    }
    var at = vec3<f32>(0.0);
    if (whole.x) {
        at = t[0];
    } else if (whole.y) {
        at = t[1];
    } else if (whole.z) {
        at = t[2];
    }
    return mat3x3<f32>(at, at, at);
}

// Where the vertex shaders put the vertex index `i` of `face` names, its
// live morphs included.
fn posed_at(face: Face, i: u32) -> vec3<f32> {
    let v = face.base_vertex + index_at(i);
    // Reuse the current pose before expanding an indexed face into
    // triangles. An uncached face still follows placed_world_pos.
    let row = hair_row(face.record, v);
    if (row != 0u) {
        let flags = record_vec(face.record, RECORD_FLAGS);
        let kind = record_vec(face.record, RECORD_HAIR).x;
        let base = select(flags.y - flags.y % PALETTE_STRIDE, flags.y, kind == 1u);
        let hit = palettes[base + SKELETON_ANCHOR] * bitcast<vec4<f32>>(hair_result[row]);
        return hit.xyz / hit.w;
    }
    let world = placed_world_pos(face.record, v);
    return world.xyz / world.w;
}

@compute @workgroup_size(64)
fn cs_pose(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = (id.x + id.y * params.counts.w) * 3u;
    if (n >= params.counts.y) {
        return;
    }
    // the face whose range holds `n`
    var lo = 0u;
    var hi = params.counts.x;
    while (hi - lo > 1u) {
        let mid = (lo + hi) / 2u;
        if (faces[mid].out_offset <= n) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let face = faces[lo];
    let i = face.first_index + n - face.out_offset;
    let t = sound(mat3x3<f32>(posed_at(face, i), posed_at(face, i + 1u), posed_at(face, i + 2u)));
    posed[n] = vec4<f32>(t[0], 1.0);
    posed[n + 1u] = vec4<f32>(t[1], 1.0);
    posed[n + 2u] = vec4<f32>(t[2], 1.0);
}
