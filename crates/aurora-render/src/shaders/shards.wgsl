// The shards a gift breaks off what a resident wears (shards.rs), made by the
// card's mesh shaders from the resident's own triangles as they stand in this
// frame. A task thread a triangle says which shards break off it; the mesh
// threads cut each into a solid crystal, or draw the ribbon of light one
// leaves behind. After flakes_pose.wgsl.
//
// Nothing is remembered from frame to frame: where a shard is depends on its
// own numbers and the time alone, so a ribbon is the same shard's places a
// moment ago.

struct Eye {
    view_proj: mat4x4<f32>,
    // the eye (m), the world a pixel covers a metre away
    place: vec4<f32>,
    // the middle of the resident, around which all turns (m)
    middle: vec4<f32>,
    // the light of the sky above and at the horizon, the sun's and its way
    zenith: vec4<f32>,
    horizon: vec4<f32>,
    sun: vec4<f32>,
    sun_way: vec4<f32>,
}
@group(0) @binding(8) var<uniform> eye: Eye;

// 1: this pipeline draws the ribbons, 0: the crystals
override RIBBONS: bool = false;

const TAU: f32 = 6.2831853;
const TRIANGLES: u32 = 32u;
const EACH: u32 = 8u;
// how many a mesh group draws, and what each is made of
const CRYSTALS: u32 = 32u;
const RIBBONS_EACH: u32 = 5u;
const STEPS: u32 = 16u;

struct Payload {
    // the first triangle of the group, how many shards, then each: the
    // triangle in the group and which of its shards
    first: u32,
    count: u32,
    shards: array<u32, 256>,
}
var<task_payload> payload: Payload;
var<workgroup> found: atomic<u32>;

struct Triangle {
    record: u32,
    a: vec3<f32>,
    b: vec3<f32>,
    c: vec3<f32>,
    normal: vec3<f32>,
    along: vec3<f32>,
    // shards it asks for
    wanted: f32,
    index: u32,
}

fn triangle(n: u32) -> Triangle {
    var t: Triangle;
    var lo = 0u;
    var hi = params.counts.x;
    while hi - lo > 1u {
        let mid = (lo + hi) / 2u;
        if faces[mid].start <= n { lo = mid; } else { hi = mid; }
    }
    let face = faces[lo];
    let i = face.first_index + (n - face.start) * 3u;
    t.record = face.record;
    t.index = i;
    t.a = placed(face.record, face.base_vertex + index_at(i));
    t.b = placed(face.record, face.base_vertex + index_at(i + 1u));
    t.c = placed(face.record, face.base_vertex + index_at(i + 2u));
    let across = cross(t.b - t.a, t.c - t.a);
    let size = length(across);
    if !(size > 1e-10 && size < 100.0) {
        return t;
    }
    t.normal = across / size;
    t.along = normalize(t.b - t.a);
    let apart = max(params.look.y / 4.0, 1.0);
    t.wanted = min(size * 0.5 * params.look.x / (apart * apart), f32(EACH));
    return t;
}

// A shard of a triangle: where it breaks off and its own numbers.
struct Shard {
    there: bool,
    home: vec3<f32>,
    late: f32,
    lasts: f32,
    // how far it goes, 0 to 1, and how large it is
    far: f32,
    large: f32,
    phase: f32,
    turns: f32,
    form: f32,
    drift: f32,
    own: f32,
}

fn shard(t: Triangle, k: u32) -> Shard {
    var s: Shard;
    seed = mixed(t.index ^ mixed(k + 1u));
    let whole = f32(k) + 1.0 <= t.wanted;
    let chance = random();
    s.there = whole || t.wanted - f32(k) > chance;
    let root = sqrt(random());
    let r = random();
    s.home = t.a * (1.0 - root) + t.b * (root * (1.0 - r)) + t.c * (root * r);
    let from_middle = s.home - params.from_.xyz;
    s.drift = 0.5 + 0.5 * flow(from_middle * 4.0 + vec3<f32>(3.1, 0.7, 1.9)).x;
    s.late = length(from_middle) * 0.3 + (1.0 - s.drift) * 0.16 + random() * 0.14;
    s.lasts = 2.75 + 0.35 * random();
    s.far = random();
    s.large = random();
    s.phase = random();
    // whole turns: each comes home where it left
    s.turns = select(1.0, 2.0, random() > 0.72);
    s.form = random();
    s.own = random();
    return s;
}

