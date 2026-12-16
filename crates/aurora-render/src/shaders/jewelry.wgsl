// Shared by raster passes, the previous pose for motion vectors and ray tracing.
// Five world-space frames per wearer: left/right ear, neck, left/right wrist.
const AVATAR_JEWELRY: u32 = 368u;
const JEWELRY_MARK: f32 = -5.0;

struct JewelryPose {
    pos: vec4<f32>,
    rotation: vec3<f32>, // vector part of a unit quaternion with positive w
}

fn jewelry_rotate(q: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let twice = 2.0 * cross(q, v);
    return v + sqrt(max(0.0, 1.0 - dot(q, q))) * twice + cross(q, twice);
}

fn jewelry_first(tag: u32, palette_index: u32) -> u32 {
    let kind = tag & 15u;
    return palette_index - palette_index % PALETTE_STRIDE + AVATAR_JEWELRY + min(3u, (kind - 2u) * 2u);
}

// For a fitted earring, pins are 10-bit millimetre offsets from the
// standard ear. Reconstruct in the current (or previous) head frame.
fn jewelry_pin(frame_data: mat4x4<f32>, word: u32) -> vec3<f32> {
    if (word == 0u) {
        return vec3<f32>(0.0);
    }
    let mm = vec3<u32>(word, word >> 10u, word >> 20u) & vec3<u32>(1023u);
    let local = (vec3<f32>(mm) - vec3<f32>(512.0)) * 0.001;
    let up = -frame_data[1].xyz;
    let side = vec3<f32>(frame_data[1].w, frame_data[2].w, frame_data[3].w);
    return cross(side, up) * local.x + side * local.y + up * local.z;
}

fn jewelry_pose(ident: vec4<u32>, p: vec4<f32>, eye: vec3<f32>, left: mat4x4<f32>, right: mat4x4<f32>) -> JewelryPose {
    let tag = ident.w;
    let keep = JewelryPose(p, vec3<f32>(0.0));
    let kind = tag & 15u;
    var site = left;
    var hoop_mm = (tag >> 8u) & 255u;
    var arm = p.xyz - (left[0].xyz - eye);
    if (kind != 3u) {
        // A known side wins even when the hands cross. A single mesh can
        // include both pieces, in which case use the nearer pivot.
        var other = p.xyz - (right[0].xyz - eye);
        if (kind == 2u) {
            arm -= jewelry_pin(left, ident.y);
            other -= jewelry_pin(right, ident.z);
        }
        if ((tag & 32u) != 0u || ((tag & 16u) == 0u && dot(other, other) < dot(arm, arm))) {
            site = right;
            hoop_mm = (tag >> 16u) & 255u;
            arm = other;
        }
    }
    if (site[0].w != JEWELRY_MARK) {
        return keep;
    }
    var q = vec3<f32>(0.0);
    var slide = vec3<f32>(0.0);
    if (kind == 2u) {
        // Use the same pendulums and fitted pin. For a hoop every point
        // takes the lower rim's angle so the entire ring rotates rigidly.
        let drop = select(dot(arm, site[1].xyz), f32(hoop_mm) * 0.001, hoop_mm != 0u);
        let weight = smoothstep(0.002, 0.014, drop);
        q = mix(site[2].xyz, site[3].xyz, smoothstep(0.015, 0.085, drop)) * weight;
    } else if (kind == 3u) {
        // Keep the collar still. Short chains can drape outward as well
        // as down. Long pendants move as a unit below the transition.
        let drop = dot(arm, site[1].xyz);
        let radius = length(arm - site[1].xyz * drop);
        let radial = 0.5 * smoothstep(0.065, 0.155, radius) * smoothstep(-0.040, 0.035, drop);
        slide = site[2].xyz * max(radial, smoothstep(0.005, 0.120, drop));
        // Swing the free length toward gravity, accounting for the
        // incline already modelled between the throat and the pendant.
        // The same hinge and angle apply to every link of this necklace.
        if (site[3].w > 0.00001) {
            let down = site[1].xyz;
            let forward = site[3].xyz;
            let front = dot(arm, forward);
            let fitted = ident.y != 0u;
            let throat = select(0.065, f32(ident.y) * 0.001, fitted);
            let incline = select(0.32, f32(ident.z) * 0.001, fitted);
            let swing = max(site[3].w - site[2].w * incline, 0.0);
            let free = smoothstep(0.005, 0.035, front) * smoothstep(0.005, 0.025, drop);
            let tangent = down * cos(incline) + forward * sin(incline);
            let normal = forward * cos(incline) - down * sin(incline);
            let hinge = forward * throat + down * 0.040;

            // Wrap 5 cm of chain around a circular arc of constant
            // length. Beyond it the pendant gets one rigid transform.
            // The chord uses the half-angle to stay stable near rest.
            let span = 0.050;
            let arc = clamp(dot(arm - hinge, tangent) + span * 0.5, 0.0, span);
            let half_angle = (0.5 * swing * free) * (arc / span);
            if (half_angle > 0.0) {
                let sn = sin(half_angle);
                let chord = arc * select(1.0, sn / max(half_angle, 0.00001), half_angle > 0.00001);
                arm -= hinge + tangent * (arc - span * 0.5);
                q = cross(down, forward) * sn;
                slide += (tangent * cos(half_angle) + normal * sn) * chord - tangent * arc;
            }
        }
    } else {
        // One rigid transform for all links on the same wrist.
        q = site[3].xyz;
        slide = site[2].xyz;
    }
    let offset = jewelry_rotate(q, arm) - arm + slide;
    return JewelryPose(p + vec4<f32>(offset, 0.0), q);
}
