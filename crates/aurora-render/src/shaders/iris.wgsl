// Original copyright notices of the code this file ports or follows, from the
// Alchemy sources (indra/):
//   [Alchemy] newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zanibar (shaped aperture, spherical aberration)
// Alchemy's changes to these sources: Copyright (C) Alchemy Viewer Project.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

// The opening of the lens, which gives what is out of focus its shape: joined
// to the depth of field (dof.wgsl) and to its discs (bokeh.wgsl), so that both
// draw the same one. Its values come from bokeh.rs `iris`: x how many sides
// it has (0: round), y half the angle of a side, z the cosine of that, w the
// share of its disk it covers.

// How far the opening reaches at `angle`, as a share of its disk: the distance
// from the middle of a regular polygon to its side (Alchemy's apertureMask),
// a corner at the top of the image.
fn iris_edge(iris: vec4<f32>, angle: f32) -> f32 {
    if (iris.x < 3.0) {
        return 1.0;
    }
    let side = 2.0 * iris.y;
    let t = angle + 1.57079633;
    return iris.z / cos(t - side * floor(t / side) - iris.y);
}

// How much of its light a blurred point has at `r` of its disk (0 its middle, 1
// its edge) for the lens's `rim`: -1 a soft edge, 0 even, 1 a bright one
// (Alchemy's bokehShapeWeight, its floor included: with none, a pixel whose
// samples are all where the light is 0 would have no colour).
fn iris_light(rim: f32, r: f32) -> f32 {
    if (rim == 0.0) {
        return 1.0;
    }
    return max(1.0 + rim * (2.0 * r * r - 1.0), 0.15);
}
