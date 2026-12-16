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
fn cloth_contact(p: vec3<f32>, a: vec4<f32>, b: vec4<f32>, side: vec3<f32>, fitted: f32) -> vec3<f32> {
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
        let bias = guide * max(0.15 * radius - dot(side, d), 0.0);
        // At a deep contact keep the fitted side well defined even if
        // two passes round the input to opposite sides of the centre.
        let depth = fitted * (1.0 - smoothstep(0.46 * radius, radius, dist));
        let n = cloth_unit(d + side * max(bias, depth * max(0.63 * radius - dot(side, d), 0.0)), side);
        let contact = center + n * radius;
        // Slide the correction along the tangent plane so a fitted
        // pleat clears a rounded hip without riding up the curve.
        let lift = (contact.z - p.z) * fitted * (1.0 - smoothstep(0.40, 0.85, abs(n.z)));
        return contact + vec3<f32>(n.xy * (lift * n.z / max(dot(n.xy, n.xy), 0.01)), -lift);
    }
    return p;
}

// The local wearer has a 48 x 64 grid of signed front and back
// intersections from the current skinned mesh. Two depths and filtered
// coverage share one word (Depths::finish). A missing ray falls back to the articulated shapes.
// Return the projected position and the part of the front depth
// extended from another cell. Only the latter can be relaxed.
fn cloth_surface(free: vec3<f32>, fallback: vec3<f32>, facing: f32, info: vec4<f32>) -> vec4<f32> {
    let base = u32(info.z);
    let blend = smoothstep(0.28, 0.64, abs(facing)) * info.w;
    if (base == 0u || base + 192u > arrayLength(&skin_binds) || blend < 0.0001) {
        return vec4<f32>(fallback, 0.0);
    }
    let uv = free.yz * 48.0 + vec2<f32>(23.5, 58.0);
    if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(47.0, 63.0))) {
        return vec4<f32>(fallback, 0.0);
    }
    let first = u32(uv.x) + u32(uv.y) * 48u;
    let f = fract(uv);
    var sum = 0.0;
    var weight = 0.0;
    var extension = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let r = first + (k & 1u) + (k >> 1u) * 48u;
        let block = skin_binds[base + r / 16u];
        let m = block.inverse_bind;
        let pair = bitcast<u32>(m[(r >> 2u) & 3u][r & 3u]);
        if (pair != 0u) {
            let encoded = select((pair >> 12u) & 4095u, pair & 4095u, facing > 0.0);
            let coverage = f32((pair >> 24u) - 1u) / 124.0;
            let w = coverage * select(1.0 - f.x, f.x, (k & 1u) != 0u) * select(1.0 - f.y, f.y, k >= 2u);
            sum += w * ((f32(encoded) - 2048.0) * 0.0005);
            // Mirror the slope and fade at the edge of a leg in Depths.
            let sample = (block.joint[(r >> 2u) & 3u] >> (8u * (r & 3u))) & 255u;
            extension += w * f32(sample);
            weight += w;
        }
    }
    let side = sign(facing);
    let clearance = 0.007;
    let gap = sum / max(weight, 0.0001) + clearance - side * free.x;
    let reach = 0.28 + 0.14 * smoothstep(0.14, 0.32, -free.z);
    // Round the onset of contact inside the clearance band. Preserve
    // the full push at the body and zero influence past twice the clearance.
    let feather = max(0.0, clearance - abs(gap));
    let support = clamp(gap, 0.0, reach) + feather * feather / (4.0 * clearance);
    let draped = free + vec3<f32>(side * support, 0.0, 0.0);
    return vec4<f32>(mix(fallback, draped, weight * blend), extension * (0.001 * blend));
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
    var legs = vec2<f32>(0.0);
    if ((flags.x & FLAG_SKINNED) != 0u) {
        var total = 0.0;
        for (var j = 0u; j < 4u; j++) {
            let w = weights[j];
            if (w > 0.0) {
                let b = skin_binds[flags.z + joints[j]];
                if (b.joint.x >= SKELETON_ANCHOR) { return result; }
                let neutral = skin_binds[rest + b.joint.x];
                amount += w * f32(neutral.joint.x);
                legs += w * vec2<f32>(neutral.joint.yz);
                bind += (neutral.inverse_bind * b.inverse_bind) * w;
                total += w;
            }
        }
        if (total < 0.0001) { return result; }
        bind *= 1.0 / total;
        legs /= total;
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
    let cut = skin_binds[grid].inverse_bind[1];
    let split = cut.x;
    if (amount <= 0.0 || drop <= 0.0 || drop > info.x + 0.12 || radius < mix(0.025, 0.005, split) || radius > 0.95 || info.x < 0.08) {
        return result;
    }
    let basis = mat3x3<f32>(pose[0].xyz, pose[1].xyz, pose[2].xyz);
    let origin = pose[3].xyz - eye;
    let fitted = transpose(basis) * (original.xyz - origin);
    let gain = amount * pose[2].w;
    // Retain the wearer's fitted seat higher up. Let the rear panel
    // release below the curve, avoiding a second bulge at the waist.
    let rear = smoothstep(0.30, 0.80, -neutral.x / radius);
    let seat = rear * min(0.065, 0.16 * info.x);
    let back = rear * min(0.075, 0.16 * info.x);
    let motion = smoothstep(seat, cut.y + back, drop);
    let fitted_part = cut.w * (1.0 - smoothstep(cut.z, info.y, drop));
    let release = motion * (1.0 - fitted_part);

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
    // Short pleats retain their fitted position plus the moving part
    // of the simulation. Free panels use the full neutral-space offset.
    var free = mix(fitted, neutral, release) + shift * motion;
    // Blend the two thighs across a continuous front pleat. Some
    // rigs switch all the weight from one leg to the other in one
    // edge. Subtract only that unequal rotation, retaining a common
    // lean and the actual rise of the hips. Contact can still lift it.
    let thigh = legs.x + legs.y;
    if (thigh > 0.0 && fitted_part > 0.0 && radial.x > 0.0 && split == 0.0) {
        let bridge = skin_binds[grid].inverse_bind[2];
        let width = max(0.04, 0.25 * info.y);
        let bias = 0.5 * (legs.x - legs.y);
        let limit = (smoothstep(-width, width, abs(neutral.y)) - 0.5) * thigh;
        let blend = smoothstep(0.10, 0.55, radial.x) * motion * fitted_part * (clamp(bias, -limit, limit) - bias);
        let p = neutral.xz - bridge.zw;
        let difference = vec2<f32>(bridge.y * p.x - bridge.x * p.y, dot(bridge.xy, p));
        free += vec3<f32>(difference.x, 0.0, difference.y) * blend;
    }
    // Only the local garment has a fine grid. Use the same continuous
    // basis for its displacement and both derivatives. A slit carries
    // zero offset outside its panels. Leave fitted pleats close to the rig.
    let detail = skin_binds[grid].inverse_bind[3];
    let base = u32(detail.x);
    let rows = u32(detail.y);
    if (base > 0u && (rows == 17u || rows == 25u) && base + 200u <= arrayLength(&skin_binds)) {
        let scale = vec2f(2.0, f32(rows - 1u) * 0.125);
        let uv = vec2f(u,v) * scale;
        let center = floor(uv + 0.5);
        let f = uv - center;
        let wx = cloth_weights(f.x);
        let wy = cloth_weights(f.y);
        let dx = cloth_slopes(f.x) * scale.x;
        let dy = cloth_slopes(f.y) * scale.y;
        // A small change near a limb axis can flip the exit side of the
        // projection. Let the stable guide choose that side and ease the
        // detail in as the fabric clears the contact patch.
        var gap = 1.0;
        for (var k = 0u; k < 4u; k++) {
            let pair = skin_binds[grid + 37u + k].inverse_bind;
            for (var j = 0u; j < 4u; j += 2u) {
                let cap = pair[j];
                let axis = pair[j+1u] - cap;
                let t = clamp(dot(free - cap.xyz, axis.xyz) / max(dot(axis.xyz, axis.xyz), 1e-8), 0.0, 1.0);
                let nearest = cap + t * axis;
                gap = min(gap, distance(free, nearest.xyz) - nearest.w);
            }
        }
        let strength = detail.z * mix(1.0, 0.48, fitted_part) * smoothstep(-0.026, 0.050, gap);
        var extra = vec3f(0.0);
        for (var y = 0u; y < 3u; y++) {
            let start = 32u * u32(clamp(i32(center.y) + i32(y) - 1, 0, i32(rows)-1));
            for (var x = 0u; x < 3u; x++) {
                let i = start + ((u32(center.x) + x + 31u) & 31u);
                let d = skin_binds[base + i / 4u].inverse_bind[i % 4u].xyz * strength;
                extra += d * (wx[x] * wy[y]);
                around += d * (dx[x] * wy[y]);
                fall += d * (wx[x] * dy[y]);
            }
        }
        free += extra * motion;
    }
    let across = cloth_unit(side + around * (2.54647909 / radius), side);
    let out_dir = cloth_unit(cross(across, vec3<f32>(0.0, 0.0, 1.0) - fall * (8.0 / info.x)), radial);
    if (lighting) {
        let moved = mat3x3<f32>(out_dir, across, cross(out_dir, across));
        let old = mat3x3<f32>(radial, side, vec3<f32>(0.0, 0.0, 1.0));
        result.linear = basis * moved * transpose(old) * mat3x3<f32>(bind[0].xyz, bind[1].xyz, bind[2].xyz);
        result.weight = release * gain;
    }
    // Preserve clearance on the fitted thigh even where the front/back
    // rays miss a side seam. Let the pleat slide along the silhouette.
    let side_fit = 1.0 - smoothstep(0.24, 0.66, abs(radial.x));
    let clearance = mix(-0.004, 0.003, side_fit);
    free += radial * (fitted_part * motion * max(0.0, dot(fitted - free, radial) + clearance));
    // The radius measured halfway down the thigh can be much wider
    // than a fitted waist. Fit just the top of each thigh to the cut.
    var thighs = skin_binds[grid + 37u].inverse_bind;
    if (fitted_part > 0.0) {
        for (var i = 0u; i < 4u; i += 2u) {
            let hip = thighs[i];
            let width = length(neutral.xy - hip.xy) - 0.002;
            thighs[i].w = mix(hip.w, clamp(width, 0.60 * hip.w, hip.w), fitted_part);
        }
    }
    var outside = free;
    // Clearing one leg can push a fold into the other or the seat.
    // Free fabric exits on the first sweep. Only repeat near contacts.
    for (var iter = 0u; iter < 5u; iter++) {
        let start = outside;
        outside = cloth_contact(outside, thighs[0], thighs[1], out_dir, fitted_part);
        outside = cloth_contact(outside, thighs[2], thighs[3], out_dir, fitted_part);
        for (var k = 1u; k < 4u; k++) {
            let pair = skin_binds[grid + 37u + k].inverse_bind;
            outside = cloth_contact(outside, pair[0], pair[1], out_dir, fitted_part);
            outside = cloth_contact(outside, pair[2], pair[3], out_dir, fitted_part);
        }
        let travel = start - outside;
        if (dot(travel, travel) < 1e-8) { break; }
    }
    // Keep the outer edges of an open flap on the same side of the
    // leg as its centre. A closed skirt still wraps around the side.
    let facing = radial.x * (1.0 + 2.0 * split * smoothstep(0.14, 0.24, drop));
    let surface = cloth_surface(free, outside, facing, info);
    outside = surface.xyz;
    if (info.z > 0.0 && fitted_part > 0.0) {
        // The live field spans the whole hip. Do not push an already
        // fitted waist out to the broadest point of every depth sample.
        // Allow for any part of the stride the garment did not follow.
        let contact = outside - free;
        let normal = cloth_unit(contact, radial);
        let side_weight = smoothstep(-0.085, 0.085, neutral.y);
        let hip = mix(thighs[2].xyz, thighs[0].xyz, side_weight);
        let knee = mix(thighs[3].xyz, thighs[1].xyz, side_weight);
        let along = clamp((drop + hip.z) / max(0.04, hip.z - knee.z), 0.0, 1.0);
        let remaining = (knee.xy - hip.xy) * along - (fitted.xy - neutral.xy);
        // A depth ray can include the other leg during a crossing step.
        // Keep pressure local through the fitted region. Sliding across
        // a rounded leg also needs clearance along the changing slope.
        let inward = dot(fitted - free, normal);
        let slide = length(fitted - free - inward * normal);
        let allowance = max(0.0, inward) + motion * (0.005 + slide + max(0.0, dot(remaining, normal.xy)));
        // The front of a closed skirt spans both legs. Use the live
        // surface across each thigh below the waistband. Fade the
        // single-leg limit out with the same angles as cloth_surface
        // so the inside edge of a pleat clears a crossing knee too.
        let front = (1.0 - split) * smoothstep(0.28, 0.64, radial.x) * smoothstep(0.22 * cut.z, 0.52 * cut.z, drop);
        let extra = max(0.0, length(contact) - allowance);
        let centre = smoothstep(0.68, 0.96, radial.x);
        let excess = min(extra, surface.w) * (1.0 - centre);
        outside -= normal * (mix(extra, excess, front) * fitted_part);
    }
    let target_pos = mix(free, outside, smoothstep(0.0, 0.02 + rear * min(0.075, 0.20 * info.x), drop));
    result.pos = original + vec4<f32>(basis * ((target_pos - fitted) * gain), 0.0);
    return result;
}
