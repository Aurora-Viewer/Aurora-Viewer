// The flakes a gift lifts off what a resident wears (flakes.rs), placed
// afresh each frame on their triangles as they stand in this one: a thread a
// triangle, as many flakes as its area asks for, each chosen by the
// triangle's own numbers so that it is the same flake from frame to frame.
// Drawn by flakes.wgsl. After flakes_pose.wgsl.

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

@group(0) @binding(8) var<storage, read_write> flakes: array<Flake>;
// a draw's four words, then how many flakes asked for a place
@group(0) @binding(9) var<storage, read_write> args: array<atomic<u32>, 5>;

const MOST_EACH: f32 = 16.0;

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
