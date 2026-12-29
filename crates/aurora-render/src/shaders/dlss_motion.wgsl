// DLSS's inputs (dlss.rs), one pass at the render size.
//
// Motion vectors, one per render pixel, in uv: where the pixel was last
// frame minus where it is, without the jitter. The same source and fallback
// as FSR's (fsr/prepare_inputs.wgsl, load_input_motion_vector), without its
// 3x3 dilation (DLSS dilates itself), and with the normal telling what the
// prepass drew rather than a motion of 0.
//
// The scene's colour made safe as FSR's is (fsr/common.wgsl safe_color,
// #1380): DLSS keeps what it is given in its history.
//
// fs_alpha, a pass of its own at the display size after DLSS drew: the
// scene's alpha (the glow amount, a cut-out photo's coverage) of this frame,
// taken at the nearest render pixel as FSR does (fsr/accumulate.wgsl).
struct U {
    // this frame's unjittered clip space to last frame's (main.motion_reproj)
    reproj: mat4x4<f32>,
    // where the jitter moved the image, in uv
    jitter_uv: vec2<f32>,
    motion_on: f32,
    // fs_depth_motion (metalfx_fg.rs): the near plane over the far one
    // MetalFX is told; 0 for the others
    near_over_far: f32,
};
@group(0) @binding(0) var depth_tex: texture_depth_2d;
// xy: the encoded normal (object.wgsl depth_normal, oct_encode in [0, 1]
// plus 0 or 2 on x), never (0, 0) where the prepass drew: the clear's value
// tells what it left; zw: the pixel's screen motion since the last frame in
// uv, 0 where the prepass drew nothing
@group(0) @binding(1) var motion_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> u: U;
// the scene, HDR, at the render size
@group(0) @binding(3) var color_tex: texture_2d<f32>;
// frame generation's second surface (fs_motion): Ray Reconstruction's depth
// and motion, which hold the avatar impostor cards
@group(0) @binding(4) var card_depth_tex: texture_depth_2d;
@group(0) @binding(5) var card_motion_tex: texture_2d<f32>;

// the largest finite value of a 16-bit float (fsr/common.wgsl FP16_MAX)
const FP16_MAX: f32 = 65504.0;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    let p = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Out(vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(p.x, 1.0 - p.y));
}

struct Inputs {
    @location(0) motion: vec4<f32>,
    @location(1) color: vec4<f32>,
};

@fragment fn fs_main(@builtin(position) pos: vec4<f32>) -> Inputs {
    let c = textureLoad(color_tex, vec2<i32>(pos.xy), 0);
    // an infinite value held at the format's largest, a NaN black
    let rgb = select(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(FP16_MAX)), vec3<f32>(0.0), c.rgb != c.rgb);
    return Inputs(motion_at(pos), vec4<f32>(rgb, c.a));
}

// Frame generation's depth and motion (dlss.rs `FgIn`), the nearer of two
// surfaces at each pixel: the occlusion's depth with every blended face's
// motion, and Ray Reconstruction's copies, the only ones the avatar
// impostor cards are in (no motion of their own there: the camera moves
// them through the card's depth).
struct FgOut {
    @builtin(frag_depth) depth: f32,
    @location(0) motion: vec4<f32>,
};

@fragment fn fs_motion(@builtin(position) pos: vec4<f32>) -> FgOut {
    let p = vec2<i32>(pos.xy);
    let depth = textureLoad(depth_tex, p, 0);
    let card = textureLoad(card_depth_tex, p, 0);
    // (reversed depth: the larger is the nearer)
    if (card > depth) {
        return FgOut(card, motion_of(pos, textureLoad(card_motion_tex, p, 0), card));
    }
    return FgOut(depth, motion_of(pos, textureLoad(motion_tex, p, 0), depth));
}

// MetalFX's frame interpolation (metalfx_fg.rs): the occlusion's depth and
// its motion, in textures of its own, since it reads them after the frame's
// last pass. The depth of a projection that ends at the far plane MetalFX is
// told (the renderer's has none: near / z), 0 from that plane on.
@fragment fn fs_depth_motion(@builtin(position) pos: vec4<f32>) -> FgOut {
    let depth = textureLoad(depth_tex, vec2<i32>(pos.xy), 0);
    let ended = max(depth - u.near_over_far, 0.0) / (1.0 - u.near_over_far);
    return FgOut(ended, motion_at(pos));
}

@fragment fn fs_alpha(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(color_tex));
    let p = clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    return vec4<f32>(0.0, 0.0, 0.0, textureLoad(color_tex, p, 0).a);
}

fn motion_at(pos: vec4<f32>) -> vec4<f32> {
    let p = vec2<i32>(pos.xy);
    return motion_of(pos, textureLoad(motion_tex, p, 0), textureLoad(depth_tex, p, 0));
}

// the motion of a pixel whose prepass texel is `m`, at `depth`
fn motion_of(pos: vec4<f32>, m: vec4<f32>, depth: f32) -> vec4<f32> {
    // what the prepass drew keeps its own motion, an exact 0 included (a
    // face moving with the camera): FSR's test of the motion alone would
    // give it the camera's
    let drawn = any(m.xy != vec2<f32>(0.0));
    if (u.motion_on > 0.5 && depth > 0.0 && drawn) {
        return vec4<f32>(-m.zw, 0.0, 0.0);
    }
    // the camera alone moved the pixel, through its depth
    let uv = pos.xy / vec2<f32>(textureDimensions(depth_tex));
    let cur_uv = uv - u.jitter_uv;
    let ndc = vec2<f32>(cur_uv.x * 2.0 - 1.0, 1.0 - cur_uv.y * 2.0);
    let pp = u.reproj * vec4<f32>(ndc, max(depth, 1e-7), 1.0);
    if (pp.w <= 0.0) {
        return vec4<f32>(0.0);
    }
    let prev_uv = vec2<f32>(pp.x / pp.w * 0.5 + 0.5, 0.5 - pp.y / pp.w * 0.5);
    return vec4<f32>(prev_uv - cur_uv, 0.0, 0.0);
}
