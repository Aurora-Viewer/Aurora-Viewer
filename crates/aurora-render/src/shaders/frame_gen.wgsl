// FSR frame generation's interpolation: AMD FidelityFX Frame Interpolation 1.1.3,
// ported to WGSL from the FidelityFX SDK 1.1.4
// (sdk/include/FidelityFX/gpu/frameinterpolation/; Copyright (C) 2024
// Advanced Micro Devices, Inc., MIT licence, see NOTICE.md and
// shaders/fsr/LICENSE-FidelityFX.txt).
//
// Each SDK pass is one compute entry point here (8 x 8 threads, one pixel
// a thread, as the SDK's). Differences, forced by WGSL or chosen for the
// prototype:
// - the scattered writes with InterlockedMax (the reconstructed depths and
//   the game motion vector field) go to storage buffers of atomics, one u32
//   a pixel; the dilated depth is a buffer too (r32float is not filterable
//   everywhere, and only loads read it);
// - the two inpainting pyramids (single pass downsampler) become one
//   dispatch per level, each reducing the level above, with the SDK's
//   SpdReduce4 of each pyramid;
// - the pyramids are two textures (the SDK reuses one between the game
//   vector field and the colour);
// - the optical flow (frame_gen_flow.wgsl) can be left out
//   (`AURORA_FG_PROTO_FLOW=0`): its vector field is then zero, so the colour
//   it gives is the two frames at the same pixel (what the SDK draws while
//   the optical flow is off);
// - no HUD-less input (the frames are taken before the name tags, HUDs and
//   windows), no distortion field, the interpolation rectangle is the whole
//   frame, f32 everywhere;
// - the motion's own input (`prepare`, `compose`): Aurora's prepass motion
//   with the camera's motion where it wrote none, as the FSR port does.
//
// Conventions as FSR's: motion in uv, previous = uv + motion; reverse-Z
// depth with an infinite far plane (depth 0 is the sky); the frames hold
// the window's 8-bit sRGB-encoded values, interpolated as they are (the
// SDK's backbuffer transfer function 0).

struct Fg {
    // current camera to the previous one, without the jitter (the camera's
    // own motion where the prepass wrote none)
    reproj: mat4x4<f32>,
    render_size: vec2<i32>,
    display_size: vec2<i32>,
    // view depth z = y / (depth - x); z, w: tan of the half fields of view
    device_to_view: vec4<f32>,
    // in pixels, y down
    jitter: vec2<f32>,
    tan_half_fov: f32,
    // interpolations since the last reset (the SDK's counter)
    frame_index: u32,
    motion_on: u32,
    mv_levels: i32,
    color_levels: i32,
    of_on: u32,
    // the optical flow's vectors (8 x 8 blocks, rounded up), and its vector
    // field (rounded down: GetOpticalFlowSize)
    of_tex_size: vec2<i32>,
    of_field_size: vec2<i32>,
    // AURORA_FG_PROTO_DEBUG: 1 the optical flow's field, 2 the game's
    // (inpainted), 3 the disocclusion; as colours instead of the frame
    debug: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};

struct Level {
    src_size: vec2<i32>,
    dst_size: vec2<i32>,
};

@group(0) @binding(0) var<uniform> fg: Fg;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
// zw: the pixel's screen motion since the last frame in uv, without the
// jitter (object.wgsl depth_normal); 0 where the prepass drew nothing
@group(0) @binding(3) var motion_tex: texture_2d<f32>;
@group(0) @binding(4) var prev_color: texture_2d<f32>;
@group(0) @binding(5) var cur_color: texture_2d<f32>;
// the frame before's dilated motion (`compose`)
@group(0) @binding(6) var old_motion: texture_2d<f32>;
@group(0) @binding(7) var<uniform> level: Level;
@group(0) @binding(10) var<storage, read_write> dd_out: array<f32>;
@group(0) @binding(11) var dm_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(12) var dm_in: texture_2d<f32>;
@group(0) @binding(13) var pair_out: texture_storage_2d<rgba16float, write>;
// the motion the interpolation follows: this frame's, or two frames'
@group(0) @binding(14) var fg_motion: texture_2d<f32>;
@group(0) @binding(15) var<storage, read> dd: array<f32>;
@group(0) @binding(20) var<storage, read_write> rec_prev_rw: array<atomic<u32>>;
@group(0) @binding(21) var<storage, read_write> rec_interp_rw: array<atomic<u32>>;
@group(0) @binding(22) var<storage, read_write> field_x_rw: array<atomic<u32>>;
@group(0) @binding(23) var<storage, read_write> field_y_rw: array<atomic<u32>>;
@group(0) @binding(24) var<storage, read> field_x: array<u32>;
@group(0) @binding(25) var<storage, read> field_y: array<u32>;
@group(0) @binding(26) var<storage, read> rec_interp: array<u32>;
@group(0) @binding(27) var<storage, read> rec_prev: array<u32>;
@group(0) @binding(30) var pyr_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(31) var pyr_in: texture_2d<f32>;
@group(0) @binding(32) var mv_pyr: texture_2d<f32>;
@group(0) @binding(33) var disocc_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(34) var disocc: texture_2d<f32>;
@group(0) @binding(35) var out_rw: texture_storage_2d<rgba16float, write>;
@group(0) @binding(36) var out_tex: texture_2d<f32>;
@group(0) @binding(37) var col_pyr: texture_2d<f32>;
@group(0) @binding(38) var final_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(40) var<storage, read> of_field_x: array<u32>;
@group(0) @binding(41) var<storage, read> of_field_y: array<u32>;
@group(0) @binding(42) var<storage, read_write> of_field_x_rw: array<atomic<u32>>;
@group(0) @binding(43) var<storage, read_write> of_field_y_rw: array<atomic<u32>>;
// the optical flow's vectors, in pixels (previous = pixel + vector)
@group(0) @binding(44) var<storage, read> of_vectors: array<vec2<i32>>;

