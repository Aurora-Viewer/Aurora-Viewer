// Optical flow for FSR frame generation's interpolation: AMD FidelityFX Optical
// Flow 1.1.2, ported to WGSL from the FidelityFX SDK 1.1.4
// (sdk/include/FidelityFX/gpu/opticalflow/; Copyright (C) 2024 Advanced
// Micro Devices, Inc., MIT licence, see NOTICE.md and
// shaders/fsr/LICENSE-FidelityFX.txt).
//
// The motion of 8 x 8 pixel blocks between two frames, found by searching
// the previous frame's luma around an estimate, from the coarsest level of
// a 7-level luma pyramid to the finest: a search (sum of absolute
// differences over 16 x 16 offsets), a 3 x 3 "middle vector" filter, and a
// 2x upscale that keeps the best of four neighbouring estimates.
//
// Differences from the SDK, forced by WGSL or chosen for the prototype:
// - the luma and the vectors are storage buffers (r8uint and rg16sint are
//   not storage formats in WGSL); the luma one u32 a pixel;
// - the luma pyramid is one dispatch a level, averaging the level above as
//   stored (SPD keeps the levels in between unrounded);
// - the search is one workgroup a block, one thread an offset, with a
//   shared-memory minimum (the SDK's wave operations and msad4 are not in
//   WGSL); the result is the same: lowest SAD, then the smallest offset
//   (FFX_OPTICALFLOW_FIX_TOP_LEFT_BIAS), and the zero vector at level 0 when
//   the block has not changed more than its best match
//   (FFX_LOCAL_SEARCH_FALLBACK);
// - no scene change detection (its histograms): a cut is the renderer's
//   reset only.

struct Of {
    display_size: vec2<i32>,
    level: u32,
    level_count: u32,
    // this level's luma, and the level above's (the pyramid)
    luma_size: vec2<i32>,
    src_size: vec2<i32>,
    // the vectors at this level, and at the finer one (the upscale)
    of_size: vec2<i32>,
    next_size: vec2<i32>,
};

@group(0) @binding(0) var<uniform> of_u: Of;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> luma_out: array<u32>;
@group(0) @binding(3) var<storage, read> luma_src: array<u32>;
@group(0) @binding(4) var<storage, read> cur_luma: array<u32>;
@group(0) @binding(5) var<storage, read> prev_luma: array<u32>;
// the estimate from the coarser level, replaced by the search's result
@group(0) @binding(6) var<storage, read_write> est: array<vec2<i32>>;
@group(0) @binding(7) var<storage, read> raw: array<vec2<i32>>;
@group(0) @binding(8) var<storage, read_write> filt_out: array<vec2<i32>>;
@group(0) @binding(9) var<storage, read> filt: array<vec2<i32>>;
@group(0) @binding(10) var<storage, read_write> next_est: array<vec2<i32>>;

const SEARCH_RADIUS: i32 = 8;
const BLOCK: i32 = 8;
const WINDOW: i32 = 24;

fn inside(p: vec2<i32>, size: vec2<i32>) -> bool {
    return all(vec2<u32>(p) < vec2<u32>(size));
}

// ffx_opticalflow_prepare_luma.h: the luma of the frame's values as they
// are (transfer function 0), on 8 bits
@compute @workgroup_size(8, 8)
fn prepare_luma(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!inside(p, of_u.display_size)) {
        return;
    }
    let c = textureLoad(scene, p, 0).rgb;
    let y = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    luma_out[p.y * of_u.display_size.x + p.x] = u32(y * 255.0);
}

fn src_luma(p: vec2<i32>) -> f32 {
    let q = clamp(p, vec2<i32>(0), of_u.src_size - 1);
    return f32(luma_src[q.y * of_u.src_size.x + q.x]);
}

// ffx_opticalflow_compute_luminance_pyramid.h: the mean of 2 x 2
@compute @workgroup_size(8, 8)
fn luma_pyramid(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!inside(p, of_u.luma_size)) {
        return;
    }
    let s = p * 2;
    let v = (src_luma(s) + src_luma(s + vec2<i32>(1, 0)) + src_luma(s + vec2<i32>(0, 1)) + src_luma(s + vec2<i32>(1, 1))) * 0.25;
    luma_out[p.y * of_u.luma_size.x + p.x] = u32(v);
}

// the packed-luma loads clamp to the level, as LoadFirstImagePackedLuma
fn load_cur(p: vec2<i32>) -> i32 {
    let q = clamp(p, vec2<i32>(0), of_u.luma_size - 1);
    return i32(cur_luma[q.y * of_u.luma_size.x + q.x]);
}

fn load_prev(p: vec2<i32>) -> i32 {
    let q = clamp(p, vec2<i32>(0), of_u.luma_size - 1);
    return i32(prev_luma[q.y * of_u.luma_size.x + q.x]);
}

var<workgroup> block_px: array<i32, 64>;
var<workgroup> window_px: array<i32, 576>;
var<workgroup> best: atomic<u32>;

