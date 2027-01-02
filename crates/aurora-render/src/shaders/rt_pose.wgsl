// The posed faces of the ray-traced shadows (rt_shadows.rs): rigged and worn
// faces have their world positions only in the vertex shaders, so on the
// frames a skeleton's bottom level is built again this pass writes them,
// placed as rt_common.wgsl's `placed_matrix` places them, moved by their
// live morphs first (`live_delta`). After rt_common.wgsl (rt_shadows.rs
// `source`).
//
// Each vertex of a face is posed once, a thread a vertex
// (`cs_pose_vertices`), and the level is built over the mesh's own indices
// (rt_shadows.rs `Posed::vertices`): a mesh has a vertex for three to six
// of its indices, and each was posed once an index.
//
// The other way (`cs_pose`: a mesh whose vertices are not known, a
// skeleton with a vertex that is not finite, the merged cells) writes one
// vertex per index, unindexed triangles, a thread a triangle.
//
// A vertex that is not finite is the next pass's to put right
// (rt_pose_guard.wgsl), which reads what this one wrote: a test of it here
// is one a compiler may take out.

struct Face {
    // The face's draw record, its first vertex and index in the arena,
    // its index count, where its vertices start in `posed`, and where its
    // skeleton stands (the guard's: three numbers, a vec3 would be aligned
    // apart).
    record: u32,
    base_vertex: u32,
    first_index: u32,
    index_count: u32,
    out_offset: u32,
    stand_x: f32,
    stand_y: f32,
    stand_z: f32,
};

struct Params {
    // The faces posed a vertex a thread, the first of `faces`. x: how
    // many, y: their vertices, the first of `posed`, z: unused, w: threads
    // a row of workgroups covers.
    by_vertex: vec4<u32>,
    // The faces posed a triangle a thread, after them in `faces` and in
    // `posed`. x: how many, y: their indices in all (three a triangle:
    // every face's count is a multiple of three, rt_shadows.rs `gather`),
    // z: unused, w: threads a row of workgroups covers.
    by_triangle: vec4<u32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> faces: array<Face>;
@group(0) @binding(2) var<storage, read_write> posed: array<vec4<f32>>;

// Where the vertex shaders put vertex `v` of the arena, a vertex of
// `face`, its live morphs included.
fn posed_vertex(face: Face, v: u32) -> vec3<f32> {
    let world = placed_matrix(face.record, v) * vec4<f32>(vertex_pos(v) + live_delta(face.record, v), 1.0);
    return world.xyz / world.w;
}

// Where they put the vertex index `i` of `face` names.
fn posed_at(face: Face, i: u32) -> vec3<f32> {
    return posed_vertex(face, face.base_vertex + index_at(i));
}

// The face among `faces[first..first + count]` whose posed vertices hold
// `n` (`count` is not 0: a pass with no face is not run).
fn face_of(first: u32, count: u32, n: u32) -> u32 {
    var lo = first;
    var hi = first + count;
    while (hi - lo > 1u) {
        let mid = (lo + hi) / 2u;
        if (faces[mid].out_offset <= n) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    return lo;
}

@compute @workgroup_size(64)
fn cs_pose_vertices(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = id.x + id.y * params.by_vertex.w;
    if (n >= params.by_vertex.y) {
        return;
    }
    let face = faces[face_of(0u, params.by_vertex.x, n)];
    posed[n] = vec4<f32>(posed_vertex(face, face.base_vertex + n - face.out_offset), 1.0);
}

@compute @workgroup_size(64)
fn cs_pose(@builtin(global_invocation_id) id: vec3<u32>) {
    let corner = (id.x + id.y * params.by_triangle.w) * 3u;
    if (corner >= params.by_triangle.y) {
        return;
    }
    let n = params.by_vertex.y + corner;
    let face = faces[face_of(params.by_vertex.x, params.by_triangle.x, n)];
    let i = face.first_index + n - face.out_offset;
    posed[n] = vec4<f32>(posed_at(face, i), 1.0);
    posed[n + 1u] = vec4<f32>(posed_at(face, i + 1u), 1.0);
    posed[n + 2u] = vec4<f32>(posed_at(face, i + 2u), 1.0);
}