const EPSILON: f32 = 1e-3;
const RECONSTRUCTED_DEPTH_BILINEAR_WEIGHT_THRESHOLD: f32 = 1e-3;

// ---- ffx_frameinterpolation_common.h

fn linear_from_srgb(v: vec3<f32>) -> vec3<f32> {
    return select(pow(v / 1.055 + 0.055 / 1.055, vec3<f32>(2.4)), v / 12.92, v < vec3<f32>(0.04045));
}

fn raw_to_luminance(raw: vec3<f32>) -> f32 {
    return dot(linear_from_srgb(raw), vec3<f32>(0.2126, 0.7152, 0.0722));
}

struct Bilinear {
    base: vec2<i32>,
    weights: vec4<f32>,
};

const BILINEAR_OFFSETS = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));

fn bilinear(uv: vec2<f32>, size: vec2<i32>) -> Bilinear {
    let px = uv * vec2<f32>(size) - 0.5;
    let f = fract(px);
    var b: Bilinear;
    b.base = vec2<i32>(floor(px));
    b.weights = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    return b;
}

fn view_depth(device_depth: f32) -> f32 {
    return fg.device_to_view.y / (device_depth - fg.device_to_view.x);
}

fn view_position(px: vec2<i32>, size: vec2<i32>, device_depth: f32) -> vec3<f32> {
    let z = view_depth(device_depth);
    let ndc = vec2<f32>(px) / vec2<f32>(size) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return vec3<f32>(fg.device_to_view.z * ndc.x * z, fg.device_to_view.w * ndc.y * z, z);
}

fn on_screen(p: vec2<i32>, size: vec2<i32>) -> bool {
    return all(vec2<u32>(p) < vec2<u32>(size));
}

fn uv_inside(uv: vec2<f32>) -> bool {
    return uv.x > 0.0 && uv.x < 1.0 && uv.y > 0.0 && uv.y < 1.0;
}

fn min_divided_by_max(a: f32, b: f32) -> f32 {
    let m = max(a, b);
    return select(0.0, min(a, b) / m, m != 0.0);
}

fn normalized_dot3(a: vec3<f32>, b: vec3<f32>) -> f32 {
    let m = max(length(a), length(b));
    return select(1.0, dot(a / m, b / m), m > 0.0);
}

fn render_index(p: vec2<i32>) -> u32 {
    return u32(p.y * fg.render_size.x + p.x);
}

// the motion vector field's entries: a 16-bit float coefficient, the
// priorities and the primary bit above it (max wins)
const PRIORITY_LOW_MAX: u32 = 31u;
const PRIORITY_HIGH_MAX: u32 = 1023u;
const PRIORITY_LOW_OFFSET: u32 = 16u;
const PRIORITY_HIGH_OFFSET: u32 = 21u;
const PRIMARY_BIT: u32 = 0x80000000u;

struct Vfe {
    mv: vec2<f32>,
    high: f32,
    low: f32,
    valid: bool,
    primary: bool,
    inpainted: bool,
    velocity: f32,
    neg_outside: bool,
    pos_outside: bool,
};

fn new_vfe() -> Vfe {
    return Vfe(vec2<f32>(0.0), 0.0, 0.0, false, false, false, 0.0, false, false);
}

