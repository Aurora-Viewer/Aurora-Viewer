// Ported from the AMD FidelityFX SDK 1.1.4.
// Copyright (C) 2024 Advanced Micro Devices, Inc. MIT License:
// shaders/fsr/LICENSE-FidelityFX.txt.

// FSR 3.1 prepare reactivity (ffx_fsr3upscaler_prepare_reactivity.h):
// disocclusion against the reconstructed previous depth, shading change,
// motion divergence, the accumulation count of each pixel, and the new
// locks of thin features. The reactive mask is generated
// (fs_autogen_reactive); the transparency and composition mask comes from
// the prepass (`composition_mask`).

@group(0) @binding(2) var dilated_motion_tex: texture_2d<f32>;
@group(0) @binding(3) var dilated_depth_tex: texture_2d<f32>;
@group(0) @binding(4) var shading_change_tex: texture_2d<f32>;
@group(0) @binding(5) var prev_accumulation_tex: texture_2d<f32>;
@group(0) @binding(6) var luma_tex: texture_2d<f32>;
@group(0) @binding(7) var<storage, read> reconstructed: array<u32>;
// one f32 a pixel of the upscaled image, zeroed by the accumulation
@group(0) @binding(8) var<storage, read_write> new_locks: array<f32>;
@group(0) @binding(9) var reactive_tex: texture_2d<f32>;
// the prepass's encoded normal and motion (prepare_inputs.wgsl motion_tex):
// its x is over 1 on the faces whose texture moves over them
// (NORMAL_COMPOSITION, object.wgsl normal_composition)
@group(0) @binding(10) var normal_tex: texture_2d<f32>;

struct ReactivityOut {
    @location(0) masks: vec4<f32>,
    @location(1) accumulation: vec4<f32>,
};

// D3D's load: 0 outside the texture
fn load_dilated_depth_or_zero(p: vec2<i32>) -> f32 {
    if (!is_on_screen(p, vec2<i32>(textureDimensions(dilated_depth_tex)))) {
        return 0.0;
    }
    return textureLoad(dilated_depth_tex, p, 0).x;
}

fn load_dilated_motion_or_zero(p: vec2<i32>) -> vec2<f32> {
    if (!is_on_screen(p, vec2<i32>(textureDimensions(dilated_motion_tex)))) {
        return vec2<f32>(0.0);
    }
    return textureLoad(dilated_motion_tex, p, 0).xy;
}

struct Disocclusion {
    sum: f32,
    weight: f32,
    // false from the first texel the pixel is not in front of: the others
    // are then left out
    potential: bool,
};

// One texel of the bilinear footprint, of offset `offset` and weight `w`.
// The four are written out in `compute_disocclusions`, and the two loops of
// `thin_feature_confidence` below: a loop over a local array or the lanes of
// a vector costs an Apple GPU far more than its terms (#3218).
fn disocclusion_texel(d: Disocclusion, base: vec2<i32>, offset: vec2<i32>, w: f32, current_depth_view: f32) -> Disocclusion {
    var o = d;
    if (d.potential && w > RECONSTRUCTED_DEPTH_BILINEAR_WEIGHT_THRESHOLD) {
        let q = clamp_load(base, offset, fsr.render_size);
        let prev_depth = bitcast<f32>(reconstructed[q.y * fsr.render_size.x + q.x]);
        let prev_view = view_space_depth(prev_depth);
        let difference = current_depth_view - prev_view;
        o.potential = difference > FP32_MIN;
        if (o.potential) {
            let half_viewport = length(render_size() * 0.5);
            let depth_threshold = max(current_depth_view, prev_view);
            let ksep = 1.37e-05;
            let separation = ksep * half_viewport * depth_threshold;
            o.sum += sat(separation / difference) * w;
            o.weight += w;
        }
    }
    return o;
}

fn compute_disocclusions(uv: vec2<f32>, mv_in: vec2<f32>, current_depth_view: f32) -> f32 {
    let nearest_m = min(current_depth_view * fsr.view_to_meters, FP16_MAX);
    let threshold = reconstructed_depth_mv_px_threshold(nearest_m);
    let mv = mv_in * f32(get_4k_velocity(mv_in) > threshold);
    let b = bilinear_data(uv + mv, fsr.render_size);
    var d = Disocclusion(0.0, 0.0, true);
    d = disocclusion_texel(d, b.base, vec2<i32>(0, 0), b.weights.x, current_depth_view);
    d = disocclusion_texel(d, b.base, vec2<i32>(1, 0), b.weights.y, current_depth_view);
    d = disocclusion_texel(d, b.base, vec2<i32>(0, 1), b.weights.z, current_depth_view);
    d = disocclusion_texel(d, b.base, vec2<i32>(1, 1), b.weights.w, current_depth_view);
    return select(0.0, sat(1.0 - d.sum / d.weight), d.potential && d.weight > 0.0);
}

