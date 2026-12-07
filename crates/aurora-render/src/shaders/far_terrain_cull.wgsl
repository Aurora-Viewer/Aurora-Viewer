// Far terrain's culling (far_terrain.rs): which patches are in view and not
// behind the planet, and how fine each is drawn. One indirect draw per level.

struct FarNode {
    origin: vec2<f32>,
    size: f32,
    slot: u32,
    heights: vec2<f32>,
    skirt: f32,
    real: u32,
    mask: vec2<u32>,
    blocks: vec2<u32>,
    errors: vec4<f32>,
};

struct FarParams {
    planes: array<vec4<f32>, 5>,
    eye: vec4<f32>,
    reach: vec4<f32>,
    sea: vec4<f32>,
    jitter: vec4<f32>,
};

struct Args {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};

@group(0) @binding(0) var<storage, read> nodes: array<FarNode>;
@group(0) @binding(1) var<storage, read_write> args: array<Args, 4>;
@group(0) @binding(2) var<storage, read_write> visible: array<u32>;
@group(0) @binding(3) var<uniform> far: FarParams;

struct BlockArgs {
    vertex_count: u32,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
};
// one draw a patch: the blocks that stand on it
@group(0) @binding(4) var<storage, read_write> block_args: array<BlockArgs>;

// An error of fewer pixels than this does not show.
const PIXELS: f32 = 1.5;

@compute @workgroup_size(64)
fn cull(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = u32(far.sea.z);
    if (id.x >= count) { return; }
    let node = nodes[id.x];
    let lo = node.origin;
    let hi = node.origin + vec2<f32>(node.size);
    let eye = far.eye.xyz;
    let near = length(max(max(lo - eye.xy, eye.xy - hi), vec2<f32>(0.0)));
    let farthest = length(max(abs(lo - eye.xy), abs(hi - eye.xy)));
    if (near > far.reach.z) { return; }
    // drawn under its place by the planet's curvature
    let bend = far.sea.w;
    let bottom = node.heights.x - node.skirt - farthest * farthest * bend;
    let top = node.heights.y - near * near * bend;
    if (bend > 0.0) {
        // past the horizon only what stands over it shows: the two lines of
        // sight to the sea's tangent, sqrt(2Rh) each
        let up = max(eye.z - far.sea.x, 1.0);
        let stands = max(node.heights.y - far.sea.x, 0.0);
        if (near > (sqrt(up / bend) + sqrt(stands / bend)) * 1.02) { return; }
    }
    let center = vec3<f32>((lo + hi) * 0.5, (top + bottom) * 0.5);
    let half_side = vec3<f32>(vec2<f32>(node.size * 0.5), (top - bottom) * 0.5);
    for (var i = 0; i < 5; i++) {
        let p = far.planes[i];
        if (dot(p.xyz, center) + p.w + dot(abs(p.xyz), half_side) < 0.0) { return; }
    }
    // the coarsest level that strays by no more than PIXELS
    let d = max(distance(eye, clamp(eye, vec3<f32>(lo, node.heights.x), vec3<f32>(hi, node.heights.y))), 1.0);
    let allowed = PIXELS * d / far.eye.w;
    var level = 0u;
    for (var l = 1u; l < 4u; l++) {
        if (node.errors[l] <= allowed) { level = l; }
    }
    let i = atomicAdd(&args[level].instance_count, 1u);
    visible[level * count + i] = id.x;
    block_args[id.x].instance_count = node.blocks.x;
}