// ffxF32ToF16 and its inverse in plain bit arithmetic: pack2x16float needs a
// float16 capability not every device has
fn f32_to_f16(v: f32) -> u32 {
    let b = bitcast<u32>(v);
    let sign = (b >> 16u) & 0x8000u;
    let m = b & 0x7fffffu;
    if ((b & 0x7fffffffu) >= 0x7f800000u) {
        return sign | 0x7c00u | select(0u, 0x200u, m != 0u);
    }
    let e = i32((b >> 23u) & 0xffu) - 112;
    if (e >= 31) {
        return sign | 0x7c00u;
    }
    if (e <= 0) {
        if (e < -10) {
            return sign;
        }
        let full = m | 0x800000u;
        let shift = u32(14 - e);
        var h = full >> shift;
        let rest = full & ((1u << shift) - 1u);
        let half = 1u << (shift - 1u);
        if (rest > half || (rest == half && (h & 1u) != 0u)) {
            h += 1u;
        }
        return sign | h;
    }
    // (a rounding carry runs into the exponent, as it should)
    var h = (u32(e) << 10u) | (m >> 13u);
    let rest = m & 0x1fffu;
    if (rest > 0x1000u || (rest == 0x1000u && (h & 1u) != 0u)) {
        h += 1u;
    }
    return sign | h;
}

fn f16_to_f32(h: u32) -> f32 {
    let sign = (h & 0x8000u) << 16u;
    let e = (h >> 10u) & 0x1fu;
    let m = h & 0x3ffu;
    if (e == 0u) {
        let v = f32(m) * 5.9604645e-8;
        return select(v, -v, sign != 0u);
    }
    if (e == 31u) {
        return bitcast<f32>(sign | 0x7f800000u | (m << 13u));
    }
    return bitcast<f32>(sign | ((e + 112u) << 23u) | (m << 13u));
}

fn is_primary(packed: u32) -> bool {
    return (packed & PRIMARY_BIT) != 0u;
}

fn pack_entries(primary: bool, high: u32, low: u32, mv: vec2<f32>) -> vec2<u32> {
    let priority = select(0u, PRIMARY_BIT, primary)
        | ((high & PRIORITY_HIGH_MAX) << PRIORITY_HIGH_OFFSET)
        | ((low & PRIORITY_LOW_MAX) << PRIORITY_LOW_OFFSET);
    return vec2<u32>(
        priority | f32_to_f16(mv.x),
        priority | f32_to_f16(mv.y),
    );
}

fn unpack_entries(packed: vec2<u32>) -> Vfe {
    var e = new_vfe();
    e.high = f32((packed.x >> PRIORITY_HIGH_OFFSET) & PRIORITY_HIGH_MAX) / f32(PRIORITY_HIGH_MAX);
    e.low = f32((packed.x >> PRIORITY_LOW_OFFSET) & PRIORITY_LOW_MAX) / f32(PRIORITY_LOW_MAX);
    e.primary = is_primary(packed.x);
    e.valid = e.high > 0.0;
    // reverse priority factor for secondary vectors
    if (e.valid && !e.primary) {
        e.high = 1.0 - e.high;
    }
    e.mv = vec2<f32>(f16_to_f32(packed.x & 0xffffu), f16_to_f32(packed.y & 0xffffu));
    return e;
}

fn load_game_field(p: vec2<i32>) -> vec2<u32> {
    if (!on_screen(p, fg.render_size)) {
        return vec2<u32>(0u);
    }
    let i = render_index(p);
    return vec2<u32>(field_x[i], field_y[i]);
}

fn mv_inpainting_level(uv: vec2<f32>, mip: i32, size: vec2<i32>) -> vec4<f32> {
    let b = bilinear(uv, size);
    var sum = 0.0;
    var color = vec4<f32>(0.0);
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (on_screen(q, size)) {
            let s = textureLoad(mv_pyr, q, mip);
            let w = b.weights[i] * f32(s.z > 0.0) * s.z;
            sum += w;
            color += s * w;
        }
    }
    return color / select(1.0, sum, sum > 0.0);
}

fn load_inpainted_game_mv(uv: vec2<f32>) -> Vfe {
    var e = unpack_entries(load_game_field(vec2<i32>(uv * vec2<f32>(fg.render_size))));
    if (!e.valid) {
        var size = fg.render_size;
        var v = vec4<f32>(0.0);
        for (var mip = 0; mip < min(11, fg.mv_levels) && v.w == 0.0; mip++) {
            size /= 2;
            v = mv_inpainting_level(uv, mip, size);
        }
        e.mv = v.xy;
        e.high = v.z;
        e.low = v.w;
        e.inpainted = true;
    }
    e.neg_outside = !uv_inside(uv - e.mv);
    e.pos_outside = !uv_inside(uv + e.mv);
    e.velocity = length(e.mv);
    return e;
}

