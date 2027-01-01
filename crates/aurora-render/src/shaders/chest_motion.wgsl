// Shared by raster (including the previous pose) and ray tracing.
// Keep the CPU collision skin in soft_surface.rs in step with this field.
const CHEST_MOTION_SLOT: u32 = 11u;
// Fixed front contact depths. The two axis w lanes carry left/right pitch.
const SOFT_CHEST_START: f32 = 0.022;
const SOFT_TORSO_START: f32 = 0.025;

fn chest_motion_offset(motion: mat4x4<f32>, zones: mat4x4<f32>, chest: vec3<f32>,
                       axes: mat4x4<f32>, p: vec3<f32>, trunk: f32) -> vec3<f32> {
    if (motion[0].w <= 0.0 || trunk <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let inv = motion[0].w;
    let side = motion[0].xyz;
    let front = axes[0].xyz;
    let up = cross(front, side);
    let depth = dot(p - chest, front);
    let height = dot(p - chest, up) * inv;
    if (depth <= 0.040 || height <= -1.52) {
        return vec3<f32>(0.0);
    }
    // The midpoint follows the posed volumes. Round the distance across
    // the sternum and blend delays instead of summing overlapping lobes.
    let d = (p - motion[1].xyz) * inv;
    let x = dot(d, front);
    let mid = dot(d, side);
    let left = smoothstep(-0.67, 0.67, mid);
    let dz = dot(zones[0].xyz - zones[1].xyz, up) * inv;
    let z = dot(d, up) - (left - 0.5) * dz;
    let root = sqrt(mid * mid + 0.09);
    let outside = root - motion[1].w;
    let q = 0.58 * x * x + 0.78 * outside * outside + 0.76 * z * z;
    if (x <= -0.98 || q >= 3.5) {
        return vec3<f32>(0.0);
    }
    // Anchor the rib boundary to the chest even at the bottom of a step.
    let w = trunk * smoothstep(0.040, 0.118, depth) * smoothstep(-0.98, 0.075, x)
          * (1.0 - smoothstep(0.85, 3.5, q)) * smoothstep(-1.52, -0.28, height);
    let hemi = mid / root;
    let y = outside * hemi;

    // Near the upper attachment the surface leads by a small fraction.
    // The lower and outer curve inherit progressively more of each delay.
    let first = mix(motion[2].zw, motion[2].xy, left);
    let second = mix(motion[3].zw, motion[3].xy, left);
    let outward = 0.36 * hemi;
    let u = clamp(0.5 + 0.4 * (0.29 * x + 0.36 * outside - 0.87 * z - 0.10), 0.0, 1.0);
    let t = u * u * u * (10.0 + u * (6.0 * u - 15.0));
    let drift = (1.02 * t - 0.28) * first + (0.67 * t * t - 0.08) * second;

    // Estimate the local shortening from the derivative of that blend.
    // Share it between depth and width. The quintic keeps both the drift
    // and its derivative smooth at the ends, including at a reversal.
    let slope = (1.02 * first + 1.34 * t * second) * (12.0 * u * u * (1.0 - u) * (1.0 - u));
    let compression = 0.87 * slope.y - outward * slope.x;
    let forward = w * (0.58 * (x + 0.22) * compression);
    let across = w * (drift.x + 0.42 * y * compression);
    let vertical = w * drift.y;

    // Pitch the displaced surface around the fitted lateral axis. Rotate
    // the lever through an arc, fading the angle towards the ribs and seams.
    let pitch = mix(axes[1].w, axes[0].w, left);
    let arm_x = x - 0.10 + inv * forward;
    let arm_z = z - 0.16 + inv * vertical;
    let half_tan = w * pitch / (1.0 + 0.90 * arm_z * arm_z);
    let arc = 2.0 * half_tan / (inv * (1.0 + half_tan * half_tan));
    return front * (forward - arc * (arm_z + half_tan * arm_x))
         + side * across
         + up * (vertical + arc * (arm_x - half_tan * arm_z));
}
