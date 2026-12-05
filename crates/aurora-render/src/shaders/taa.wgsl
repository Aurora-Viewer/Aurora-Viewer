// Temporal anti-aliasing: reprojection through each pixel's motion (the
// depth prepass's and the blended faces', motion_history.rs) or, for the
// sky, the water and what did not move, through the camera;
// 3x3 neighbourhood clamp.

@group(0) @binding(0) var cur_tex: texture_2d<f32>;
// the prepass's depth with the blended faces covered from 10 % drawn over
// it (renderer.rs `fsr_blend_normal`), the surface `motion_tex` is of
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var hist_tex: texture_2d<f32>;
@group(0) @binding(3) var lin: sampler;

// `reproj` takes this frame's clip space, without the jitter, to the last
// frame's (renderer.rs `taa_uniform`, FSR's `motion_reproj`): the static path
// unprojects where the jittered sample really was and moves the pixel by the
// camera alone, so a still pixel reads its own history (#3649).
struct TaaParams {
    reproj: mat4x4<f32>,
    params: vec4<f32>, // x reset, y current weight, z width, w height
    // x: 1 when the motion vectors move the history (AURORA_TAA_MOTION);
    // yz: where the jitter moved the image, in uv (y down)
    motion: vec4<f32>,
};
@group(0) @binding(4) var<uniform> taa: TaaParams;
// xy: the mesh normal (GTAO's), zw: the pixel's screen motion since the
// last frame in uv, without the jitter (object.wgsl depth_normal); 0
// where neither the prepass nor a blended face drew
@group(0) @binding(5) var motion_tex: texture_2d<f32>;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_taa(@builtin(vertex_index) vi: u32) -> Out {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: Out;
    o.clip = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, 1.0 - y);
    return o;
}

// Reduce HDR fireflies in the blend. An infinite input is held at the
// largest value of the format (inf / (1 + inf) would be a NaN) and a NaN
// counts as black: kept, either would stay in the history and leak into
// every neighbour's clamp until the whole image is lost (#1380).
fn tm(c_in: vec3<f32>) -> vec3<f32> {
    let c = select(min(c_in, vec3<f32>(65504.0)), vec3<f32>(0.0), c_in != c_in);
    return c / (1.0 + max(c.r, max(c.g, c.b)));
}

fn itm(c: vec3<f32>) -> vec3<f32> {
    return c / max(1.0 - max(c.r, max(c.g, c.b)), 1e-4);
}

@fragment
fn fs_taa(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(cur_tex));
    let px = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), size - vec2<i32>(1));
    let cur = textureLoad(cur_tex, px, 0);
    // alpha: glow amount of the current frame, not reprojected
    let glow = cur.a;
    let c = tm(cur.rgb);
    var mn = c;
    var mx = c;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(px + vec2<i32>(dx, dy), vec2<i32>(0), size - vec2<i32>(1));
            let s = tm(textureLoad(cur_tex, q, 0).rgb);
            mn = min(mn, s);
            mx = max(mx, s);
        }
    }
    if (taa.params.x > 0.5) {
        return vec4<f32>(itm(c), glow);
    }
    // reverse-Z: 0 is infinitely far
    let depth = textureLoad(depth_tex, px, 0);
    let motion = textureLoad(motion_tex, px, 0).zw;
    var puv: vec2<f32>;
    if (taa.motion.x > 0.5 && depth > 0.0 && any(motion != vec2<f32>(0.0))) {
        // what the prepass or a blended face drew moved by its own motion,
        // the camera's included: avatars, animesh, moving objects and
        // blended hair keep their history
        puv = in.uv - motion;
    } else {
        // the sky, what only the main pass drew (water: the prepass left
        // its motion cleared) and what did not move: the camera alone,
        // through the depth, from where the jittered sample was (as FSR's
        // camera_motion, fsr/prepare_inputs.wgsl)
        let cur_uv = in.uv - taa.motion.yz;
        let ndc = vec2<f32>(cur_uv.x * 2.0 - 1.0, 1.0 - cur_uv.y * 2.0);
        let pp = taa.reproj * vec4<f32>(ndc, max(depth, 1e-7), 1.0);
        if (pp.w <= 0.0) {
            return vec4<f32>(itm(c), glow);
        }
        let pn = pp.xy / pp.w;
        puv = in.uv + vec2<f32>(pn.x * 0.5 + 0.5, 0.5 - pn.y * 0.5) - cur_uv;
    }
    if (puv.x < 0.0 || puv.y < 0.0 || puv.x > 1.0 || puv.y > 1.0) {
        return vec4<f32>(itm(c), glow);
    }
    var h = tm(textureSampleLevel(hist_tex, lin, puv, 0.0).rgb);
    h = clamp(h, mn, mx);
    let blended = mix(h, c, taa.params.y);
    return vec4<f32>(itm(blended), glow);
}
