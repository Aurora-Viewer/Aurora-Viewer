// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/exposureF.glsl,
//   newview/llviewerdisplay.cpp, newview/llviewerdisplay.h,
//   newview/app_settings/shaders/class1/deferred/luminanceF.glsl,
//   newview/pipeline.cpp, newview/pipeline.h
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Automatic exposure of skies that are not classic, in one dispatch of one
// workgroup: the average luminance of a 256 x 256 grid over the middle of
// the scene (luminanceF.glsl and the mip chain LLPipeline::generateLuminance
// builds), then the exposure it calls for, eased towards from the last one
// (exposureF.glsl). Port of luminanceF.glsl / exposureF.glsl
// (indra/newview/app_settings/shaders/class1/deferred, originally LGPL 2.1).
// The result stays on the GPU: exposure.rs copies it into the post pass's
// uniforms, and DLSS reads the whole exposure from `state` (dlss.rs).

struct Params {
    // x seconds since the last update, y RenderDiffuseLuminanceScale,
    // z 1: add the glow, w 1: start from the target (no easing)
    a: vec4<f32>,
    // x RenderDynamicExposureCoefficient (the luminance that calls for the
    // lowest exposure), y lowest exposure, z highest exposure, w easing
    // speed (1/s); w < 0: hold the last exposure (photos)
    b: vec4<f32>,
    // x Preferences' exposure as the post pass takes it (`PostU::exposure`),
    // y above 0: the exposure held at that value (AURORA_EXPOSURE_LOCK),
    // z the level under which a scene is truly dark, w the stops above it
    // over which it stops being (`dark_factor`); z 0: by the average instead
    c: vec4<f32>,
    // x 1: the light that falls on the surfaces is measured, not the picture
    // (`albedo` holds their base colour)
    d: vec4<f32>,
};

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var glow: texture_2d<f32>;
@group(0) @binding(3) var<uniform> p: Params;
// [0] the exposure, [1] its target, [2] the average luminance (diagnostics),
// [3] the whole exposure the tone mapping applies, Preferences' times [0]
// (post.wgsl `exposure`), which DLSS reads (dlss.rs `exposure`),
// [4] the log-average luminance (`dark_factor`), [5] exposureF.glsl's own
// exposure, without the dark scene's part and eased as [0] is: what the
// local exposure may give back (local_exposure.wgsl)
@group(0) @binding(4) var<storage, read_write> state: array<f32, 6>;
// the surfaces' base colour (alpha 0 where none was drawn: the sky, the open
// sea). Water and glass draw none: what is seen through them is counted by
// the base colour of what lies behind
@group(0) @binding(5) var albedo: texture_2d<f32>;

const SIDE: u32 = 16u;
const GRID: f32 = 256.0;

var<workgroup> partial: array<vec2<f32>, 256>;

// Black counts as this in the log-average.
const LEVEL_FLOOR: f32 = 0.0001220703125; // 2^-13
// What every surface counts as when the light is measured, a mid grey, and
// the darkest base colour divided by: a black one would tell nothing.
const MID_GREY: f32 = 0.18;
const DARKEST: f32 = 0.04;

