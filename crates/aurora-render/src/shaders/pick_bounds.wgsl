// The 2x2 camera for a drawn pick is usually much narrower than the
// scene. Keep each command in its slot, including equal-depth ties.
// The late hover pass borrows the spent shadow and reflection bins.
struct Bounds {
    planes: array<vec4<f32>, 4>,
    eye: vec4<f32>,
    curve: vec4<f32>,
    sizes: vec4<u32>, // bin capacity, faces, objects, slots per output bin
    alpha: vec4<u32>, // first command and count of each blend list
}
struct Draw {
    count: u32,
    instances: u32,
    first: u32,
    base: i32,
    record: u32,
}
struct CullFace {
    index_count: u32,
    first_index: u32,
    base_vertex: i32,
    object: u32,
    bits: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
}

struct CullObject {
    sphere: vec4<f32>,
    flags: u32,
    avatar: u32,
    state: u32,
    anchor: u32,
    boxes: u32,
    box_count: u32,
    binds: u32,
    arrive: u32,
}

const OBJ_ACTIVE: u32 = 1u;
const OBJ_POSED: u32 = 32u;
const OBJ_BOUNDED: u32 = 1024u;
const FACE_OLD_LEVEL: u32 = 32u;

@group(0) @binding(0) var<uniform> view: Bounds;
@group(0) @binding(1) var<storage, read> faces: array<CullFace>;
@group(0) @binding(2) var<storage, read> objects: array<CullObject>;
@group(0) @binding(3) var<storage, read> spheres: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> bins: array<Draw>;
@group(0) @binding(5) var<storage, read> counts: array<u32>;
@group(0) @binding(6) var<storage, read> blended: array<Draw>;

// The main bins, then those of the faces with water or snow on them
// (cull.wgsl BIN_WEATHER).
const BINS: u32 = 8u;
const BIN_SHADOW: u32 = 4u;
const BIN_WEATHER: u32 = 31u;

fn misses(d: Draw) -> bool {
    if (d.record >= view.sizes.y || d.record >= arrayLength(&faces)) { return false; }
    let f = faces[d.record];
    if (f.object >= view.sizes.z || f.object >= arrayLength(&spheres) ||
        f.object >= arrayLength(&objects) || (f.bits & FACE_OLD_LEVEL) != 0u ||
        f.index_count != d.count || f.first_index != d.first || f.base_vertex != d.base) {
        return false;
    }
    let o = objects[f.object];
    // (its radius's sign says something else: cull.wgsl WEATHER_SIGN)
    let kept = spheres[f.object];
    let s = vec4<f32>(kept.xyz, abs(kept.w));
    // Same guarantee as shadow_occlusion.wgsl: a posed object's rest
    // sphere is not an envelope of this frame's joint transforms.
    let safe = OBJ_ACTIVE | OBJ_BOUNDED;
    if ((o.flags & safe) != safe || ((o.flags & OBJ_POSED) != 0u && s.w == o.sphere.w)) {
        return false;
    }
    if (!(s.w > 0.0 && s.w < 1e6 && all(abs(s.xyz) < vec3<f32>(1e6)))) {
        return false;
    }
    let c = s.xyz - view.eye.xyz;
    // Cover uncertainty from world/eye conversion, projection and
    // subpixel snapping. Planes already enclose an extra pixel per side.
    var radius = s.w * 1.01 + 0.03 + 0.00002 * (length(view.eye.xyz) + length(s.xyz));
    if (view.curve.z != 0.0) {
        // curve_eye can move any point at most this far vertically.
        let reach = length(s.xy - view.curve.xy) + radius;
        radius += reach * reach * abs(view.curve.z);
    }
    for (var k = 0u; k < 4u; k++) {
        if (dot(view.planes[k], vec4<f32>(c, 1.0)) < -radius) { return true; }
    }
    return false;
}

@compute @workgroup_size(128)
fn trim_pick(@builtin(global_invocation_id) id: vec3<u32>) {
    var d: Draw;
    var at: u32;
    if (id.y < BINS) {
        let bin = select(id.y, BIN_WEATHER + id.y - 4u, id.y >= 4u);
        if (id.x >= view.sizes.w || id.x >= counts[bin]) { return; }
        d = bins[bin * view.sizes.x + id.x];
        at = id.y * view.sizes.w + id.x;
    } else {
        if (id.x >= view.alpha.y + view.alpha.w) { return; }
        let offset = select(view.alpha.x + id.x, view.alpha.z + (id.x - view.alpha.y), id.x >= view.alpha.y);
        d = blended[offset];
        at = BINS * view.sizes.w + id.x;
    }
    if (d.instances == 1u && d.count != 0u && misses(d)) {
        d.count = 0u;
    }
    // The host checks that the output ends before the projector bins.
    bins[BIN_SHADOW * view.sizes.x + at] = d;
}