struct At {
    place: vec3<f32>,
    // how far along its flight (0 to 1), how far from home (0 to 1), its
    // turn around the resident
    u: f32,
    rise: f32,
    angle: f32,
}

fn turned(v: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec3<f32>(v.x * c - v.y * s, v.x * s + v.y * c, v.z);
}

// Where a shard is at `time`: it bursts off, is swept around the resident in
// a rising whirl, then snaps home, faster and faster.
fn motion(s: Shard, normal: vec3<f32>, time: f32) -> At {
    var at: At;
    let u = clamp((time - s.late) / s.lasts, 0.0, 1.0);
    let burst = 1.0 - pow(1.0 - clamp(u / 0.3, 0.0, 1.0), 3.0);
    let back = clamp((u - 0.56) / 0.4, 0.0, 1.0);
    let rise = burst * (1.0 - back * back * back);
    let angle = TAU * s.turns * smoothstep(0.02, 0.96, u);
    let rel = s.home - eye.middle.xyz;
    let flat_ = rel.xy + normal.xy * 0.05;
    let way = vec3<f32>(flat_ / max(length(flat_), 1e-3), 0.0);
    let out = 0.07 + 0.62 * s.far * s.far * (0.5 + 0.8 * s.drift);
    let wave = sin(angle * 1.0 + rel.z * 3.4 + s.phase * 1.4);
    let up = vec3<f32>(0.0, 0.0, 0.1 * s.far + 0.17 * wave * (0.35 + s.far) + 0.12 * s.drift);
    at.place = eye.middle.xyz + turned(rel + (way * out + normal * 0.06) * rise, angle) + up * rise;
    at.u = u;
    at.rise = rise;
    at.angle = angle;
    return at;
}

// The gift's two colours in broad bands that climb as it turns.
fn tone(s: Shard, place: vec3<f32>, time: f32) -> vec3<f32> {
    let band = 0.5 + 0.5 * sin((place.z - eye.middle.z) * 4.2 - time * 2.6 + s.drift * 2.4);
    let two = mix(params.first.rgb, params.second.rgb, smoothstep(0.15, 0.85, band + (s.own - 0.5) * 0.3));
    // and here and there a rose one, between them
    return mix(two, vec3<f32>(1.0, 0.24, 0.62), smoothstep(0.86, 0.96, s.own) * 0.8);
}

@task
@payload(payload)
@workgroup_size(32)
fn ts_shards(
    @builtin(local_invocation_index) thread: u32,
    @builtin(workgroup_id) group: vec3<u32>,
) -> @builtin(mesh_task_size) vec3<u32> {
    let first = (group.x + group.y * params.counts.z) * TRIANGLES;
    let n = first + thread;
    if n < params.counts.y {
        let t = triangle(n);
        for (var k = 0u; f32(k) < t.wanted; k++) {
            let s = shard(t, k);
            if !s.there || (RIBBONS && !(s.own < 0.055 && s.far > 0.45)) {
                continue;
            }
            let u = (params.from_.w - s.late) / s.lasts;
            if u <= 0.0 || u >= select(1.0, 1.12, RIBBONS) {
                continue;
            }
            payload.shards[atomicAdd(&found, 1u)] = (thread << 8u) | k;
        }
    }
    workgroupBarrier();
    let count = atomicLoad(&found);
    if thread == 0u {
        payload.first = first;
        payload.count = count;
    }
    let each = select(CRYSTALS, RIBBONS_EACH, RIBBONS);
    return vec3<u32>((count + each - 1u) / each, 1u, 1u);
}

