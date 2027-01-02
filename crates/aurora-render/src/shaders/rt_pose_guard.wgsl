// The guard of the posed vertices (rt_shadows.rs `Poser::pose`), run after
// the pose pass (rt_pose.wgsl) on what it wrote: no vertex is left that is
// not finite.
//
// A skeleton's level is updated in place (rt_levels.rs `blas_update`), and
// an update must be given the triangles of the build it updates. A build
// leaves out a triangle with a corner that is not a number, so one whose
// joint is not a number on some frames only would come and go between two
// updates, which a driver need not survive.
//
// It is a pass of its own that reads the vertices as bits, with no number
// in it: a test written where a vertex is computed is one a shader compiler
// may take out, as one that takes what it computes for finite. NVIDIA's did
// (RTX 4090, driver 620.85, 2027-01-01): the pose pass's own test of the
// exponent's bits let every such vertex by, and the levels were built of
// them.

struct Face {
    // rt_pose.wgsl `Face`, the place its skeleton stands as bits.
    record: u32,
    base_vertex: u32,
    first_index: u32,
    index_count: u32,
    out_offset: u32,
    stand_x: u32,
    stand_y: u32,
    stand_z: u32,
};

struct Params {
    // rt_pose.wgsl `Params`.
    by_vertex: vec4<u32>,
    by_triangle: vec4<u32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> faces: array<Face>;
@group(0) @binding(2) var<storage, read_write> posed: array<vec4<u32>>;
// A word a face posed a vertex a thread, set where a vertex of it was not
// finite (rt_shadows.rs `Found`).
@group(0) @binding(3) var<storage, read_write> found: array<atomic<u32>>;

// The bits of a float's exponent, all set in one that is not finite, and
// the bits of 1.0.
const EXPONENT: u32 = 0x7f800000u;
const ONE: u32 = 0x3f800000u;

// Whether the posed vertex `p` is three finite numbers.
fn finite(p: vec4<u32>) -> bool {
    return all((p.xyz & vec3<u32>(EXPONENT)) != vec3<u32>(EXPONENT));
}

// The faces posed a vertex a thread, a thread a vertex: one that is not
// finite is put where its skeleton stands, and its face is said (`found`).
// The triangles around it reach there until its skeleton is posed the
// other way, a few frames later (rt_shadows.rs `Skeleton::apart`): a vertex
// is shared by its triangles, and the update is given all of them.
@compute @workgroup_size(64)
fn cs_guard_vertices(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = id.x + id.y * params.by_vertex.w;
    if (n >= params.by_vertex.y || finite(posed[n])) {
        return;
    }
    // the face whose posed vertices hold `n`
    var lo = 0u;
    var hi = params.by_vertex.x;
    while (hi - lo > 1u) {
        let mid = (lo + hi) / 2u;
        if (faces[mid].out_offset <= n) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let face = faces[lo];
    posed[n] = vec4<u32>(face.stand_x, face.stand_y, face.stand_z, ONE);
    atomicStore(&found[lo], 1u);
}

// The faces posed a triangle a thread, a thread a triangle: one with a
// corner that is not finite is made a point (its first corner that is, or
// the world's origin). No ray meets it, and it is there at every build.
@compute @workgroup_size(64)
fn cs_guard_triangles(@builtin(global_invocation_id) id: vec3<u32>) {
    let corner = (id.x + id.y * params.by_triangle.w) * 3u;
    if (corner >= params.by_triangle.y) {
        return;
    }
    let n = params.by_vertex.y + corner;
    let a = posed[n];
    let b = posed[n + 1u];
    let c = posed[n + 2u];
    let whole = vec3<bool>(finite(a), finite(b), finite(c));
    if (all(whole)) {
        return;
    }
    var at = vec4<u32>(0u, 0u, 0u, ONE);
    if (whole.x) {
        at = a;
    } else if (whole.y) {
        at = b;
    } else if (whole.z) {
        at = c;
    }
    posed[n] = at;
    posed[n + 1u] = at;
    posed[n + 2u] = at;
}