fn compute_motion_divergence(uv: vec2<f32>, mv: vec2<f32>, current_depth: f32) -> f32 {
    let q = vec2<i32>((uv + mv) * render_size());
    let reprojected_depth = load_dilated_depth_or_zero(q);
    let reprojected_mv = load_dilated_motion_or_zero(q);
    let reprojected_velocity = get_4k_velocity(reprojected_mv);
    let velocity = get_4k_velocity(mv);
    let nucleus_m = view_space_depth_in_meters(reprojected_depth);
    let current_m = view_space_depth_in_meters(current_depth);
    let distance_factor = min_divided_by_max(nucleus_m, current_m);
    let velocity_factor = sat(velocity / 10.0);
    return (1.0 - sat(reprojected_velocity / velocity)) * distance_factor * velocity_factor;
}

fn thin_feature_luma(p: vec2<i32>, x: i32, y: i32) -> f32 {
    return textureLoad(luma_tex, clamp_load(p, vec2<i32>(x, y), fsr.render_size), 0).x * fsr.exposure;
}

struct ThinFeature {
    // one bit a sample of the 3x3 that is similar to the nucleus
    pattern: u32,
    dissimilar_min: f32,
    dissimilar_max: f32,
};

// The sample of bit `bit` against the nucleus, `range` being the 3x3's.
fn thin_feature_sample(t: ThinFeature, s: f32, nucleus: f32, range: f32, bit: u32) -> ThinFeature {
    var o = t;
    let difference = abs(s - nucleus) / range;
    if (difference < 0.9) {
        o.pattern |= 1u << bit;
    } else {
        o.dissimilar_min = min(t.dissimilar_min, s);
        o.dissimilar_max = max(t.dissimilar_max, s);
    }
    return o;
}

fn thin_feature_confidence(p: vec2<i32>) -> f32 {
    //  1 2 3
    //  4 0 5
    //  6 7 8
    let s0 = thin_feature_luma(p, 0, 0);
    let s1 = thin_feature_luma(p, -1, -1);
    let s2 = thin_feature_luma(p, 0, -1);
    let s3 = thin_feature_luma(p, 1, -1);
    let s4 = thin_feature_luma(p, -1, 0);
    let s5 = thin_feature_luma(p, 1, 0);
    let s6 = thin_feature_luma(p, -1, 1);
    let s7 = thin_feature_luma(p, 0, 1);
    let s8 = thin_feature_luma(p, 1, 1);
    let luma_min = min(min(min(min(min(min(min(min(min(FP32_MAX, s0), s1), s2), s3), s4), s5), s6), s7), s8);
    let luma_max = max(max(max(max(max(max(max(max(max(FP32_MIN, s0), s1), s2), s3), s4), s5), s6), s7), s8);
    let range = luma_max - luma_min;
    // the nucleus counts as similar
    var t = ThinFeature(1u, FP32_MAX, 0.0);
    t = thin_feature_sample(t, s1, s0, range, 1u);
    t = thin_feature_sample(t, s2, s0, range, 2u);
    t = thin_feature_sample(t, s3, s0, range, 3u);
    t = thin_feature_sample(t, s4, s0, range, 4u);
    t = thin_feature_sample(t, s5, s0, range, 5u);
    t = thin_feature_sample(t, s6, s0, range, 6u);
    t = thin_feature_sample(t, s7, s0, range, 7u);
    t = thin_feature_sample(t, s8, s0, range, 8u);
    let ridge = s0 > t.dissimilar_max || s0 < t.dissimilar_min;
    if (!ridge) {
        return 0.0;
    }
    // a corner of the 3x3 all similar: a surface, not a thin feature
    let top_left = (1u << 1u) | (1u << 2u) | (1u << 4u) | 1u;
    let top_right = (1u << 2u) | (1u << 3u) | (1u << 5u) | 1u;
    let bottom_left = (1u << 4u) | (1u << 6u) | (1u << 7u) | 1u;
    let bottom_right = (1u << 5u) | (1u << 7u) | (1u << 8u) | 1u;
    if ((t.pattern & top_left) == top_left
        || (t.pattern & top_right) == top_right
        || (t.pattern & bottom_left) == bottom_left
        || (t.pattern & bottom_right) == bottom_right) {
        return 0.0;
    }
    return 1.0 - luma_min / luma_max;
}

