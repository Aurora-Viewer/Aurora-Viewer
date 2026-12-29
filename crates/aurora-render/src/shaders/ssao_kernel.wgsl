// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/aoUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.


// PCG hash of a pixel, in [0, 1): white noise like LL's random noise map
// (a structured noise shows as stripes through the blur).
fn pixel_noise(px: vec2<i32>) -> f32 {
    var h = u32(px.x & 127) | (u32(px.y & 127) << 7u);
    h = h * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h) / 4294967296.0;
}

// getKern: exponentially (^2) distant taps spread around the pixel, in
// pixels of the full resolution target (times the scale). Taps 8..15 are
// Aurora's higher quality option: the same rings turned by 22.5 degrees,
// in between LL's distances.
fn ao_kernel(i: i32) -> vec2<f32> {
    let dirs = array<vec2<f32>, 8>(
        vec2<f32>(-1.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, -1.0),
        vec2<f32>(0.7071, 0.7071), vec2<f32>(-0.7071, -0.7071), vec2<f32>(-0.7071, 0.7071), vec2<f32>(0.7071, -0.7071));
    let k = i & 7;
    var d = dirs[k];
    var r = f32(k + 1) * 0.125;
    if (i >= 8) {
        // rotate by 22.5 degrees, half a step closer
        d = vec2<f32>(d.x * 0.92388 - d.y * 0.38268, d.x * 0.38268 + d.y * 0.92388);
        r -= 0.0625;
    }
    return d * r * r;
}
