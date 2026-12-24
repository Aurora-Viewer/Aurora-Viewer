// The flakes a gift lifts off what a resident wears (flakes.rs), placed
// afresh each frame on their triangles as they stand in this one: a thread a
// triangle, as many flakes as its area asks for, each chosen by the
// triangle's own numbers so that it is the same flake from frame to frame.
// Drawn by flakes.wgsl.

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

struct Flake {
    // its middle (m), its half length (m)
    place: vec4<f32>,
    // a unit quaternion: x along it, z its face
    turn: vec4<f32>,
    // the texture's place under it, its record (bits), how lifted it is
    surface: vec4<f32>,
    // its light's colour (linear), its own number
    light: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> faces: array<Face>;
@group(0) @binding(2) var<storage, read> records: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> palettes: array<mat4x4<f32>>;
@group(0) @binding(4) var<storage, read> skin_binds: array<SkinBind>;
@group(0) @binding(5) var<storage, read> vertices: array<u32>;
@group(0) @binding(6) var<storage, read> skin: array<u32>;
@group(0) @binding(7) var<storage, read> indices: array<u32>;
@group(0) @binding(8) var<storage, read_write> flakes: array<Flake>;
// a draw's four words, then how many flakes asked for a place
@group(0) @binding(9) var<storage, read_write> args: array<atomic<u32>, 5>;

// (rt_common.wgsl's)
const RECORD_VEC4S: u32 = 19u;
const RECORD_FLAGS: u32 = 9u;
const VERTEX_WORDS: u32 = 6u;
const SKIN_WORDS: u32 = 3u;
const FLAG_SKINNED: u32 = 128u;
const FLAG_ANCHORED: u32 = 4096u;
const SKELETON_ANCHOR: u32 = 208u;

const MOST_EACH: f32 = 16.0;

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

@compute @workgroup_size(64)
fn cs_place(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = id.x + id.y * params.counts.z;
    if n >= params.counts.y {
        return;
    }
    // the face whose triangles hold `n`
    var lo = 0u;
    var hi = params.counts.x;
    while hi - lo > 1u {
        let mid = (lo + hi) / 2u;
        if faces[mid].start <= n { lo = mid; } else { hi = mid; }
    }
    let face = faces[lo];
    let i = face.first_index + (n - face.start) * 3u;
    let v = face.base_vertex + vec3<u32>(index_at(i), index_at(i + 1u), index_at(i + 2u));
    let a = placed(face.record, v.x);
    let b = placed(face.record, v.y);
    let c = placed(face.record, v.z);
    let across = cross(b - a, c - a);
    let size = length(across);
    // (also what is not a number, or drawn as a point)
    if !(size > 1e-10 && size < 100.0) {
        return;
    }
    let normal = across / size;
    let along = normalize(b - a);
    // far away, fewer and larger ones: never a pixel's static
    let apart = max(params.look.y / 3.5, 1.0);
    let wanted = min(size * 0.5 * params.look.x / (apart * apart), MOST_EACH);
    let time = params.from_.w;
    let uv = array<vec2<f32>, 3>(vertex_uv(v.x), vertex_uv(v.y), vertex_uv(v.z));
    for (var k = 0u; f32(k) < wanted; k++) {
        seed = mixed(i ^ mixed(k + 1u));
        // the last of them is there by chance; it grows as its triangle does
        let left = wanted - f32(k) - random();
        let whole = f32(k) + 1.0 <= wanted;
        if left <= 0.0 && !whole {
            continue;
        }
        let there = select(smoothstep(0.0, 0.08, left), 1.0, whole);
        // anywhere on the triangle alike
        let root = sqrt(random());
        let r = random();
        let w = vec3<f32>(1.0 - root, root * (1.0 - r), root * r);
        let on = a * w.x + b * w.y + c * w.z;
        let from_middle = on - params.from_.xyz;
        // they lift in drifts, more of them and higher in some places
        let drift = 0.5 + 0.5 * flow(from_middle * 5.5 + vec3<f32>(3.1, 0.7, 1.9)).x;
        let thick = smoothstep(0.25, 0.8, drift);
        if random() > 0.3 + 0.7 * thick {
            continue;
        }
        // one wave, from where the light touched to the head and the feet
        let late = length(from_middle) * 0.95 + (0.5 - drift) * 0.22 + 0.11 + random() * 0.12;
        let u = (time - late) / (0.95 + 0.55 * random());
        if u <= 0.0 || u >= 1.0 {
            continue;
        }
        // lit on the surface, up, then slowly back where it was
        let rise = smoothstep(0.06, 0.42, u) * (1.0 - smoothstep(0.44, 0.96, u));
        let far = random();
        let high = 0.012 + (0.025 + 0.075 * thick) * far * far;
        let phase = random() * 6.2831853;
        let quick = 2.2 + 2.6 * random();
        let side = cross(normal, along);
        // the air carries neighbours the same way
        let air = flow(from_middle * 4.2 + vec3<f32>(0.0, 0.0, -time * 1.1));
        let place = on + normal * (0.0012 + high * rise)
            + (air * 0.035 + vec3<f32>(0.0, 0.0, 0.05 * far * thick)) * rise * (0.35 + 0.65 * far);
        // flat on the surface, turning over as it goes, flat again
        let spin = random() * 6.2831853;
        let own = along * cos(spin) + side * sin(spin);
        let flap = sin(time * quick * 1.5 + phase) * 1.3 * rise;
        let roll = cos(time * quick + phase * 2.3) * 0.9 * rise;
        let turn = times(about(own, flap), times(about(cross(normal, own), roll), standing(own, normal)));
        let grown = smoothstep(0.0, 0.14, u) * (1.0 - smoothstep(0.78, 1.0, u));
        // most are dust, a few are petals
        let large = random();
        let long = (0.0022 + 0.0095 * large * large * large * large) * apart * there * grown;
        let at = atomicAdd(&args[4], 1u);
        if at >= params.counts.w {
            return;
        }
        // its colour follows the wave, in broad bands
        let tone = smoothstep(0.2, 0.8, 0.5 + 0.5 * sin(from_middle.z * 4.0 + drift * 2.6 - time * 1.6) + (random() - 0.5) * 0.25);
        flakes[at].place = vec4<f32>(place, long);
        flakes[at].turn = turn;
        flakes[at].surface = vec4<f32>(uv[0] * w.x + uv[1] * w.y + uv[2] * w.z, bitcast<f32>(face.record), rise);
        flakes[at].light = vec4<f32>(mix(params.first.rgb, params.second.rgb, tone), random());
    }
}

@compute @workgroup_size(1)
fn cs_count() {
    atomicStore(&args[0], 6u);
    atomicStore(&args[1], min(atomicLoad(&args[4]), params.counts.w));
    atomicStore(&args[2], 0u);
    atomicStore(&args[3], 0u);
}