fn update_accumulation(p: vec2<i32>, uv: vec2<f32>, mv: vec2<f32>, disocclusion: f32, shading_change: f32) -> vec2<f32> {
    let reprojected = uv + mv;
    var accumulation = 0.0;
    if (is_uv_inside(reprojected)) {
        let hw = clamp_uv(reprojected, fsr.prev_render_size, fsr.max_render_size);
        accumulation = sat(textureSampleLevel(prev_accumulation_tex, lin, hw, 0.0).x);
    }
    // a shading change starts the count again, a disocclusion one frame
    // below it (the SDK's comments count the frames)
    accumulation = mix(accumulation, 0.0, shading_change);
    accumulation = mix(accumulation, min(fsr.min_disocclusion_accumulation, accumulation), disocclusion);
    accumulation *= f32(round(accumulation * 100.0) > 1.0);
    // x: this frame's, y: stored for the next
    return vec2<f32>(accumulation, sat(accumulation + fsr.accumulation_added_per_frame));
}

fn reactive_mask(p: vec2<i32>, x: i32, y: i32) -> f32 {
    return textureLoad(reactive_tex, clamp_load(p, vec2<i32>(x, y), fsr.render_size), 0).x;
}

fn dilate_reactive_masks(p: vec2<i32>) -> f32 {
    var m = max(0.0, reactive_mask(p, -1, -1));
    m = max(m, reactive_mask(p, 0, -1));
    m = max(m, reactive_mask(p, 1, -1));
    m = max(m, reactive_mask(p, -1, 0));
    m = max(m, reactive_mask(p, 0, 0));
    m = max(m, reactive_mask(p, 1, 0));
    m = max(m, reactive_mask(p, -1, 1));
    m = max(m, reactive_mask(p, 0, 1));
    m = max(m, reactive_mask(p, 1, 1));
    return m;
}

fn compute_shading_change(uv: vec2<f32>) -> f32 {
    // the jitter applied again, removed when the accumulation samples it
    let su = clamp_uv(uv - fsr.jitter / render_size(), shading_change_render_size(), shading_change_max_render_size());
    return sat(textureSampleLevel(shading_change_tex, lin, su, 0.0).x);
}

// DilateTransparencyAndCompositionMasks: 1 on a running texture animation,
// whose texture slides, turns or flips over a face the motion says is
// still. The accumulation then keeps the history within this frame's
// colours and drops the locks: the thin lines of a turning texture showed
// twice, the history's locked one and this frame's.
fn composition_mask(p: vec2<i32>) -> f32 {
    let x = textureLoad(normal_tex, clamp_load(p, vec2<i32>(0), fsr.render_size), 0).x;
    return select(0.0, fsr.composition_on, x > 1.5);
}

// A difference from the SDK, which starts the count of every marked pixel
// again at each frame. Blended leaves before a bright sky are marked whether
// they move or not: with a tenth of their history left, each frame's sub-pixel
// offset showed and a still scenery trembled (#4855). Where nothing moves, a
// marked pixel keeps its count, and the mask goes to the accumulation as the
// composition mask does: the history is held within this frame's colours and
// the locks are dropped.
//
// The motion does not tell all that moves: a particle gives none, and a still
// pane gives its own over what passes behind it. So a marked pixel remembers a
// luma it showed (`MarkedStill::luma`), for as long as one like it is in the
// 3 x 3 around it. The sub-pixel offset moves an edge by less than a pixel and
// leaves it there; once it is gone, something else is shown, and the history
// goes with it. One like it, and not only a darker and a brighter one: a grey
// thing that passed before two tones left its grey between them. It goes on
// `MARKED_DROPS` frames in a row: a pixel of the image reads the masks of the
// pixels around it, which an edge passes a frame or two apart with the
// sub-pixel offset, and each alone left it a part of what had gone.

// The mask drops the history of a pixel that moves by this much of a 4K
// image's pixels a frame, and less of it below.
const MARKED_MOVES: f32 = 2.0;
// How far from the nearest luma around it (tone mapped) the one remembered may
// be: what the 8 bits it is kept in round, and a light that flickers.
const MARKED_MARGIN: f32 = 0.04;
// The same between the lumas around it, as a part of their range: on a grainy
// texture the sub-pixel offset finds other lumas at each frame.
const MARKED_GRAIN: f32 = 0.2;
// The frames in a row that drop the history. Those left are remembered in the
// luma's place, in 255ths: the lumas start above them (`marked_luma`).
const MARKED_DROPS: f32 = 3.0;
const MARKED_FIRST: f32 = (MARKED_DROPS - 1.0) / 255.0;

