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

fn jewelry_pose(tag: u32, p: vec4<f32>, eye: vec3<f32>, left: mat4x4<f32>, right: mat4x4<f32>) -> JewelryPose {
    let keep = JewelryPose(p, vec3<f32>(0.0));
    let kind = tag & 15u;
    var site = left;
    var arm = p.xyz - (left[0].xyz - eye);
    if (kind != 3u) {
        // A known side wins even when the hands cross. A single mesh can
        // include both pieces, in which case use the nearer pivot.
        let other = p.xyz - (right[0].xyz - eye);
        if ((tag & 32u) != 0u || ((tag & 16u) == 0u && dot(other, other) < dot(arm, arm))) {
            site = right;
            arm = other;
        }
    }
    if (site[0].w != JEWELRY_MARK) {
        return keep;
    }
    var q = vec3<f32>(0.0);
    var slide = vec3<f32>(0.0);
    if (kind == 2u) {
        // Lock the post. Blend into the slower pendulum along the drop,
        // then rotate the lever so its length is preserved even at full swing.
        let drop = dot(arm, site[1].xyz);
        let weight = smoothstep(0.004, 0.026, drop);
        q = mix(site[2].xyz, site[3].xyz, smoothstep(0.025, 0.115, drop)) * weight;
    } else if (kind == 3u) {
        // A fixed neckline and a gradual transition to a rigid pendant.
        slide = site[2].xyz * smoothstep(0.020, 0.175, dot(arm, site[1].xyz));
    } else {
        // One rigid transform for all links on the same wrist.
        q = site[3].xyz;
        slide = site[2].xyz;
    }
    let offset = jewelry_rotate(q, arm) - arm + slide;
    return JewelryPose(p + vec4<f32>(offset, 0.0), q);
}
