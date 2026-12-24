// What the flakes (flakes_place.wgsl) and the shards (shards.wgsl) of a gift
// share: the resident's faces, and where their vertices stand this frame.

struct Params {
    // where the light touched them (m), and the seconds since
    from_: vec4<f32>,
    // the two colours of the light (linear), then unused
    first: vec4<f32>,
    second: vec4<f32>,
    // flakes a square metre, how far the eye is from them (m), unused
    look: vec4<f32>,
    // faces, triangles in all, threads a row of workgroups covers, the most
    // flakes drawn
    counts: vec4<u32>,
}

struct Face {
    record: u32,
    base_vertex: u32,
    first_index: u32,
    // where its triangles start among all
    start: u32,
}

struct SkinBind {
    inverse_bind: mat4x4<f32>,
    joint: vec4<u32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> faces: array<Face>;
@group(0) @binding(2) var<storage, read> records: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> palettes: array<mat4x4<f32>>;
@group(0) @binding(4) var<storage, read> skin_binds: array<SkinBind>;
@group(0) @binding(5) var<storage, read> vertices: array<u32>;
@group(0) @binding(6) var<storage, read> skin: array<u32>;
@group(0) @binding(7) var<storage, read> indices: array<u32>;

// (rt_common.wgsl's)
const RECORD_VEC4S: u32 = 19u;
const RECORD_FLAGS: u32 = 9u;
const VERTEX_WORDS: u32 = 6u;
const SKIN_WORDS: u32 = 3u;
const FLAG_SKINNED: u32 = 128u;
const FLAG_ANCHORED: u32 = 4096u;
const SKELETON_ANCHOR: u32 = 208u;

fn record_model(record: u32) -> mat4x4<f32> {
    let base = record * RECORD_VEC4S;
    return mat4x4<f32>(
        bitcast<vec4<f32>>(records[base]),
        bitcast<vec4<f32>>(records[base + 1u]),
        bitcast<vec4<f32>>(records[base + 2u]),
        bitcast<vec4<f32>>(records[base + 3u]),
    );
}

fn index_at(i: u32) -> u32 {
    let word = indices[i >> 1u];
    return select(word & 0xffffu, word >> 16u, (i & 1u) == 1u);
}

fn joint_matrix(flags: vec4<u32>, j: u32) -> mat4x4<f32> {
    let b = skin_binds[flags.z + j];
    return palettes[flags.y + b.joint.x] * b.inverse_bind;
}

// Where vertex `v` of `record` stands (rt_common.wgsl `placed_matrix`).
fn placed(record: u32, v: u32) -> vec3<f32> {
    let w = v * VERTEX_WORDS;
    let p = vec4<f32>(bitcast<f32>(vertices[w]), bitcast<f32>(vertices[w + 1u]), bitcast<f32>(vertices[w + 2u]), 1.0);
    let flags = records[record * RECORD_VEC4S + RECORD_FLAGS];
    let anchored = (flags.x & FLAG_ANCHORED) != 0u;
    if (flags.x & FLAG_SKINNED) != 0u {
        let s = v * SKIN_WORDS;
        let j = skin[s];
        let a = skin[s + 1u];
        let b = skin[s + 2u];
        let weights = vec4<f32>(f32(a & 0xffffu), f32(a >> 16u), f32(b & 0xffffu), f32(b >> 16u)) / 65535.0;
        var sum = (joint_matrix(flags, j & 0xffu) * p) * weights.x;
        if weights.y > 0.0 { sum += (joint_matrix(flags, (j >> 8u) & 0xffu) * p) * weights.y; }
        if weights.z > 0.0 { sum += (joint_matrix(flags, (j >> 16u) & 0xffu) * p) * weights.z; }
        if weights.w > 0.0 { sum += (joint_matrix(flags, j >> 24u) * p) * weights.w; }
        sum /= max(weights.x + weights.y + weights.z + weights.w, 1e-4);
        if anchored {
            return (palettes[flags.y + SKELETON_ANCHOR] * sum).xyz;
        }
        return (record_model(record) * sum).xyz;
    }
    if anchored {
        return (palettes[flags.y] * (record_model(record) * p)).xyz;
    }
    return (record_model(record) * p).xyz;
}

fn vertex_uv(v: u32) -> vec2<f32> {
    let w = v * VERTEX_WORDS;
    return vec2<f32>(bitcast<f32>(vertices[w + 4u]), bitcast<f32>(vertices[w + 5u]));
}

var<private> seed: u32;

fn random() -> f32 {
    seed = seed * 747796405u + 2891336453u;
    let word = ((seed >> ((seed >> 28u) + 4u)) ^ seed) * 277803737u;
    return f32(((word >> 22u) ^ word) >> 8u) / 16777216.0;
}

fn mixed(n: u32) -> u32 {
    var x = n;
    x = (x ^ (x >> 16u)) * 0x7feb352du;
    x = (x ^ (x >> 15u)) * 0x846ca68bu;
    return x ^ (x >> 16u);
}

fn about(axis: vec3<f32>, angle: f32) -> vec4<f32> {
    return vec4<f32>(axis * sin(angle * 0.5), cos(angle * 0.5));
}

fn times(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(a.w * b.xyz + b.w * a.xyz + cross(a.xyz, b.xyz), a.w * b.w - dot(a.xyz, b.xyz));
}

// The turn that takes the axes to `x`, `z` × `x` and `z`.
fn standing(x: vec3<f32>, z: vec3<f32>) -> vec4<f32> {
    let y = cross(z, x);
    let four = max(
        vec4<f32>(x.x - y.y - z.z, y.y - x.x - z.z, z.z - x.x - y.y, x.x + y.y + z.z) + 1.0,
        vec4<f32>(0.0),
    );
    var q = sqrt(four) * 0.5;
    // the signs, from the largest
    if q.w >= max(q.x, max(q.y, q.z)) {
        q = vec4<f32>(y.z - z.y, z.x - x.z, x.y - y.x, 4.0 * q.w * q.w) / (4.0 * q.w);
    } else if q.x >= max(q.y, q.z) {
        q = vec4<f32>(4.0 * q.x * q.x, x.y + y.x, z.x + x.z, y.z - z.y) / (4.0 * q.x);
    } else if q.y >= q.z {
        q = vec4<f32>(x.y + y.x, 4.0 * q.y * q.y, y.z + z.y, z.x - x.z) / (4.0 * q.y);
    } else {
        q = vec4<f32>(z.x + x.z, y.z + z.y, 4.0 * q.z * q.z, x.y - y.x) / (4.0 * q.z);
    }
    return normalize(q);
}

// A smooth, swirling air: where neighbours go the same way (-1 to 1).
fn flow(p: vec3<f32>) -> vec3<f32> {
    let q = p + 0.6 * sin(p.zxy * 1.7 + 1.3);
    return (sin(q.zxy) + cos(q.yzx * 1.31 + 0.5)) * 0.5;
}