fn sample_of_field(uv: vec2<f32>) -> Vfe {
    let size = fg.of_field_size;
    let b = bilinear(uv, size);
    var e = new_vfe();
    var weight_sum = 0.0;
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (on_screen(q, size)) {
            let w = b.weights[i];
            let k = u32(q.y * size.x + q.x);
            let s = unpack_entries(vec2<u32>(of_field_x[k], of_field_y[k]));
            e.mv += s.mv * w;
            e.high += s.high * w;
            e.low += s.low * w;
            weight_sum += w;
        }
    }
    if (weight_sum > 0.0) {
        e.mv /= weight_sum;
        e.high /= weight_sum;
        e.low /= weight_sum;
    }
    e.neg_outside = !uv_inside(uv - e.mv);
    e.pos_outside = !uv_inside(uv + e.mv);
    e.velocity = length(e.mv);
    return e;
}

fn sample_prev(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(prev_color, samp, uv, 0.0).rgb;
}

fn sample_cur(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(cur_color, samp, uv, 0.0).rgb;
}

// ---- the motion's input: Aurora's, once a frame

fn load_depth(p: vec2<i32>) -> f32 {
    return textureLoad(depth_tex, clamp(p, vec2<i32>(0), fg.render_size - 1), 0);
}

// The camera's own motion through the depth (fsr/prepare_inputs.wgsl).
fn camera_motion(uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let cur_uv = uv - fg.jitter / vec2<f32>(fg.render_size);
    let ndc = vec2<f32>(cur_uv.x * 2.0 - 1.0, 1.0 - cur_uv.y * 2.0);
    let pp = fg.reproj * vec4<f32>(ndc, max(depth, 1e-7), 1.0);
    if (pp.w <= 0.0) {
        return vec2<f32>(2.0);
    }
    let prev_uv = vec2<f32>(pp.x / pp.w * 0.5 + 0.5, 0.5 - pp.y / pp.w * 0.5);
    return prev_uv - cur_uv;
}

fn input_motion(p: vec2<i32>) -> vec2<f32> {
    let q = clamp(p, vec2<i32>(0), fg.render_size - 1);
    let depth = load_depth(q);
    if (fg.motion_on != 0u) {
        let motion = textureLoad(motion_tex, q, 0).zw;
        if (depth > 0.0 && any(motion != vec2<f32>(0.0))) {
            return -motion;
        }
    }
    let uv = (vec2<f32>(q) + 0.5) / vec2<f32>(fg.render_size);
    return camera_motion(uv, depth);
}

// ffx_frameinterpolation_reconstruct_dilated_velocity_and_previous_depth.h
// ReconstructAndDilate, without the previous depth (`reconstruct_prev`,
// which follows the motion the interpolation uses): the nearest depth of
// the 3 x 3 and its motion (motion vectors at the render size).
@compute @workgroup_size(8, 8)
fn prepare(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.render_size)) {
        return;
    }
    var offsets = array<vec2<i32>, 9>(
        vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(0, -1), vec2<i32>(-1, 0),
        vec2<i32>(-1, 1), vec2<i32>(1, 1), vec2<i32>(-1, -1), vec2<i32>(1, -1),
    );
    var nearest = load_depth(p);
    var nearest_at = p;
    for (var i = 1; i < 9; i++) {
        let q = p + offsets[i];
        if (on_screen(q, fg.render_size)) {
            let d = load_depth(q);
            // inverted depth: the nearest is the largest
            if (d > nearest) {
                nearest_at = q;
                nearest = d;
            }
        }
    }
    dd_out[render_index(p)] = nearest;
    textureStore(dm_out, p, vec4<f32>(input_motion(nearest_at), 0.0, 0.0));
}

// The motion over two frames (the "mid" test: the frame between the two
// is the reference): this frame's motion to the last one, then the last
// one's motion from where the pixel was then.
@compute @workgroup_size(8, 8)
fn compose(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.render_size)) {
        return;
    }
    let mv = textureLoad(dm_in, p, 0).xy;
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.render_size);
    let q = vec2<i32>(floor((uv + mv) * vec2<f32>(fg.render_size)));
    var older = mv;
    if (on_screen(q, fg.render_size)) {
        older = textureLoad(old_motion, q, 0).xy;
    }
    textureStore(pair_out, p, vec4<f32>(mv + older, 0.0, 0.0));
}

// (two functions: an entry point binds what its functions name)
fn push_prev_depth(uv: vec2<f32>, depth: f32) {
    let b = bilinear(uv, fg.render_size);
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (b.weights[i] > RECONSTRUCTED_DEPTH_BILINEAR_WEIGHT_THRESHOLD && on_screen(q, fg.render_size)) {
            // inverted depth: max
            atomicMax(&rec_prev_rw[render_index(q)], bitcast<u32>(depth));
        }
    }
}

