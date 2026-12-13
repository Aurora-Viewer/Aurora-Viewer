// Shared by the current, previous, shadow and ray poses. A worn mesh
// keeps its original rig for the bodice and waist. Below that transition
// the weights sample the *neutral* shape only, never animated leg rotations.
const AVATAR_CLOTH: u32 = 373u;
const AVATAR_CLOTH_MARK: f32 = -6.0;
const CLOTH_TAG: u32 = 5u;

struct ClothPose {
    pos: vec4<f32>,
    linear: mat3x3<f32>,
    weight: f32,
}

fn cloth_slot(flags: vec4<u32>) -> u32 {
    return flags.y - flags.y % PALETTE_STRIDE + AVATAR_CLOTH;
}

fn cloth_unit(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let n = dot(v, v);
    return select(fallback, v * inverseSqrt(max(n, 1e-10)), n > 1e-10);
}

fn cloth_weights(t: f32) -> vec3<f32> {
    return vec3<f32>(0.5 * (0.5 - t) * (0.5 - t), 0.75 - t*t, 0.5 * (0.5 + t) * (0.5 + t));
}

fn cloth_slopes(t: f32) -> vec3<f32> {
    return vec3<f32>(t - 0.5, -2.0 * t, 0.5 + t);
}

// The constraints keep the guides outside. This second, per-vertex
// test catches the inside of a fold or the span between adjacent guides.
fn cloth_contact(p: vec3<f32>, a: vec4<f32>, b: vec4<f32>, side: vec3<f32>) -> vec3<f32> {
    let ab = b.xyz - a.xyz;
    let t = clamp(dot(p - a.xyz, ab) / max(dot(ab, ab), 1e-8), 0.0, 1.0);
    let center = a.xyz + t * ab;
    let radius = mix(a.w, b.w, t) + 0.005;
    let d = p - center;
    if (dot(d, d) < radius * radius) {
        // Bias only deep penetrations. At the surface a tiny difference
        // in camera-relative precision must not change the contact side.
        let dist = length(d);
        let guide = 1.0 - smoothstep(0.05 * radius, 0.65 * radius, dist);
        let n = cloth_unit(d + side * (guide * max(0.15 * radius - dot(side, d), 0.0)), side);
        return center + n * radius;
    }
    return p;
}

fn cloth_pose(flags: vec4<u32>, vp: vec4<f32>, original: vec4<f32>, model: mat4x4<f32>,
              joints: vec4<u32>, weights: vec4<f32>, pose: mat4x4<f32>, eye: vec3<f32>, lighting: bool) -> ClothPose {
    var result: ClothPose;
    result.pos = original;
    if (pose[3].w != AVATAR_CLOTH_MARK || pose[2].w <= 0.0) { return result; }
    let rest = u32(pose[0].w);
    let grid = u32(pose[1].w);
    if (rest == 0u || grid < rest + 256u || grid + 40u >= arrayLength(&skin_binds)) { return result; }
    var bind: mat4x4<f32>;
    var amount = 0.0;
    if ((flags.x & FLAG_SKINNED) != 0u) {
        var total = 0.0;
        for (var j = 0u; j < 4u; j++) {
            let w = weights[j];
            if (w > 0.0) {
                let b = skin_binds[flags.z + joints[j]];
                if (b.joint.x >= SKELETON_ANCHOR) { return result; }
                let neutral = skin_binds[rest + b.joint.x];
                amount += w * f32(neutral.joint.x);
                bind += (neutral.inverse_bind * b.inverse_bind) * w;
                total += w;
            }
        }
        if (total < 0.0001) { return result; }
        bind *= 1.0 / total;
        amount = smoothstep(0.45, 0.95, amount / total);
    } else {
        let slot = flags.y % PALETTE_STRIDE;
        if (slot <= SKELETON_ANCHOR || slot >= 256u) { return result; }
        bind = skin_binds[rest + slot].inverse_bind * model;
        amount = 1.0;
    }
    let neutral = (bind * vp).xyz;
    let drop = -neutral.z;
    let radius = length(neutral.xy);
    let info = skin_binds[grid].inverse_bind[0];
    if (amount <= 0.0 || drop <= 0.0 || drop > info.x + 0.12 || radius < 0.025 || radius > 0.95 || info.x < 0.08) {
        return result;
    }
    let basis = mat3x3<f32>(pose[0].xyz, pose[1].xyz, pose[2].xyz);
    let origin = pose[3].xyz - eye;
    let fitted = transpose(basis) * (original.xyz - origin);
    let gain = amount * pose[2].w;
    let release = smoothstep(0.0, info.y, drop);

    // A periodic quadratic spline of the simulated *offsets*. Positions
    // in an authored pleat remain distinct, even across material seams.
    let radial = vec3<f32>(neutral.xy / radius, 0.0);
    let side = vec3<f32>(-radial.y, radial.x, 0.0);
    let u = atan2(radial.y, radial.x) * 2.54647909 + 16.0;
    let v = min(8.0, drop * (8.0 / info.x));
    let col = u32(floor(u + 0.5));
    let row = i32(floor(v + 0.5));
    let a = u - f32(col);
    let b = v - f32(row);
    let wu = cloth_weights(a);
    let wv = cloth_weights(b);
    let du = cloth_slopes(a);
    let dv = cloth_slopes(b);
    var shift = vec3<f32>(0.0);
    var around = vec3<f32>(0.0);
    var fall = vec3<f32>(0.0);
    for (var y = 0u; y < 3u; y++) {
        let start = 16u * u32(clamp(row + i32(y) - 1, 0, 8));
        for (var x = 0u; x < 3u; x++) {
            let i = start + ((col + x + 15u) & 15u);
            let delta = skin_binds[grid + 1u + i / 4u].inverse_bind[i % 4u].xyz;
            shift += delta * (wu[x] * wv[y]);
            around += delta * (du[x] * wv[y]);
            fall += delta * (wu[x] * dv[y]);
        }
    }
    let across = cloth_unit(side + around * (2.54647909 / radius), side);
    let out_dir = cloth_unit(cross(across, vec3<f32>(0.0, 0.0, 1.0) - fall * (8.0 / info.x)), radial);
    if (lighting) {
        let moved = mat3x3<f32>(out_dir, across, cross(out_dir, across));
        let old = mat3x3<f32>(radial, side, vec3<f32>(0.0, 0.0, 1.0));
        result.linear = basis * moved * transpose(old) * mat3x3<f32>(bind[0].xyz, bind[1].xyz, bind[2].xyz);
        result.weight = release * gain;
    }
    let free = mix(fitted, neutral + shift, release);
    var outside = free;
    // Clearing one leg can push a fold into the other or the seat.
    // Free fabric exits on the first sweep. Only repeat near contacts.
    for (var iter = 0u; iter < 5u; iter++) {
        let start = outside;
        for (var k = 0u; k < 4u; k++) {
            let pair = skin_binds[grid + 37u + k].inverse_bind;
            outside = cloth_contact(outside, pair[0], pair[1], out_dir);
            outside = cloth_contact(outside, pair[2], pair[3], out_dir);
        }
        let travel = start - outside;
        if (dot(travel, travel) < 1e-8) { break; }
    }
    let target_pos = mix(free, outside, smoothstep(0.0, 0.02, drop));
    result.pos = original + vec4<f32>(basis * ((target_pos - fitted) * gain), 0.0);
    return result;
}
