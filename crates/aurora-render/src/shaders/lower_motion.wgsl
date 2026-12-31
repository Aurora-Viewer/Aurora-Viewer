// Same local field for current/previous raster poses, rays and the CPU
// collision skin in soft_surface.rs. Both delays are translations in metres.
const LOWER_MOTION_SLOT: u32 = 12u;

fn lower_flow(z: f32, first: vec2<f32>, second: vec2<f32>) -> vec3<f32> {
    // Continuous upper-to-lower timing. The negative vertical derivative
    // measures shortening, which redistributes volume forward and sideways.
    let u = clamp(0.5 - 0.90 * z, 0.0, 1.0);
    let t = u*u*u * (10.0 + u * (6.0*u - 15.0));
    let drift = (t - 0.22) * first + (0.58*t*t - 0.06) * second;
    let squeeze = (first.y + 1.16*t * second.y) * (27.0*u*u*(1.0-u)*(1.0-u));
    return vec3<f32>(squeeze, drift);
}

fn lower_motion_offset(layers: mat4x4<f32>, zones: mat4x4<f32>, core: mat4x4<f32>,
                       front: vec3<f32>, frame: mat4x4<f32>, p: vec3<f32>, skin: vec2<f32>) -> vec3<f32> {
    if (layers[0].w <= 0.0) {
        return vec3<f32>(0.0);
    }
    var result = vec3<f32>(0.0);
    let belly = zones[2];
    let bd = (p - belly.xyz) * belly.w;
    if (skin.x > 1e-4 && belly.w > 0.0 && dot(bd, bd) < 1.0) {
        let up = layers[0].xyz;
        let side = cross(up, front);
        let x = dot(bd, front);
        let y = dot(bd, side);
        let z = dot(bd, up) - 0.11;
        let q = 1.35*x*x + 1.55*y*y + 2.10*z*z;
        let depth = dot(p - core[1].xyz, front);
        // Anchor the lower seam to the pelvis even at peak compression.
        let height = dot(p - core[2].xyz, frame[1].xyz);
        let w = skin.x * smoothstep(-0.075, 0.0, height) * smoothstep(0.032, 0.105, depth)
              * (1.0 - smoothstep(0.14, 1.0, q));
        if (w > 0.0) {
            let v = lower_flow(z, layers[1].xy, layers[1].zw);
            result = w * (front * (0.50 * (x + 0.38) * v.x) + side * (v.y + 0.42*y*v.x) + up * v.z);
        }
    }
    // The two lobes share a smooth centreline. Interpolate the delays
    // before deforming the surface, so their overlap cannot double the load.
    let d = (p - frame[2].xyz) * core[3].x;
    if (core[3].x > 0.0 && dot(d, d) < 1.96) {
        let side = frame[0].xyz;
        let up = frame[1].xyz;
        let forward = cross(side, up);
        let x = dot(d, forward);
        let mid = dot(d, side);
        let z = dot(d, up) - 0.20;
        let root = sqrt(mid*mid + 0.010);
        let outside = root - 0.35;
        let q = 1.65*(x + 0.23)*(x + 0.23) + 2.05*outside*outside + 1.90*z*z;
        let depth = dot(core[2].xyz - p, forward);
        let w = skin.y * smoothstep(0.045, 0.155, depth) * (1.0 - smoothstep(0.12, 1.0, q));
        if (w > 0.0) {
            let left = smoothstep(-0.24, 0.24, mid);
            let first = mix(layers[2].zw, layers[2].xy, left);
            let second = mix(layers[3].zw, layers[3].xy, left);
            let v = lower_flow(z, first, second);
            let y = outside * mid / root;
            result += w * (forward * (0.50 * (x - 0.17) * v.x) + side * (v.y + 0.42*y*v.x) + up * v.z);
        }
    }
    return result;
}