fn push_interp_depth(uv: vec2<f32>, depth: f32) {
    let b = bilinear(uv, fg.render_size);
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (b.weights[i] > RECONSTRUCTED_DEPTH_BILINEAR_WEIGHT_THRESHOLD && on_screen(q, fg.render_size)) {
            atomicMax(&rec_interp_rw[render_index(q)], bitcast<u32>(depth));
        }
    }
}

// ReconstructPrevDepth of the dilate pass: the nearest depth pushed to
// where it was in the previous frame.
@compute @workgroup_size(8, 8)
fn reconstruct_prev(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.render_size)) {
        return;
    }
    var mv = textureLoad(fg_motion, p, 0).xy;
    mv *= f32(length(mv * vec2<f32>(fg.display_size)) > 0.1);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.render_size);
    push_prev_depth(uv + mv, dd[render_index(p)]);
}

// ffx_frameinterpolation_reconstruct_previous_depth.h: the nearest depth
// pushed half way, to the interpolated frame.
@compute @workgroup_size(8, 8)
fn reconstruct_interp(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.render_size)) {
        return;
    }
    let mv = textureLoad(fg_motion, p, 0).xy;
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.render_size);
    push_interp_depth(uv + mv * 0.5, dd[render_index(p)]);
}

// ---- ffx_frameinterpolation_game_motion_vector_field.h

fn priority_from_view_depth(meters: f32) -> u32 {
    let d = pow(meters, 0.33);
    return max(1u, u32((1.0 - d * (1.0 / (1.0 + d))) * f32(PRIORITY_HIGH_MAX)));
}

fn update_field(p: vec2<i32>, packed: vec2<u32>) -> u32 {
    let i = render_index(p);
    let x = atomicMax(&field_x_rw[i], packed.x);
    let y = atomicMax(&field_y_rw[i], packed.y);
    return max(x, y);
}

@compute @workgroup_size(8, 8)
fn game_field(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.render_size)) {
        return;
    }
    let size = vec2<f32>(fg.render_size);
    let uv = (vec2<f32>(p) + 0.5) / size;
    let depth = dd[render_index(p)];
    let game_mv = textureLoad(fg_motion, p, 0).xy;
    let half_mv = game_mv * 0.5;
    let interpolated_uv = uv + half_mv;
    let high_primary = priority_from_view_depth(view_depth(depth));
    // where the pixel was in the previous frame, and where it is now
    let prev_luma = 0.001 + raw_to_luminance(sample_prev(uv + game_mv));
    let cur_luma = 0.001 + raw_to_luminance(sample_cur(uv));
    var low = u32(round(min_divided_by_max(prev_luma, cur_luma) * f32(PRIORITY_LOW_MAX))) * u32(uv_inside(uv + game_mv));

    // the primary vectors
    {
        let packed = pack_entries(true, high_primary, low, half_mv);
        let b = bilinear(interpolated_uv, fg.render_size);
        var offsets = BILINEAR_OFFSETS;
        for (var i = 0; i < 4; i++) {
            let q = b.base + offsets[i];
            if (on_screen(q, fg.render_size)) {
                _ = update_field(q, packed);
            }
        }
    }
    // the secondary vectors, mostly for better inpainted vectors
    if (length(half_mv * size) > EPSILON) {
        var keep = true;
        var primary_hits = 0u;
        let step_scale = length(1.0 / size);
        let step_mv = normalize(game_mv);
        let break_dist = min(length(half_mv), length(vec2<f32>(0.5)));
        let high_secondary = max(1u, PRIORITY_HIGH_MAX - high_primary);
        for (var s = step_scale; s <= break_dist && keep; s += step_scale) {
            let secondary_uv = interpolated_uv - step_mv * s;
            let b = bilinear(secondary_uv, fg.render_size);
            let to_center = normalize(vec2<f32>(0.5) - secondary_uv);
            low = u32(max(0.0, dot(to_center, step_mv)) * f32(PRIORITY_LOW_MAX));
            let packed = pack_entries(false, high_secondary, low, half_mv);
            // one bilinear location only
            let q = b.base;
            keep = keep && on_screen(q, fg.render_size);
            if (keep) {
                let existing = update_field(q, packed);
                primary_hits += u32(is_primary(existing));
                keep = keep && primary_hits <= 3u;
            }
        }
    }
}

// ---- ffx_frameinterpolation_optical_flow_vector_field.h

fn load_of(p: vec2<i32>) -> vec2<f32> {
    if (!on_screen(p, fg.of_tex_size)) {
        return vec2<f32>(0.0);
    }
    // in uv (opticalFlowScale: 1 / the display size)
    return vec2<f32>(of_vectors[p.y * fg.of_tex_size.x + p.x]) / vec2<f32>(fg.display_size);
}