struct MarkedStill {
    // 1: the pixel shows something else than its history does
    changed: f32,
    // the luma to remember, 0 where the mask has nothing
    luma: f32,
};

fn marked_still(p: vec2<i32>, uv: vec2<f32>, mv: vec2<f32>, marked: f32) -> MarkedStill {
    let q = clamp_load(vec2<i32>((uv + mv) * render_size()), vec2<i32>(0), fsr.render_size);
    let before = textureLoad(prev_accumulation_tex, q, 0).y;
    let drops = round(before * 255.0);
    let dropping = drops > 0.0 && drops < MARKED_DROPS;
    let next = (drops - 1.0) / 255.0;
    if (marked == 0.0) {
        // what marked it has left
        return MarkedStill(step(0.001, before), select(select(0.0, MARKED_FIRST, before > 0.0), next, dropping));
    }
    if (before == 0.0) {
        // it comes, once it is on the pixel and no more beside it
        let here = step(0.001, reactive_mask(p, 0, 0));
        return MarkedStill(here, here * MARKED_FIRST);
    }
    let l0 = marked_luma(p, 0, 0);
    if (dropping) {
        return MarkedStill(1.0, select(l0, next, drops > 1.0));
    }
    // (written out: see thin_feature_confidence)
    let l1 = marked_luma(p, -1, -1);
    let l2 = marked_luma(p, 0, -1);
    let l3 = marked_luma(p, 1, -1);
    let l4 = marked_luma(p, -1, 0);
    let l5 = marked_luma(p, 1, 0);
    let l6 = marked_luma(p, -1, 1);
    let l7 = marked_luma(p, 0, 1);
    let l8 = marked_luma(p, 1, 1);
    let lo = min(min(min(min(min(min(min(min(l0, l1), l2), l3), l4), l5), l6), l7), l8);
    let hi = max(max(max(max(max(max(max(max(l0, l1), l2), l3), l4), l5), l6), l7), l8);
    var near = min(min(abs(before - l0), abs(before - l1)), abs(before - l2));
    near = min(near, min(min(abs(before - l3), abs(before - l4)), abs(before - l5)));
    near = min(near, min(min(abs(before - l6), abs(before - l7)), abs(before - l8)));
    let between = before > lo && before < hi;
    let gone = near > max(MARKED_MARGIN, select(0.0, (hi - lo) * MARKED_GRAIN, between));
    return MarkedStill(select(0.0, 1.0, gone), select(before, MARKED_FIRST, gone));
}

// tone mapped, and above the frames left to drop once in 8 bits
fn marked_luma(p: vec2<i32>, x: i32, y: i32) -> f32 {
    let l = thin_feature_luma(p, x, y);
    return max(l / (1.0 + l), MARKED_DROPS / 255.0);
}

@fragment
fn fs_prepare_reactivity(in: VsOut) -> ReactivityOut {
    let p = px_of(in);
    let uv = (vec2<f32>(p) + 0.5) / render_size();
    let mv = textureLoad(dilated_motion_tex, p, 0).xy;
    let depth = textureLoad(dilated_depth_tex, p, 0).x;
    let disocclusion = compute_disocclusions(uv, mv, view_space_depth(depth));
    let marked = dilate_reactive_masks(p);
    // (AURORA_FSR_STILL=0: all of a marked pixel's history goes, as in the SDK)
    let moves = max(1.0 - fsr.keep_still, sat(get_4k_velocity(mv) / MARKED_MOVES));
    let still = marked_still(p, uv, mv, marked);
    let dropped = max(marked * moves, still.changed * fsr.keep_still);
    let shading_change = max(dropped, compute_shading_change(uv));
    let reactive = max(max(compute_motion_divergence(uv, mv, depth), composition_mask(p)), marked * (1.0 - moves));
    let accumulation = update_accumulation(p, uv, mv, disocclusion, shading_change);
    let lock = thin_feature_confidence(p);
    if (lock > 1.0 / 100.0) {
        let hr = compute_hr_pos_from_lr_pos(p);
        if (is_on_screen(hr, fsr.upscale_size)) {
            new_locks[hr.y * fsr.upscale_size.x + hr.x] = lock;
        }
    }
    var o: ReactivityOut;
    o.masks = vec4<f32>(reactive, disocclusion, shading_change, accumulation.x);
    o.accumulation = vec4<f32>(accumulation.y, still.luma, 0.0, 0.0);
    return o;
}
