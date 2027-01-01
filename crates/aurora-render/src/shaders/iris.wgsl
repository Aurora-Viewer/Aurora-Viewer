// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] newview/app_settings/shaders/class1/deferred/cofF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zanibar (shaped aperture, spherical aberration)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// The lens: the circle a point gets, and its opening, which gives what is out of
// focus its shape. Joined to the depth of field (dof.wgsl), to its discs
// (bokeh.wgsl) and to the trails of a light painting (light_trail.wgsl), so that
// all draw the same one.

// Signed circle of confusion of a point `z` metres away, in pixels of the image:
// positive in front of the focus (cofF.glsl's calc_cof: |s - z| / z * f^2 / (N (s
// - f)), divided by the magnification and by a pixel's size at the focus distance).
// That is k (1/z - 1/s), k = scale * s the same at any focus: with a sharp zone from
// `near` to `far` (group focus), s is the zone's nearer end for a point in front of
// it, its farther end for one behind, z itself inside.
fn lens_circle(z: f32, scale: f32, near: f32, far: f32, most: f32) -> f32 {
    let s = clamp(z, near, max(far, near));
    let c = scale * near * (s - z) / (z * s);
    return clamp(c, -most, most);
}

// The opening's values come from bokeh.rs `iris`: x how many sides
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