@compute @workgroup_size(8, 8)
fn of_field(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    let size = fg.of_field_size;
    if (!on_screen(p, size)) {
        return;
    }
    let rect = vec2<f32>(fg.display_size);
    // the 3 x 3's mean, then its vectors weighed by their agreement with it
    var avg = vec2<f32>(0.0);
    var sw = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let v = load_of(p + vec2<i32>(x, y));
            let len = length(v * rect);
            let w = max(0.0, 512.0 - len) * f32(len > 1.0);
            avg += v * w;
            sw += w;
        }
    }
    avg = select(vec2<f32>(0.0), avg / sw, sw > 0.0);
    var flow = vec2<f32>(0.0);
    sw = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let v = load_of(p + vec2<i32>(x, y));
            let len = length(v * rect);
            let len_factor = max(0.0, 512.0 - len) * f32(len > 1.0);
            // (a negative dot gives the SDK's pow a NaN that its max takes to 0)
            let w = pow(max(dot(avg, v), 0.0), 1.25) * len_factor;
            flow += v * w;
            sw += w;
        }
    }
    if (sw > EPSILON) {
        flow /= sw;
    }

    // computeOpticalFlowFieldMvs
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(size);
    let half_mv = flow * 0.5;
    let prev_luma = 0.001 + raw_to_luminance(sample_prev(uv + flow));
    let cur_luma = 0.001 + raw_to_luminance(sample_cur(uv));
    let velocity = length(flow * rect);
    let high = u32(velocity > 1.0) * u32(clamp(velocity / length(rect * 0.05), 0.0, 1.0) * f32(PRIORITY_HIGH_MAX));
    if (high > 0u) {
        let low = u32(round(min_divided_by_max(prev_luma, cur_luma) * f32(PRIORITY_LOW_MAX))) * u32(uv_inside(uv + flow));
        let packed = pack_entries(true, high, low, half_mv);
        let b = bilinear(uv + half_mv, size);
        var offsets = BILINEAR_OFFSETS;
        for (var i = 0; i < 4; i++) {
            let q = b.base + offsets[i];
            if (on_screen(q, size)) {
                let k = u32(q.y * size.x + q.x);
                atomicMax(&of_field_x_rw[k], packed.x);
                atomicMax(&of_field_y_rw[k], packed.y);
            }
        }
    }
}

// ---- the inpainting pyramids (ffx_frameinterpolation_compute_*_pyramid.h,
// one dispatch a level)

fn reduce_mv(v0: vec4<f32>, v1: vec4<f32>, v2: vec4<f32>, v3: vec4<f32>) -> vec4<f32> {
    let w = vec4<f32>(vec4<f32>(v0.z, v1.z, v2.z, v3.z) > vec4<f32>(0.0));
    let sum = w.x + w.y + w.z + w.w;
    let v = v0 * w.x + v1 * w.y + v2 * w.z + v3 * w.w;
    return v / select(1.0, sum, sum > EPSILON);
}

fn reduce_color(v0: vec4<f32>, v1: vec4<f32>, v2: vec4<f32>, v3: vec4<f32>) -> vec4<f32> {
    let sum = v0.w + v1.w + v2.w + v3.w;
    if (sum == 0.0) {
        return vec4<f32>(0.0);
    }
    return (v0 * v0.w + v1 * v1.w + v2 * v2.w + v3 * v3.w) / sum;
}

fn mv_source(p: vec2<i32>) -> vec4<f32> {
    let e = unpack_entries(load_game_field(p));
    return vec4<f32>(e.mv, e.high, e.low);
}

fn color_source(p: vec2<i32>) -> vec4<f32> {
    if (!on_screen(p, fg.display_size)) {
        return vec4<f32>(0.0);
    }
    var c = textureLoad(out_tex, p, 0);
    // reverse sample weights
    c.w = clamp(1.0 - c.w, 0.0, 1.0);
    return c;
}

fn level_in(p: vec2<i32>) -> vec4<f32> {
    if (!on_screen(p, level.src_size)) {
        return vec4<f32>(0.0);
    }
    return textureLoad(pyr_in, p, 0);
}

@compute @workgroup_size(8, 8)
fn mv_pyramid0(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, level.dst_size)) {
        return;
    }
    let s = p * 2;
    textureStore(pyr_out, p, reduce_mv(mv_source(s), mv_source(s + vec2<i32>(1, 0)), mv_source(s + vec2<i32>(0, 1)), mv_source(s + vec2<i32>(1, 1))));
}

@compute @workgroup_size(8, 8)
fn mv_pyramid(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, level.dst_size)) {
        return;
    }
    let s = p * 2;
    textureStore(pyr_out, p, reduce_mv(level_in(s), level_in(s + vec2<i32>(1, 0)), level_in(s + vec2<i32>(0, 1)), level_in(s + vec2<i32>(1, 1))));
}