struct Corner {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // its light (linear), its own number
    @location(1) @interpolate(flat) light: vec4<f32>,
    // how much of it shows, its glow, across a ribbon (-1 to 1)
    @location(2) state: vec3<f32>,
}
struct Side {
    @builtin(triangle_indices) corners: vec3<u32>,
}
struct Drawn {
    @builtin(vertices) vertices: array<Corner, 160>,
    @builtin(primitives) primitives: array<Side, 192>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}
var<workgroup> drawn: Drawn;

fn corner(world: vec3<f32>, light: vec4<f32>, state: vec3<f32>) -> Corner {
    var c: Corner;
    c.clip = eye.view_proj * vec4<f32>(world, 1.0);
    c.world = world;
    c.light = light;
    c.state = state;
    return c;
}

// A crystal: three corners around, a point at each end.
@mesh(drawn)
@payload(payload)
@workgroup_size(32)
fn ms_crystals(@builtin(local_invocation_index) thread: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let before = group.x * CRYSTALS;
    let count = min(payload.count - before, CRYSTALS);
    if thread == 0u {
        drawn.vertex_count = count * 5u;
        drawn.primitive_count = count * 6u;
    }
    if thread >= count {
        return;
    }
    let which = payload.shards[before + thread];
    let t = triangle(payload.first + (which >> 8u));
    let s = shard(t, which & 0xffu);
    let time = params.from_.w;
    let at = motion(s, t.normal, time);
    // lying on the surface at both ends of its way, tumbling in between
    let tumble = TAU * floor(1.0 + 2.99 * s.phase) * smoothstep(0.0, 0.97, at.u);
    let spin = s.phase * TAU;
    let side = cross(t.normal, t.along);
    let own = t.along * cos(spin) + side * sin(spin);
    let turn = times(about(vec3<f32>(0.0, 0.0, 1.0), at.angle), times(about(own, tumble), standing(own, t.normal)));
    // most are small, a few are not; needles and plates
    let apart = max(params.look.y / 4.0, 1.0);
    let big = s.large * s.large * s.large;
    let grown = smoothstep(0.0, 0.06, at.u) * (1.0 - smoothstep(0.955, 1.0, at.u));
    let size = (0.0045 + 0.021 * big * s.large) * apart * grown * (0.45 + 0.55 * at.rise);
    let long = size * mix(0.55, 2.1, s.form);
    let around = size * mix(1.15, 0.5, s.form);
    // a flash as it breaks off, and as it comes home
    let flash = (1.0 - smoothstep(0.0, 0.16, at.u)) + smoothstep(0.86, 0.95, at.u);
    let light = vec4<f32>(tone(s, at.place, time), s.own);
    let state = vec3<f32>(1.0, flash, 0.0);
    let base = thread * 5u;
    for (var c = 0u; c < 3u; c++) {
        let a = TAU * (f32(c) + 0.35 * sin(s.phase * 40.0 + f32(c) * 2.1)) / 3.0;
        let p = vec3<f32>(cos(a), sin(a), 0.12 * sin(a * 2.0)) * around;
        drawn.vertices[base + c] = corner(at.place + rotated(turn, p), light, state);
    }
    drawn.vertices[base + 3u] = corner(at.place + rotated(turn, vec3<f32>(0.0, 0.0, long)), light, state);
    drawn.vertices[base + 4u] = corner(at.place + rotated(turn, vec3<f32>(0.0, 0.0, -long * 0.6)), light, state);
    let sides = thread * 6u;
    for (var c = 0u; c < 3u; c++) {
        let next = (c + 1u) % 3u;
        drawn.primitives[sides + c].corners = vec3<u32>(base + c, base + next, base + 3u);
        drawn.primitives[sides + 3u + c].corners = vec3<u32>(base + next, base + c, base + 4u);
    }
}

