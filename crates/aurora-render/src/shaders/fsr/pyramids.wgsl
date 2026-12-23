// Ported from the AMD FidelityFX SDK 1.1.4.
// Copyright (C) 2024 Advanced Micro Devices, Inc. MIT License:
// shaders/fsr/LICENSE-FidelityFX.txt.

// FSR 3.1 luma and shading change pyramids (ffx_fsr3upscaler_luma_pyramid.h,
// ffx_fsr3upscaler_shading_change_pyramid.h), as one pass per level read
// downstream instead of the single pass downsampler: the farthest depth at
// half size (the luma pyramid's mip 1; its 1x1 average feeds only FSR's own
// automatic exposure, which Aurora does not use), and the first three
// levels of the shading change (the signed luma change against the last
// frame, and its sign, averaged).

// fs_farthest_depth_mip1: the farthest depth in meters, render size
// fs_shading_change_mip0: the current luma, the last frame's luma, the
// dilated motion; fs_downsample: the level above
@group(0) @binding(2) var src0: texture_2d<f32>;
@group(0) @binding(3) var src1: texture_2d<f32>;
@group(0) @binding(4) var src2: texture_2d<f32>;

// The samples of these passes are written out, and the sets of five are
// plain values: a loop over a local array costs an Apple GPU far more than
// its terms (#3218).
@fragment
fn fs_farthest_depth_mip1(in: VsOut) -> @location(0) vec4<f32> {
    let p = px_of(in) * 2;
    var sum = 0.0;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(0, 0), fsr.render_size), 0).x;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(1, 0), fsr.render_size), 0).x;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(0, 1), fsr.render_size), 0).x;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(1, 1), fsr.render_size), 0).x;
    return vec4<f32>(sum * 0.25, 0.0, 0.0, 0.0);
}

// The lumas of a pixel and of its four neighbours.
struct LumaSet {
    s0: f32,
    s1: f32,
    s2: f32,
    s3: f32,
    s4: f32,
};

// The SDK's sorting network, lowest first.
fn sort_set(s: LumaSet) -> LumaSet {
    let a0 = min(s.s0, s.s3);
    let d0 = max(s.s0, s.s3);
    let b0 = min(s.s1, s.s4);
    let e0 = max(s.s1, s.s4);
    let a1 = min(a0, s.s2);
    let c0 = max(a0, s.s2);
    let b1 = min(b0, d0);
    let d1 = max(b0, d0);
    let a2 = min(a1, b1);
    let b2 = max(a1, b1);
    let c1 = min(c0, e0);
    let e1 = max(c0, e0);
    let b3 = min(b2, c1);
    let c2 = max(b2, c1);
    let d2 = min(d1, e1);
    let e2 = max(d1, e1);
    let c3 = min(c2, d2);
    let d3 = max(c2, d2);
    return LumaSet(a2, b3, c3, d3, e2);
}

// The sample `i` of a set; the SDK can step one past the set: held at its
// last sample.
fn set_sample(s: LumaSet, i: i32) -> f32 {
    return select(select(select(select(s.s0, s.s1, i == 1), s.s2, i == 2), s.s3, i == 3), s.s4, i >= 4);
}

struct Walk {
    min_diff: f32,
    a: i32,
    b: i32,
};

// One step of the walk along both sorted sets, which ends at two samples
// that are equal.
fn walk_sets(w: Walk, set0: LumaSet, set1: LumaSet) -> Walk {
    var o = w;
    if (w.min_diff < FP16_MAX) {
        let s0 = set_sample(set0, w.a);
        let s1 = set_sample(set1, w.b);
        var diff = s0 - s1;
        if (abs(diff) > FP16_MIN) {
            diff = sign(diff) * (1.0 - min_divided_by_max(s0, s1));
            o.min_diff = select(w.min_diff, diff, abs(diff) < abs(w.min_diff));
            o.a = w.a + i32(s0 < s1);
            // with the new `a`, as the SDK
            o.b = w.b + i32(set_sample(set0, o.a) >= s1);
        } else {
            o.min_diff = FP16_MAX;
        }
    }
    return o;
}

fn minimum_difference(set0_in: LumaSet, set1_in: LumaSet) -> f32 {
    let set0 = sort_set(set0_in);
    let set1 = sort_set(set1_in);
    var w = Walk(FP16_MAX - 1.0, 0, 0);
    let fmax = min(set0.s4, set1.s4);
    if (fmax > FP32_MIN) {
        // one step a sample of a set
        w = walk_sets(w, set0, set1);
        w = walk_sets(w, set0, set1);
        w = walk_sets(w, set0, set1);
        w = walk_sets(w, set0, set1);
        w = walk_sets(w, set0, set1);
    }
    return w.min_diff * f32(w.min_diff < FP16_MAX - 1.0);
}

fn current_luma(base: vec2<i32>, x: i32, y: i32) -> f32 {
    let q = clamp_load(base, vec2<i32>(x, y), fsr.render_size);
    return max(textureLoad(src0, q, 0).x * fsr.exposure, EPSILON);
}

fn previous_luma(base: vec2<i32>, x: i32, y: i32) -> f32 {
    let q = clamp_load(base, vec2<i32>(x, y), fsr.prev_render_size);
    return max(textureLoad(src1, q, 0).x * fsr.delta_pre_exposure * fsr.exposure, EPSILON);
}