@compute @workgroup_size(8, 8)
fn color_pyramid0(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, level.dst_size)) {
        return;
    }
    let s = p * 2;
    textureStore(pyr_out, p, reduce_color(color_source(s), color_source(s + vec2<i32>(1, 0)), color_source(s + vec2<i32>(0, 1)), color_source(s + vec2<i32>(1, 1))));
}

@compute @workgroup_size(8, 8)
fn color_pyramid(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, level.dst_size)) {
        return;
    }
    let s = p * 2;
    textureStore(pyr_out, p, reduce_color(level_in(s), level_in(s + vec2<i32>(1, 0)), level_in(s + vec2<i32>(0, 1)), level_in(s + vec2<i32>(1, 1))));
}

// ---- ffx_frameinterpolation_disocclusion_mask.h

fn load_estimated_depth(which: u32, p: vec2<i32>) -> f32 {
    if (which == 0u) {
        return bitcast<f32>(rec_prev[render_index(p)]);
    }
    return dd[render_index(p)];
}

fn depth_clip(which: u32, uv: vec2<f32>, cur_depth: f32) -> f32 {
    let cur_view = view_depth(cur_depth);
    let b = bilinear(uv, fg.render_size);
    var depth = 0.0;
    var weight_sum = 0.0;
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (on_screen(q, fg.render_size)) {
            let w = b.weights[i];
            if (w > RECONSTRUCTED_DEPTH_BILINEAR_WEIGHT_THRESHOLD) {
                let prev_depth = load_estimated_depth(which, q);
                let prev_view = view_depth(prev_depth);
                let diff = cur_view - prev_view;
                if (diff > 0.0) {
                    let plane_depth = min(prev_depth, cur_depth);
                    let center = view_position(fg.render_size / 2, fg.render_size, plane_depth);
                    let corner = view_position(vec2<i32>(0), fg.render_size, plane_depth);
                    let half_viewport = length(vec2<f32>(fg.render_size));
                    let threshold = min(cur_view, prev_view);
                    let k_fov = length(corner) / length(center);
                    let required = 1.37e-05 * k_fov * half_viewport * threshold;
                    depth += f32(required / diff >= 1.0) * w;
                    weight_sum += w;
                }
            }
        }
    }
    return select(0.0, clamp(1.0 - depth / weight_sum, 0.0, 1.0), weight_sum > 0.0);
}

@compute @workgroup_size(8, 8)
fn disocclusion(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.render_size)) {
        return;
    }
    let depth = bitcast<f32>(rec_interp[render_index(p)]);
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.render_size);
    let game = load_inpainted_game_mv(uv);
    var mask = vec2<f32>(1.0 - depth_clip(0u, uv + game.mv, depth), 1.0 - depth_clip(1u, uv - game.mv, depth));
    mask = vec2<f32>(mask >= vec2<f32>(EPSILON));
    // no false disocclusion where the primary vector points off the screen
    let src_mv = game.mv * 2.0;
    let size = vec2<f32>(fg.render_size);
    mask.x = clamp(mask.x + f32(!on_screen(vec2<i32>((uv + src_mv) * size), fg.render_size)), 0.0, 1.0);
    mask.y = clamp(mask.y + f32(!on_screen(vec2<i32>((uv - src_mv) * size), fg.render_size)), 0.0, 1.0);
    textureStore(disocc_out, p, vec4<f32>(mask, 0.0, 0.0));
}

// ---- ffx_frameinterpolation.h

struct Source {
    raw: vec3<f32>,
    weight_sum: f32,
};

fn sample_bilinear(current: bool, uv: vec2<f32>, mv: vec2<f32>) -> Source {
    let b = bilinear(uv + mv, fg.display_size);
    var color = vec3<f32>(0.0);
    var sum = 0.0;
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (on_screen(q, fg.display_size)) {
            let w = b.weights[i];
            if (current) {
                color += textureLoad(cur_color, q, 0).rgb * w;
            } else {
                color += textureLoad(prev_color, q, 0).rgb * w;
            }
            sum += w;
        }
    }
    return Source(select(vec3<f32>(0.0), color / sum, sum != 0.0), sum);
}

fn update_inpainting(weight: ptr<function, f32>, factor: f32) {
    *weight = clamp(max(*weight, factor), 0.0, 1.0);
}