fn rotated(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// The ribbon of light a shard leaves: its own places, a moment ago.
@mesh(drawn)
@payload(payload)
@workgroup_size(32)
fn ms_ribbons(@builtin(local_invocation_index) thread: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let before = group.x * RIBBONS_EACH;
    let count = min(payload.count - before, RIBBONS_EACH);
    if thread == 0u {
        drawn.vertex_count = count * STEPS * 2u;
        drawn.primitive_count = count * (STEPS - 1u) * 2u;
    }
    if thread >= count {
        return;
    }
    let which = payload.shards[before + thread];
    let t = triangle(payload.first + (which >> 8u));
    let s = shard(t, which & 0xffu);
    let time = params.from_.w;
    let base = thread * STEPS * 2u;
    let sides = thread * (STEPS - 1u) * 2u;
    for (var i = 0u; i < STEPS; i++) {
        let along = f32(i) / f32(STEPS - 1u);
        let then = time - along * 0.34;
        let at = motion(s, t.normal, then);
        let ahead = motion(s, t.normal, then + 0.012);
        let way = ahead.place - at.place;
        let across = cross(way, eye.place.xyz - at.place);
        let wide = length(across);
        let shown = (1.0 - along) * (1.0 - along) * smoothstep(0.1, 0.5, at.rise);
        let pixel = distance(eye.place.xyz, at.place) * eye.place.w;
        let reach = max(0.0045 * (1.0 - 0.7 * along), pixel * 0.7);
        let side = select(vec3<f32>(0.0), across / wide * reach, wide > 1e-9);
        let light = vec4<f32>(tone(s, at.place, then), s.own);
        drawn.vertices[base + i * 2u] = corner(at.place + side, light, vec3<f32>(shown, 0.0, 1.0));
        drawn.vertices[base + i * 2u + 1u] = corner(at.place - side, light, vec3<f32>(shown, 0.0, -1.0));
        if i + 1u < STEPS {
            let v = base + i * 2u;
            drawn.primitives[sides + i * 2u].corners = vec3<u32>(v, v + 1u, v + 2u);
            drawn.primitives[sides + i * 2u + 1u].corners = vec3<u32>(v + 2u, v + 1u, v + 3u);
        }
    }
}

// Cut glass with the gift's light in it (premultiplied; its alpha covers).
@fragment
fn fs_crystals(in: Corner) -> @location(0) vec4<f32> {
    let view = normalize(eye.place.xyz - in.world);
    let across = cross(dpdx(in.world), dpdy(in.world));
    var n = across / max(length(across), 1e-12);
    if dot(n, view) < 0.0 { n = -n; }
    let facing = clamp(dot(n, view), 0.0, 1.0);
    let rim = pow(1.0 - facing, 3.0);
    let r = reflect(-view, n);
    let sky = mix(eye.horizon.rgb * 0.55, eye.zenith.rgb, smoothstep(-0.2, 0.8, r.z));
    // the colours of a thin film, turning with the facet
    let film = 0.5 + 0.5 * cos(TAU * (facing * 1.15 + in.light.a + vec3<f32>(0.0, 0.33, 0.67)));
    let light = mix(in.light.rgb, in.light.rgb * 0.5 + film * 0.55, 0.42);
    // the sun, and the gift's own light in their middle, caught by a facet
    let sun = eye.sun.rgb * eye.sun_way.w * pow(max(dot(r, eye.sun_way.xyz), 0.0), 90.0);
    let heart = pow(max(dot(n, normalize(view + normalize(eye.middle.xyz + vec3<f32>(0.0, 0.0, 1.6) - in.world))), 0.0), 48.0);
    let color = light * (0.3 + 1.5 * rim + 2.6 * heart + 2.2 * in.state.y) + sky * (0.12 + 0.5 * rim) + sun * 2.0;
    let cover = clamp(0.5 + 0.4 * rim + 0.3 * heart, 0.0, 0.95);
    return vec4<f32>(color, cover);
}

@fragment
fn fs_ribbons(in: Corner) -> @location(0) vec4<f32> {
    let core = 1.0 - in.state.z * in.state.z;
    return vec4<f32>(in.light.rgb * (core * core * in.state.x * 0.95), 0.0);
}