fn luma_difference(p: vec2<i32>, uv: vec2<f32>, mv: vec2<f32>) -> f32 {
    let c = vec2<i32>(floor((uv + fsr.jitter / render_size()) * render_size()));
    let current = LumaSet(
        current_luma(c, 0, 0),
        current_luma(c, -1, 0),
        current_luma(c, 1, 0),
        current_luma(c, 0, -1),
        current_luma(c, 0, 1),
    );
    let prev_size = vec2<f32>(fsr.prev_render_size);
    let reprojected = uv + fsr.prev_jitter / prev_size + mv;
    if (!is_uv_inside(reprojected)) {
        return 0.0;
    }
    let q = vec2<i32>(floor(reprojected * prev_size));
    let previous = LumaSet(
        previous_luma(q, 0, 0),
        previous_luma(q, -1, 0),
        previous_luma(q, 1, 0),
        previous_luma(q, 0, -1),
        previous_luma(q, 0, 1),
    );
    return minimum_difference(current, previous);
}

// The luma difference of one render pixel of the 2 x 2, and its sign.
fn shading_change_at(q: vec2<i32>) -> vec2<f32> {
    let mv = textureLoad(src2, q, 0).xy;
    let uv = (vec2<f32>(q) + 0.5) / render_size();
    let diff = luma_difference(q, uv, mv);
    return vec2<f32>(diff, select(0.0, sign(diff), diff != 0.0));
}

@fragment
fn fs_shading_change_mip0(in: VsOut) -> @location(0) vec4<f32> {
    let p = px_of(in) * 2;
    var sum = vec2<f32>(0.0);
    sum += shading_change_at(clamp_load(p, vec2<i32>(0, 0), fsr.render_size));
    sum += shading_change_at(clamp_load(p, vec2<i32>(1, 0), fsr.render_size));
    sum += shading_change_at(clamp_load(p, vec2<i32>(0, 1), fsr.render_size));
    sum += shading_change_at(clamp_load(p, vec2<i32>(1, 1), fsr.render_size));
    return vec4<f32>(sum * 0.25, 0.0, 0.0);
}

// the next level of the shading change: the average of 2 x 2
@fragment
fn fs_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(src0));
    let p = px_of(in) * 2;
    var sum = vec2<f32>(0.0);
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(0, 0), size), 0).xy;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(1, 0), size), 0).xy;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(0, 1), size), 0).xy;
    sum += textureLoad(src0, clamp_load(p, vec2<i32>(1, 1), size), 0).xy;
    return vec4<f32>(sum * 0.25, 0.0, 0.0);
}

// FSR 3.1 shading change (ffx_fsr3upscaler_shading_change.h), half size:
// the strongest of the first three levels, src0 being the whole pyramid
fn shading_change_level(change: f32, mip_uv: vec2<f32>, level: f32) -> f32 {
    let s = textureSampleLevel(src0, lin, mip_uv, level).xy;
    let v = abs(s.x * s.y);
    return select(change, max(change, v), v > 0.0);
}

@fragment
fn fs_shading_change(in: VsOut) -> @location(0) vec4<f32> {
    let p = px_of(in);
    let size = shading_change_render_size();
    if (!is_on_screen(p, size)) {
        return vec4<f32>(0.0);
    }
    let uv = (vec2<f32>(p) + 0.5) / vec2<f32>(size) + fsr.jitter / render_size();
    let mip_uv = clamp_uv(uv, size, vec2<i32>(textureDimensions(src0, 0)));
    var change = shading_change_level(0.0, mip_uv, 0.0);
    change = shading_change_level(change, mip_uv, 1.0);
    change = shading_change_level(change, mip_uv, 2.0);
    return vec4<f32>(sat(change), 0.0, 0.0, 0.0);
}

// FSR 3.1 reactive mask, generated (ffx_fsr3upscaler_autogen_reactive_pass):
// how much the blended faces, the particles and the water changed the
// opaque image (src0: the scene before them, with the reflections of its
// opaque faces, fsr.rs `before_blend`; src1: the final colour),
// with the SDK sample's flags: tone mapped, largest channel, threshold.
const REACTIVE_SCALE: f32 = 1.0;
const REACTIVE_THRESHOLD: f32 = 0.2;
const REACTIVE_BINARY_VALUE: f32 = 0.9;

@fragment
fn fs_autogen_reactive(in: VsOut) -> @location(0) vec4<f32> {
    let p = clamp_load(px_of(in), vec2<i32>(0), fsr.render_size);
    let pre = tonemap(max(vec3<f32>(0.0), safe_color(textureLoad(src0, p, 0).rgb)));
    let post = tonemap(max(vec3<f32>(0.0), safe_color(textureLoad(src1, p, 0).rgb)));
    let delta = abs(post - pre);
    let v = max(delta.x, max(delta.y, delta.z)) * REACTIVE_SCALE * fsr.reactive_on;
    return vec4<f32>(select(REACTIVE_BINARY_VALUE, 0.0, v < REACTIVE_THRESHOLD), 0.0, 0.0, 0.0);
}