// EncodeSearchCoord with FFX_OPTICALFLOW_FIX_TOP_LEFT_BIAS: after the
// SAD, the smallest offset wins
fn encode(c: vec2<i32>) -> u32 {
    let a = vec2<u32>(abs(c - SEARCH_RADIUS));
    return (a.y << 12u) | (a.x << 8u) | (u32(c.y) << 4u) | u32(c.x);
}

// ffx_opticalflow_compute_optical_flow_v5.h: one workgroup a block, one
// thread an offset of the 16 x 16 search
@compute @workgroup_size(16, 16)
fn search(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) li: u32, @builtin(local_invocation_id) lid: vec3<u32>) {
    let b = vec2<i32>(wid.xy);
    let origin = b * BLOCK;
    let valid = inside(b, of_u.of_size);
    let index = b.y * of_u.of_size.x + b.x;
    var estimate = vec2<i32>(0);
    if (valid && of_u.level != of_u.level_count - 1u) {
        estimate = est[index];
    }
    if (li == 0u) {
        atomicStore(&best, 0xffffffffu);
    }
    if (li < 64u) {
        block_px[li] = load_cur(origin + vec2<i32>(i32(li % 8u), i32(li / 8u)));
    }
    let base = origin + estimate - SEARCH_RADIUS;
    for (var i = li; i < 576u; i += 256u) {
        window_px[i] = load_prev(base + vec2<i32>(i32(i % 24u), i32(i / 24u)));
    }
    workgroupBarrier();
    let c = vec2<i32>(lid.xy);
    var sad = 0;
    for (var y = 0; y < BLOCK; y++) {
        for (var x = 0; x < BLOCK; x++) {
            sad += abs(block_px[y * 8 + x] - window_px[(y + c.y) * WINDOW + x + c.x]);
        }
    }
    atomicMin(&best, (u32(sad) << 16u) | encode(c));
    workgroupBarrier();
    if (li == 0u && valid) {
        let m = atomicLoad(&best);
        var v = estimate + vec2<i32>(i32(m & 0xfu), i32((m >> 4u) & 0xfu)) - SEARCH_RADIUS;
        if (of_u.level == 0u) {
            // the block as it was, unmoved: no better match, no motion
            var still = 0;
            for (var y = 0; y < BLOCK; y++) {
                for (var x = 0; x < BLOCK; x++) {
                    still += abs(block_px[y * 8 + x] - load_prev(origin + vec2<i32>(x, y)));
                }
            }
            if (u32(still) <= (m >> 16u)) {
                v = vec2<i32>(0);
            }
        }
        est[index] = v;
    }
}

fn load_raw(p: vec2<i32>) -> vec2<i32> {
    if (!inside(p, of_u.of_size)) {
        return vec2<i32>(0);
    }
    return raw[p.y * of_u.of_size.x + p.x];
}

// ffx_opticalflow_filter_optical_flow_v5.h: of the 3 x 3, the vector
// nearest the others
@compute @workgroup_size(8, 8)
fn median(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = vec2<i32>(gid.xy);
    if (!inside(p, of_u.of_size)) {
        return;
    }
    var mv: array<vec2<i32>, 9>;
    var n = 0;
    for (var xx = -1; xx < 2; xx++) {
        for (var yy = -1; yy < 2; yy++) {
            mv[n] = load_raw(p + vec2<i32>(xx, yy));
            n++;
        }
    }
    var ret = 0xffffffffu;
    for (var i = 0; i < 9; i++) {
        var sum = 0u;
        for (var j = 0; j < 9; j++) {
            let d = mv[i] - mv[j];
            sum += u32(d.x * d.x + d.y * d.y);
        }
        ret = min((sum << 4u) | u32(i), ret);
    }
    filt_out[p.y * of_u.of_size.x + p.x] = mv[ret & 0xfu];
}

fn load_filt(p: vec2<i32>) -> vec2<i32> {
    if (!inside(p, of_u.of_size)) {
        return vec2<i32>(0);
    }
    return filt[p.y * of_u.of_size.x + p.x];
}

// ffx_opticalflow_scale_optical_flow_advanced_v5.h: each vector of the
// finer level, the best match of four neighbouring coarse vectors, doubled
@compute @workgroup_size(8, 8)
fn upscale(@builtin(global_invocation_id) gid: vec3<u32>) {
    let g = vec2<i32>(gid.xy);
    if (!inside(g, of_u.next_size)) {
        return;
    }
    var best_sad = 0xffffffffu;
    var best_v = vec2<i32>(0);
    for (var z = 0; z < 4; z++) {
        let offset = vec2<i32>(z % 2 - 1 + g.x % 2, z / 2 - 1 + g.y % 2);
        let v = load_filt(g / 2 + offset);
        var sad = 0u;
        for (var n = 0; n < 4; n++) {
            for (var x = 0; x < 4; x++) {
                let p = vec2<i32>(g.x * 4 + x, g.y * 4 + n);
                sad += u32(abs(load_cur(p) - load_prev(p + v)));
            }
        }
        if (sad < best_sad) {
            best_sad = sad;
            best_v = v;
        }
    }
    next_est[g.y * of_u.next_size.x + g.x] = best_v * 2;
}