@compute @workgroup_size(8, 8)
fn interpolate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.display_size)) {
        return;
    }
    var color: vec3<f32>;
    var inpainting = 0.0;
    if (fg.frame_index == 0u) {
        // just reset: the current frame, not interpolated
        color = textureLoad(cur_color, p, 0).rgb;
    } else {
        let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.display_size);
        let game = load_inpainted_game_mv(uv);
        var of_mv = vec2<f32>(0.0);
        if (fg.of_on != 0u) {
            of_mv = sample_of_field(uv).mv;
        }
        // binarized disocclusion
        var dis = vec2<f32>(clamp(textureSampleLevel(disocc, samp, uv, 0.0).xy, vec2<f32>(0.0), vec2<f32>(1.0)) == vec2<f32>(1.0));

        let prev_game = sample_bilinear(false, uv, game.mv);
        let cur_game = sample_bilinear(true, uv, -game.mv);
        let prev_of = sample_bilinear(false, uv, of_mv);
        let cur_of = sample_bilinear(true, uv, -of_mv);

        var disoccluded = 0.0;
        {
            dis.x *= f32(!game.pos_outside);
            dis.y *= f32(!game.neg_outside);
            // inpaint where both sides are disoccluded
            update_inpainting(&inpainting, f32(length(dis) <= EPSILON));
            var t = 0.5;
            t += 0.5 * (1.0 - dis.x);
            t -= 0.5 * (1.0 - dis.y);
            color = mix(prev_game.raw, cur_game.raw, clamp(t, 0.0, 1.0));
            disoccluded = clamp(1.0 - min(dis.x, dis.y), 0.0, 1.0);
            if (prev_game.weight_sum == 0.0) {
                color = cur_game.raw;
            } else if (cur_game.weight_sum == 0.0) {
                color = prev_game.raw;
            }
            if (prev_game.weight_sum == 0.0 && cur_game.weight_sum == 0.0) {
                inpainting = 1.0;
            }
        }
        {
            var of_t = 0.5;
            if (prev_of.weight_sum > 0.0 && cur_of.weight_sum > 0.0) {
                of_t = 0.5;
            } else if (prev_of.weight_sum > 0.0) {
                of_t = 0.0;
            } else {
                of_t = 1.0;
            }
            let of_color = mix(prev_of.raw, cur_of.raw, of_t);
            let of_sim = normalized_dot3(prev_of.raw, cur_of.raw);
            var game_sim = normalized_dot3(prev_game.raw, cur_game.raw);
            game_sim = mix(max(EPSILON, game_sim), 1.0, clamp(disoccluded, 0.0, 1.0));
            var game_bias = clamp(game_sim / max(EPSILON, of_sim), 0.0, 1.0);
            game_bias = mix(game_bias, 1.0, f32(fg.frame_index < 10u));
            color = mix(of_color, color, clamp(game_bias, 0.0, 1.0));
        }
    }
    if (fg.debug != 0u && fg.frame_index != 0u) {
        let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.display_size);
        // a motion of 16 pixels to the full colour
        let px = vec2<f32>(fg.display_size) / 16.0;
        if (fg.debug == 1u) {
            color = vec3<f32>(0.5 + sample_of_field(uv).mv * px, 0.5);
        } else if (fg.debug == 2u) {
            color = vec3<f32>(0.5 + load_inpainted_game_mv(uv).mv * px, 0.5);
        } else {
            color = vec3<f32>(textureSampleLevel(disocc, samp, uv, 0.0).xy, 0.0);
        }
        inpainting = 0.0;
    }
    textureStore(out_rw, p, vec4<f32>(color, inpainting));
}

// ---- ffx_frameinterpolation_inpainting.h

fn inpainting_level(uv: vec2<f32>, mip: i32, size: vec2<i32>) -> vec4<f32> {
    let b = bilinear(uv, size);
    var color = vec4<f32>(0.0);
    var offsets = BILINEAR_OFFSETS;
    for (var i = 0; i < 4; i++) {
        let q = b.base + offsets[i];
        if (on_screen(q, size)) {
            let s = textureLoad(col_pyr, q, mip);
            let w = b.weights[i] * f32(s.w > 0.0);
            color += vec4<f32>(s.rgb * w, w);
        }
    }
    return color;
}

@compute @workgroup_size(8, 8)
fn inpaint(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!on_screen(p, fg.display_size)) {
        return;
    }
    let o = textureLoad(out_tex, p, 0);
    var color = o.rgb;
    if (o.w > EPSILON) {
        let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(fg.display_size);
        var sum = vec4<f32>(0.0);
        var size = fg.display_size;
        for (var mip = 0; mip < min(10, fg.color_levels); mip++) {
            size /= 2;
            let c = inpainting_level(uv, mip, size);
            if (c.w > 0.0) {
                let w = pow(1.0 - f32(mip) / 10.0, 3.0) * c.w;
                sum += vec4<f32>(c.rgb / c.w, 1.0) * w;
            }
        }
        if (sum.w > 0.0) {
            color = mix(color, sum.rgb / sum.w, o.w);
        }
    }
    textureStore(final_out, p, vec4<f32>(color, 1.0));
}