fn lum(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The luminance of one cell of the grid (luminanceF.glsl).
fn cell_luminance(cell: vec2<u32>) -> f32 {
    let dims = textureDimensions(scene);
    // the middle 60 % of the image, nudged towards the ground ("favor
    // ground over sky"; GL's y points up, ours down)
    let uv = (vec2<f32>(cell) + 0.5) / GRID * 0.6 + vec2<f32>(0.2, 0.3);
    let px = min(vec2<u32>(uv * vec2<f32>(dims)), dims - vec2<u32>(1u));
    var c = textureLoad(scene, px, 0).rgb;
    // Aurora's own, an experiment: a black floor or a white wall lit alike
    // call for the same exposure
    if (p.d.x > 0.5) {
        let base = textureLoad(albedo, px, 0);
        if (base.a > 0.5) {
            c = c / max(base.rgb, vec3<f32>(DARKEST)) * MID_GREY;
        }
    }
    // RenderDiffuseLuminanceScale on everything but what no surface wrote
    // (luminanceF.glsl): the Legacy Viewer reads the G-buffer's flags, cleared
    // to 1, GBUFFER_FLAG_HAS_HDRI (LLViewerDisplay's glClearColor(1, 0, 1, 1)),
    // and the sky's flag; water writes no G-buffer. So the sky and the open sea,
    // empty in the depth prepass here, count in full
    if (textureLoad(depth, px, 0) > 0.0) {
        c *= p.a.y;
    }
    if (p.a.z > 0.5) {
        let g = textureDimensions(glow);
        c += textureLoad(glow, min(vec2<u32>(uv * vec2<f32>(g)), g - vec2<u32>(1u)), 0).rgb;
    }
    // NaN and negative light count as black
    return select(0.0, max(lum(c), 0.0), lum(c) == lum(c));
}

// What a truly dark scene keeps of the exposure, by its log-average
// luminance `level`: 0.4 under `low`, all of it `stops` above. The average
// followed the lamps in view: a dim room lost up to three quarters of a stop
// as one left the view. A lamp moves the log-average by a few hundredths.
fn dark_factor(level: f32, low: f32, stops: f32) -> f32 {
    let t = clamp(log2(max(level, LEVEL_FLOOR) / low) / stops, 0.0, 1.0);
    return 0.4 * pow(2.5, t);
}

@compute @workgroup_size(16, 16)
fn cs_exposure(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (p.b.w < 0.0) {
        // the exposure held; Preferences' may still change
        if (li == 0u) {
            state[3] = state[0] * p.c.x;
        }
        return;
    }
    // each thread sums 16 x 16 cells, interleaved so that neighbouring
    // threads read neighbouring texels
    var sum = vec2<f32>(0.0);
    for (var j = 0u; j < SIDE; j++) {
        for (var i = 0u; i < SIDE; i++) {
            let l = cell_luminance(vec2<u32>(i * SIDE + lid.x, j * SIDE + lid.y));
            sum += vec2<f32>(l, log2(max(l, LEVEL_FLOOR)));
        }
    }
    partial[li] = sum;
    workgroupBarrier();
    for (var n = 128u; n > 0u; n >>= 1u) {
        if (li < n) {
            partial[li] += partial[li + n];
        }
        workgroupBarrier();
    }
    if (li != 0u) {
        return;
    }
    // exposureF.glsl: the brighter the scene up to the coefficient, the
    // closer to the lowest exposure, on a square curve
    let average = partial[0].x / (GRID * GRID);
    let level = exp2(partial[0].y / (GRID * GRID));
    let max_l = max(p.b.x, 1e-4);
    let l = clamp(average, 0.0, max_l) / max_l;
    let curve = mix(p.b.z, p.b.y, l * l);
    var goal = curve;
    // An Aurora difference, on purpose: a truly dark scene stays dark, where the
    // Legacy Viewer lifts it to its highest exposure. Dim interiors and daylight
    // keep the Legacy Viewer's exposure. Not on a sky without exposure (range 1)
    if (p.b.z > 1.0) {
        if (p.c.z > 0.0) {
            goal *= dark_factor(level, p.c.z, p.c.w);
        } else {
            goal *= mix(0.4, 1.0, smoothstep(0.003, 0.015, average));
        }
    }
    // AURORA_EXPOSURE_LOCK: that value whatever the scene (exposure.rs sends
    // it with no easing); the average is still measured, for the log
    if (p.c.y > 0.0) {
        goal = p.c.y;
    }
    // USE_LAST_EXPOSURE: eased towards with the speed of
    // RenderDynamicExposureSpeedError / SpeedTarget
    let prev = state[0];
    var s = goal;
    var kept = curve;
    if (p.a.w < 0.5 && prev > 0.0 && prev == prev) {
        let step = 1.0 - exp(-p.b.w * p.a.x);
        s = mix(prev, goal, step);
        kept = mix(state[5], curve, step);
    }
    state[0] = s;
    state[1] = goal;
    state[2] = average;
    state[3] = s * p.c.x;
    state[4] = level;
    state[5] = kept;
}
