// Temporal anti-aliasing: reprojection through each pixel's motion (the
// depth prepass's and the blended faces', motion_history.rs) or, for the
// sky, the water and what did not move, through the camera;
// 3x3 neighbourhood clamp. The frame's colour is the 3x3 pixels' weighed by
// how near each one's jittered sample fell to the pixel's centre, and the
// clamp reaches further where nothing moved: a highlight thinner than a
// pixel, which only some of the jitter's positions sample, no longer comes
// and goes with them.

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

// How fast a pixel's weight falls with the square of its sample's distance
// to the centre, in pixels: the Gaussian close to the Blackman-Harris
// window a temporal anti-aliasing weighs a frame's samples with. A sample
// that fell at the edge of its pixel says as much of the neighbour it
// borders, and a line thinner than a pixel then weighs the same whichever
// of the two the jitter put it in.
const SAMPLE_FALLOFF: f32 = 2.29;
// How far past the 3x3 pixels' own range the history may stand where the
// pixel did not move, in their standard deviations. A line thinner than a
// pixel is in the frame's samples at some of the jitter's positions only;
// at the others the history that held it stood outside the range, was
// brought into it and the line went out, to come back with the next sample
// that met it (a polished rim against a dark body sparkled). The reach
// grows with the contrast around the pixel alone, so a flat surface whose
// light changed still drops its history at once, and it is none where the
// pixel moved by half a pixel or more: what moves leaves no trail.
const STILL_SIGMA: f32 = 3.0;
// The share of a still pixel's own change since the history that each of
// the four pixels beside it must show too for the change to be the
// image's: a texture's next frame, a screen's, a light switched on. From
// the first the reach narrows and at the second it is none, so the new
// image is not held back by the old one (the cells of a flipbook kept the
// last one's shading along their borders for two frames). A line thinner
// than a pixel, as an edge, leaves at least one of the four as it was.
const AREA_CHANGE: vec2<f32> = vec2<f32>(0.25, 0.75);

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
    var sum = vec3<f32>(0.0);
    var squares = vec3<f32>(0.0);
    var near = vec3<f32>(0.0);
    var weight = 0.0;
    // the four pixels beside this one, for `AREA_CHANGE` (kept as plain locals
    // rather than dynamically indexed var arrays, which spill to thread-private
    // memory on Apple GPUs)
    var b_top = vec3<f32>(0.0);
    var b_left = vec3<f32>(0.0);
    var b_right = vec3<f32>(0.0);
    var b_bot = vec3<f32>(0.0);
    // where the jitter put each pixel's sample, in pixels from its centre
    // (`taa.motion.yz` is where it moved the image, in uv)
    let jitter = taa.motion.yz * taa.params.zw;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(px + vec2<i32>(dx, dy), vec2<i32>(0), size - vec2<i32>(1));
            let s = tm(textureLoad(cur_tex, q, 0).rgb);
            mn = min(mn, s);
            mx = max(mx, s);
            sum += s;
            squares += s * s;
            let d = vec2<f32>(f32(dx), f32(dy)) - jitter;
            let w = exp(-SAMPLE_FALLOFF * dot(d, d));
            near += s * w;
            weight += w;
            if (dx == 0 && dy == -1) {
                b_top = s;
            } else if (dx == -1 && dy == 0) {
                b_left = s;
            } else if (dx == 1 && dy == 0) {
                b_right = s;
            } else if (dx == 0 && dy == 1) {
                b_bot = s;
            }
        }
    }
    // (what a pixel without a history shows too, so that it has the grain
    // of those around it and of the frames that follow)
    let now = near / weight;
    if (taa.params.x > 0.5) {
        return vec4<f32>(itm(now), glow);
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
            return vec4<f32>(itm(now), glow);
        }
        let pn = pp.xy / pp.w;
        puv = in.uv + vec2<f32>(pn.x * 0.5 + 0.5, 0.5 - pn.y * 0.5) - cur_uv;
    }
    if (puv.x < 0.0 || puv.y < 0.0 || puv.x > 1.0 || puv.y > 1.0) {
        return vec4<f32>(itm(now), glow);
    }
    var h = tm(textureSampleLevel(hist_tex, lin, puv, 0.0).rgb);
    let mean = sum / 9.0;
    let spread = sqrt(max(squares / 9.0 - mean * mean, vec3<f32>(0.0)));
    let moved = length((puv - in.uv) * taa.params.zw);
    var reach = spread * (STILL_SIGMA * (1.0 - clamp(moved * 2.0, 0.0, 1.0)));
    if (any(reach > vec3<f32>(0.0)) && (any(h < mn) || any(h > mx))) {
        let inv_size = vec2<f32>(1.0) / taa.params.zw;
        let c0 = abs(tm(textureSampleLevel(hist_tex, lin, puv + vec2<f32>(0.0, -inv_size.y), 0.0).rgb) - b_top);
        let c1 = abs(tm(textureSampleLevel(hist_tex, lin, puv + vec2<f32>(-inv_size.x, 0.0), 0.0).rgb) - b_left);
        let c2 = abs(tm(textureSampleLevel(hist_tex, lin, puv + vec2<f32>(inv_size.x, 0.0), 0.0).rgb) - b_right);
        let c3 = abs(tm(textureSampleLevel(hist_tex, lin, puv + vec2<f32>(0.0, inv_size.y), 0.0).rgb) - b_bot);
        var around = max(c0.r, max(c0.g, c0.b));
        around = min(around, max(c1.r, max(c1.g, c1.b)));
        around = min(around, max(c2.r, max(c2.g, c2.b)));
        around = min(around, max(c3.r, max(c3.g, c3.b)));
        let change = abs(h - c);
        let own = max(change.r, max(change.g, change.b));
        reach *= 1.0 - smoothstep(AREA_CHANGE.x, AREA_CHANGE.y, around / max(own, 1e-4));
    }
    h = clamp(h, min(mn, mean - reach), max(mx, mean + reach));
    let blended = mix(h, now, taa.params.y);
    return vec4<f32>(itm(blended), glow);
}
