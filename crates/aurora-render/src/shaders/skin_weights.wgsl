// Appended to the scene module for the optional, single-sample depth
// pass. The mesh weights and the animation palette must be those of
// the current draw. The same u16 vertex index selects each group's
// representative, preserving the hardware's unorm16 conversion.
//
// In the point pass only, binding 6 writes the transforms for this frame.
// In the mesh pass, 3 and 4 replace the previous pose (no motion output).
@group(1) @binding(3) var<storage, read> key_read: array<mat4x4<f32>>;
@group(1) @binding(4) var<storage, read> key_slots: array<u32>;
@group(1) @binding(6) var<storage, read_write> key_write: array<mat4x4<f32>>;

// In these two private lists only, instance = record << 8 | job.
fn key_link(instance: u32) -> vec2<u32> {
    let at = 4u + (instance & 255u) * 2u;
    return vec2<u32>(key_slots[at], key_slots[at + 1u]);
}

// Every draw has one slot width. Bit 20 selects two-byte
// slots only for meshes with more than 256 different weights.
fn key_id(link: vec2<u32>, vertex: u32) -> u32 {
    let v = link.y + vertex;
    let wide = (link.x >> 20u) & 1u;
    let word = key_slots[v >> (2u - wide)];
    let byte = (v << wide) & 3u;
    let mask = select(255u, 65535u, wide != 0u);
    return (word >> (byte * 8u)) & mask;
}

fn key_model_index(link: u32, id: u32) -> u32 {
    return (link & 65535u) - 1u + id;
}

fn key_pose(slot: u32) -> DrawRecord {
    var pose: DrawRecord;
    pose.flags = records[slot].flags;
    pose.flags.x = (pose.flags.x & ~COMPLEX_POSE) | SIMPLE_RIG;
    pose.identity.z = records[slot].identity.z;
    return pose;
}

struct KeyPoint {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) a: vec4<u32>,
    @location(1) @interpolate(flat) b: vec4<u32>,
    @location(2) @interpolate(flat) c: vec4<u32>,
    @location(3) @interpolate(flat) d: vec4<u32>,
    @location(4) @interpolate(flat) index: u32,
}

// Reuse the two production VBs and an additional representative u16 index
// list. The original matrix, including its rounding, is computed in the
// vertex stage. Each job's point draw is separate from all real PRE1 draws.
@vertex
fn vs_key_bake(v: VsIn) -> KeyPoint {
    var in = v;
    in.instance = v.instance >> 8u;
    let link = key_link(v.instance);
    let slot = key_model_index(link.x, key_id(link, in.vertex));
    let model = eye_model(key_pose(in.instance), in);
    var out: KeyPoint;
    out.a = bitcast<vec4<u32>>(model[0]);
    out.b = bitcast<vec4<u32>>(model[1]);
    out.c = bitcast<vec4<u32>>(model[2]);
    out.d = bitcast<vec4<u32>>(model[3]);
    out.index = slot;
    let at = vec2<f32>(f32(slot & 255u), f32(slot >> 8u)) + vec2<f32>(0.5);
    let xy = at * vec2<f32>(1.0 / 128.0, -1.0 / 128.0) + vec2<f32>(-1.0, 1.0);
    // Keep every column in the invariant position dependency graph. Only the
    // low 27 bits of the link are used, so zero is always zero.
    let bits = out.a ^ out.b ^ out.c ^ out.d;
    let zero = 0u - (link.x >> 31u);
    out.clip = vec4<f32>(xy, 0.5, 1.0) + vec4<f32>(bits & vec4<u32>(zero));
    return out;
}

// PointList, 256 x 256, single sample, no depth. Dedicated storage layout
// (group 1 binding 6 writable in the fragment stage), dummy R8 discard.
@fragment
fn fs_key_bake(v: KeyPoint) -> @location(0) vec4<f32> {
    key_write[v.index] = mat4x4<f32>(bitcast<vec4<f32>>(v.a), bitcast<vec4<f32>>(v.b),
                                    bitcast<vec4<f32>>(v.c), bitcast<vec4<f32>>(v.d));
    return vec4<f32>(0.0);
}

struct KeySceneIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @builtin(instance_index) instance: u32,
    @builtin(vertex_index) vertex: u32,
}
@vertex
fn vs_key_depth(v: KeySceneIn) -> ThinVs {
    var in: VsIn;
    in.pos = v.pos;
    in.normal = v.normal;
    in.uv = v.uv;
    in.instance = v.instance >> 8u;
    in.vertex = v.vertex;
    let link = key_link(v.instance);
    let model = key_read[key_model_index(link.x, key_id(link, in.vertex))];

    var pose: DrawRecord;
    let pbr = (link.x >> 16u) & FLAG_PBR;
    let rank = link.x & (LAYER_RANK_MAX << LAYER_RANK_SHIFT);
    pose.flags = vec4<u32>(SIMPLE_RIG | pbr, 0u, 0u, rank);
    // Only undeformed draws reach this pass. Keep the ordinary skin
    // calculation and the order of operations used by thin_at.
    let rest = vec4<f32>(in.pos + vec3<f32>(0.0), 1.0);
    let ep = model * rest;
    var placed: ThinVs;
    placed.clip = eye_clip(pose, in, model, ep);
    placed.normal = normal_matrix(pose, model) * (in.normal.xyz + vec3<f32>(0.0));
    if ((link.x & 65536u) == 0u) {
        return thin_surface(in, pose, model, false, placed);
    }
    return thin_surface(in, pose, model, true, placed);
}
