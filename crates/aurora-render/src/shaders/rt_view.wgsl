// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/shadowUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// The view the ray-traced passes start from (rt_shadows.rs `source`): a
// pixel's world position and normal from the single-sample depth prepass.
// Each shader that takes it declares `depth_tex` and a `params` uniform with
// `world_from_clip` (this frame's projection inverted, with the prepass's
// jitter), `camera` (xyz the eye) and `screen` (width, height and their
// inverses), and comes after rt_common.wgsl (`tex_clock`).

fn unproject(pixel: vec2<i32>, depth: f32) -> vec3<f32> {
    let ndc = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw * vec2<f32>(2.0, -2.0)
        + vec2<f32>(-1.0, 1.0);
    let world = params.world_from_clip * vec4<f32>(ndc, depth, 1.0);
    return world.xyz / world.w;
}

// A pixel's place from the eye (`params.camera`). `unproject`'s is told to
// a float's precision at the eye's own place in the region, 0.015 mm at
// 200 m, which is the width of a pixel seen from very close (a zoom on a
// face narrows the view to a few degrees): the difference of two
// neighbours was then noise, and so were the normal and the pixel's size
// made from it, which showed as specks in the lamps' shadows and in the
// indirect light. The eye's place is taken out of each column before they
// are summed, so only what is left of it, the same for every pixel,
// carries that error.
fn from_eye(pixel: vec2<i32>, depth: f32) -> vec3<f32> {
    let ndc = (vec2<f32>(pixel) + vec2<f32>(0.5)) * params.screen.zw * vec2<f32>(2.0, -2.0)
        + vec2<f32>(-1.0, 1.0);
    return from_eye_ndc(ndc, depth);
}

fn from_eye_ndc(ndc: vec2<f32>, depth: f32) -> vec3<f32> {
    let m = params.world_from_clip;
    let eye = params.camera.xyz;
    let place = (m[0].xyz - eye * m[0].w) * ndc.x + (m[1].xyz - eye * m[1].w) * ndc.y
        + (m[2].xyz - eye * m[2].w) * depth + (m[3].xyz - eye * m[3].w);
    return place / (m[0].w * ndc.x + m[1].w * ndc.y + m[2].w * depth + m[3].w);
}

// The width of a pixel on the surface at `pixel` (m).
fn pixel_width(pixel: vec2<i32>, depth: f32) -> f32 {
    return distance(from_eye(pixel + vec2<i32>(1, 0), depth), from_eye(pixel, depth));
}

fn depth_at(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(params.screen.xy);
    return textureLoad(depth_tex, clamp(pixel, vec2<i32>(0), size - vec2<i32>(1)), 0);
}

// The surface's normal from depth: on each axis, the side whose two
// neighbours lie on the pixel's own plane. Depth is affine across the
// pixels of a plane (it goes as 1 / distance), so the two neighbours of a
// side on the same plane carry it on to the pixel, 2·d1 − d2 = depth,
// while a side across an edge or a crease does not. Taking the neighbour
// nearer in depth instead held at an edge, but not at a crease: where a
// floor meets a wall that faces the eye, the wall's pixel above a floor
// pixel is nearer in depth than the floor's below it, which recedes
// faster. The floor pixels along the seam then took a normal half the
// wall's, every few pixels where the seam passed near their centre, and
// their lamps were weighed and their rays tested for that surface: red
// dots along the seams of a closed room under a lamp outside (2026-11-22,
// grid report). (The test of atyuwen's "Accurate normal reconstruction
// from depth buffer", 2021.) The places are taken from the eye
// (`from_eye`).
//
// A pixel of the ground seen between the leaves of a tree close to the eye
// can have no such side on an axis, nor lie on the line between its two
// neighbours: they are leaves, metres nearer. The step to one of them is
// no step along the ground, and the normal it gave could face away from it:
// the pixel's rays then started under the ground, where every one is
// stopped, and once the tree was past, the ground kept a dark dot in the
// place of each gap for as long as its history lasts (2026-12-21, grid).
// Such an axis is left out (`axis_step`): the normal faces the eye as far
// as the other axis' step lets it, and that is on the eye's side of the
// surface whatever its true normal. `AURORA_RT_AB`'s `gap` takes it back.
fn normal_at(pixel: vec2<i32>, depth: f32) -> vec3<f32> {
    let here = from_eye(pixel, depth);
    let eye = -normalize(here);
    let bend = STEP_BEND * depth * distance(from_eye(pixel + vec2<i32>(1, 0), depth), here) / length(here);
    let x = axis_step(pixel, depth, here, vec2<i32>(1, 0), bend);
    let y = axis_step(pixel, depth, here, vec2<i32>(0, 1), bend);
    // A pixel with the sky on both sides of both axes (the tip of a leaf
    // one pixel wide against the sky) faces the eye. Decided on the depths,
    // not by testing the normal for a NaN, which a driver may fold away
    // (object.wgsl `blend_nan`): a NaN normal here reaches the denoiser's
    // guide, the suspect for the black blocks on an RX 9070 XT (#5173).
    var n = eye;
    if (x.w > 0.5 && y.w > 0.5) {
        let c = cross(y.xyz, x.xyz);
        if (dot(c, c) > 0.0) {
            n = normalize(c);
        }
    } else if (x.w + y.w > 0.5 && !gaps_as_before()) {
        let along = select(y.xyz, x.xyz, x.w > 0.5);
        let across = eye - along * (dot(eye, along) / dot(along, along));
        if (dot(across, across) > 1e-8) {
            n = normalize(across);
        }
    }
    if (dot(n, here) > 0.0) {
        n = -n;
    }
    return n;
}

// (in the word of the eye's place that every pass has: rt_shadows.rs
// `view_word`)
fn gaps_as_before() -> bool {
    return fract(params.camera.w * 8.0) > 0.25;
}

// How far the place of a pixel's neighbour may lie off the line of the
// surface for a step to it to be one along the surface, in pixels' widths
// of depth: the outline of a round thing turns from the eye by some of
// them from one pixel to the next.
const STEP_BEND: f32 = 4.0;

// `normal_at`'s step on the surface from `pixel` (at `here` from the eye)
// to the next one `way`, and 1 where the depths tell one: the side whose
// two neighbours lie on the pixel's plane, or both sides' together where
// the pixel lies on the line between them. `bend`: `STEP_BEND` as a
// difference of depths. A curved mesh seen at a grazing angle strays
// further than that, by a small part of its slope: the pixel after those
// two is asked too then, as two leaves line up with the ground behind them
// by chance now and then, and three hardly ever. A neighbour in the sky
// (reversed depth: 0) is infinitely far, its place a division by zero: it
// tells nothing.
fn axis_step(pixel: vec2<i32>, depth: f32, here: vec3<f32>, way: vec2<i32>, bend: f32) -> vec4<f32> {
    let da = depth_at(pixel - way);
    let db = depth_at(pixel + way);
    let da2 = depth_at(pixel - 2 * way);
    let db2 = depth_at(pixel + 2 * way);
    let off_a = abs(2.0 * da - da2 - depth);
    let off_b = abs(2.0 * db - db2 - depth);
    let after = da <= 0.0 || (db > 0.0 && off_b < off_a);
    let side = select(da, db, after);
    if (side <= 0.0) {
        return vec4<f32>(0.0);
    }
    let off = select(off_a, off_b, after);
    let stray = 0.05 * abs(side - depth);
    var on = off <= bend || gaps_as_before();
    if (!on && off <= stray) {
        let next = select(da2, db2, after);
        on = abs(2.0 * next - depth_at(pixel + select(-3, 3, after) * way) - side) <= stray + bend;
    }
    if (on) {
        if (after) {
            return vec4<f32>(from_eye(pixel + way, db) - here, 1.0);
        }
        return vec4<f32>(here - from_eye(pixel - way, da), 1.0);
    }
    if (da > 0.0 && db > 0.0 && abs(da + db - 2.0 * depth) <= bend) {
        return vec4<f32>(0.5 * (from_eye(pixel + way, db) - from_eye(pixel - way, da)), 1.0);
    }
    return vec4<f32>(0.0);
}

// A pixel's footprint: the part of its surface it shows, half a pixel each
// way around `here`, its centre's place from the eye. `left`, `right`, `up`
// and `down` are what a whole pixel that way moves the place by, zero where
// the surface does not go on that way: across an edge or a crease, where
// the next pixels are another surface's (`normal_at`'s test). A point
// taken beyond such a side would stand in the air past an edge, or within
// the wall a floor meets, whose lit face would stop its ray to the sun.
struct Footprint {
    here: vec3<f32>,
    left: vec3<f32>,
    right: vec3<f32>,
    up: vec3<f32>,
    down: vec3<f32>,
};

// What a pixel towards `step` moves the place by, zero where the two
// pixels that way do not lie on the plane of `pixel`. Depth is affine
// across a plane's pixels (`normal_at`): 2·d1 − d2 = depth, to a float's
// rounding and, on a curved mesh, to a small part of its slope.
fn footprint_side(pixel: vec2<i32>, depth: f32, here: vec3<f32>, step: vec2<i32>) -> vec3<f32> {
    let d1 = depth_at(pixel + step);
    let d2 = depth_at(pixel + 2 * step);
    if (d1 <= 0.0 || d2 <= 0.0 || abs(2.0 * d1 - d2 - depth) > 0.05 * abs(d1 - depth) + 1e-6 * depth) {
        return vec3<f32>(0.0);
    }
    return from_eye(pixel + step, d1) - here;
}

fn footprint(pixel: vec2<i32>, depth: f32) -> Footprint {
    let here = from_eye(pixel, depth);
    return Footprint(
        here,
        footprint_side(pixel, depth, here, vec2<i32>(-1, 0)),
        footprint_side(pixel, depth, here, vec2<i32>(1, 0)),
        footprint_side(pixel, depth, here, vec2<i32>(0, -1)),
        footprint_side(pixel, depth, here, vec2<i32>(0, 1)),
    );
}

// The place from the eye of the footprint's point `at` from its centre
// (pixels, within half a pixel each way).
fn footprint_point(f: Footprint, at: vec2<f32>) -> vec3<f32> {
    return f.here + select(f.left, f.right, at.x > 0.0) * abs(at.x) + select(f.up, f.down, at.y > 0.0) * abs(at.y);
}

// The mesh's smooth normal, the shading's without its normal map, from
// the xy of the depth prepass's normals target (object.wgsl `depth_normal`,
// as gtao.wgsl `oct_decode` reads it).
fn mesh_normal(packed: vec2<f32>) -> vec3<f32> {
    let e = vec2<f32>(packed.x - select(0.0, 2.0, packed.x > 1.5), packed.y) * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// fs_sky_layer stores a 10-bit octahedral normal plus one, with bit 10
// tagging a direct-only fiber receiver. Binary16 represents 2048 exactly.
fn direct_only_layer(code: f32) -> bool { return abs(code) > 1024.0; }

// How far off its surface a ray from a pixel starts (m), and how much
// further by metre from the eye. The least that keeps the start outside
// the level its surface is traced in: an avatar's follows its pose to
// rt_shadows.rs `DRIFT_LEAST` and `DRIFT_FAR` a metre, and the part of
// the lift along the normal is cos 45° of it at least (`ray_origin`); far
// away the depth is coarser. It was a centimetre, and 2 mm a metre, which
// hid a pose a centimetre late; a shadow then began that far from what
// cast it. What stood nearer a surface than the lift cast nothing on it
// (a nose's wing on the cheek, a collar on the neck), and in a crease
// narrower than the lift the start went through the other side, where
// every ray is stopped by the face it leaves through: a ragged dark edge
// (`AURORA_DEMO_LAMP_WALK=crease`).
const LIFT_LEAST: f32 = 0.0003;
const LIFT_FAR: f32 = 0.0015;
// The same where a skeleton's level is late: one that waits its turn to be
// built again is traced in an older pose than it is drawn in (a group, on
// a card with no time to pose it whole each frame), so its skin took the
// shadow of its own level. From where the nearest such skeleton stands, a
// ray starts where it did before, which hides a pose that late; what is
// nearer the eye keeps its start, and all does again once every level is
// in its pose (rt_shadows.rs `ray_late`, by rt_common.wgsl `tex_clock`).
// `LATE_EDGE`: the distance the one start takes to become the other (m).
const LIFT_LATE: f32 = 0.01;
const LIFT_LATE_FAR: f32 = 0.002;
const LATE_EDGE: f32 = 1.0;

// Where a ray from the pixel at `world` starts: off the surface along its
// normal bent towards the eye (the depth's normal is a face's, so on curved
// meshes, avatars most of all, the eye's side is the one surely outside).
fn ray_origin(world: vec3<f32>, n: vec3<f32>, dist: f32) -> vec3<f32> {
    let off = normalize(n + normalize(params.camera.xyz - world));
    let lift = ray_lift(dist);
    return world + off * lift;
}

// How far off its surface the ray of a pixel `dist` from the eye starts.
fn ray_lift(dist: f32) -> f32 {
    var lift = LIFT_LEAST + LIFT_FAR * dist;
    // (a float's bits: no level is late, as on most frames)
    if (tex_clock.z != 0u) {
        let late = bitcast<f32>(tex_clock.z) * smoothstep(-LATE_EDGE, 0.0, dist - bitcast<f32>(tex_clock.w));
        lift = mix(lift, LIFT_LATE + LIFT_LATE_FAR * dist, late);
    }
    return lift;
}

// How far along a ray from a pixel the layers lying on its surface reach
// (m): from where the ray rises above it as high as common.wgsl
// `layer_on_surface` holds a layer to be on the surface. `flat` is the
// surface's normal, `dist` its distance from the eye.
// - A lamp's ray (rt_lights.wgsl `pane_passes`): a blended layer takes
//   this surface's share of the lamps (common.wgsl `local_traced`), so
//   with its own glass in it a sea's foam on the sand went dark in its own
//   shadow (2026-11-22, grid report of beta6). Its shadow on the surface
//   under it is left with it: the Legacy Viewer shadows no point light.
// - The sun's (rt_shadows.wgsl, `lies_on`): a layer lying on the surface
//   casts nothing on it, as in the shadow maps, which draw the faces with
//   alpha as far behind their place as what lies that near a surface
//   (object.wgsl `layer_push`; the Legacy Viewer's RenderShadowOffset and
//   RenderShadowBias, shadowUtil.glsl `sampleDirectionalShadow` and
//   `pcfShadow`). The stacked layers of a sea's waves cast brown patches
//   on the sand where the maps show none (2026-11-22, grid report of
//   beta7).
fn lying_on(flat: vec3<f32>, dir: vec3<f32>, dist: f32) -> f32 {
    let height = 2.0 * max(LAYER_REACH, 0.01 * dist);
    let rise = dot(flat, dir);
    // (a ray into the surface meets its opaque side first)
    return select(height / rise, 0.0, rise <= 0.0);
}

// common.wgsl `SCREEN_LAYER_REACH`.
const LAYER_REACH: f32 = 0.03;

// Whether candidate `c` of a sun ray from a pixel whose surface's normal
// is `flat` is a layer lying on that surface: met within `lying`
// (`lying_on`) and turned as the surface (within about 25°), as the sheets
// of a sea's waves and foam over the sand. A wall or a plant rising from
// the surface is not, and casts. Nor is a face drawn from one side that
// the ray meets from its front: a layer lying on the surface is met from
// behind by the ray that leaves the surface, and a front is a way into
// what the face closes. A worn mesh body's skin is alpha-masked under its
// bakes and met from both sides (rt_shadows.rs: the posed level is not
// culled), and a grazing ray, whose reach is long (`lying_on`), crossed the
// low swell of skin before it in and out as two layers, wherever that skin
// was turned like the facet the ray left: the sun came through in the
// shapes of those facets, and the edge of the shadow down a body's side was
// saw-toothed (the demo's mesh body, its skin masked). Asked before the
// face's surface is read. Only the alpha-masked and blended faces come
// here (the traversal commits the opaque ones itself): an opaque sheet
// lying on a surface still casts.
fn lies_on_at(c: RayIntersection, h: Hit, dir: vec3<f32>, flat: vec3<f32>, lying: f32) -> bool {
    if (c.t >= lying) {
        return false;
    }
    // (`AURORA_RT_AB`'s `fold` taken out, rt_shadows.rs `ab_fold_off`: from
    // either side, as before)
    if (c.front_face && !two_sided(h.record) && (tex_clock.w & 16u) == 0u) {
        return false;
    }
    let s = surface_at(h.record, h.primitive, c.barycentrics, dir);
    return abs(dot(s.normal, flat)) > LAYER_TURN;
}

fn lies_on(c: RayIntersection, posed: bool, dir: vec3<f32>, flat: vec3<f32>, lying: f32) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE || c.t >= lying) {
        return false;
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    return lies_on_at(c, h, dir, flat, lying);
}
const LAYER_TURN: f32 = 0.9;

// What a pane of glass (the candidate `c` of a sun ray, as `lies_on`)
// leaves of the sun's light on the surface it lies near (rt_common.wgsl
// `glass_passes`), and in w the share of its shadow it casts there: none
// where it lies on the surface, all from twice as far off or turned
// LAYER_TURN_CLEAR from it, a share in between. The shadow maps' biases end
// no more sharply, and a pane's shadow may be any share. How far off it
// lies is measured from the pane's own smooth face, not from the facet
// under it. A yes or a no measured from the facet drew the facets of a sky
// dome whose layer of clouds hangs about that far before its backdrop:
// dark lines along their edges, and blocks that came and went
// (2026-12-13, grid).
fn layer_passes(c: RayIntersection, posed: bool, dir: vec3<f32>, flat: vec3<f32>, lying: f32) -> vec4<f32> {
    // (`AURORA_RT_AB`'s `layer`, rt_shadows.rs `ab_layer_off`: the yes or no)
    if ((tex_clock.w & 8u) != 0u) {
        if (lies_on(c, posed, dir, flat, lying)) {
            return vec4<f32>(1.0, 1.0, 1.0, 0.0);
        }
        let leaves = glass_passes(c, posed, dir);
        if (c.kind == RAY_QUERY_INTERSECTION_TRIANGLE) {
            // (for the ray view: a pane clear of the surface)
            pane_note(c.t, hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index).record, 1.0, 0.0, 0.0, leaves);
        }
        return vec4<f32>(leaves, 1.0);
    }
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return vec4<f32>(1.0, 1.0, 1.0, 0.0);
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    let s = surface_at(h.record, h.primitive, c.barycentrics, dir);
    // (`lying_on`'s height: 0 for a ray into the surface, which nothing lies on)
    let height = lying * dot(flat, dir);
    var near = 0.0;
    var along = 0.0;
    if (height > 0.0) {
        let off = c.t * abs(dot(s.normal, dir));
        near = 1.0 - smoothstep(height, 2.0 * height, off);
        along = smoothstep(LAYER_TURN_CLEAR, LAYER_TURN, abs(dot(s.normal, flat)));
    }
    let casts = 1.0 - near * along;
    if (casts <= 0.0) {
        return vec4<f32>(1.0, 1.0, 1.0, 0.0);
    }
    let leaves = pane_leaves(h.record, s.uv);
    pane_note(c.t, h.record, height, near, along, leaves);
    return vec4<f32>(mix(vec3<f32>(1.0), leaves, casts), casts);
}

// The cosine from which a pane near a surface casts its whole shadow on it.
const LAYER_TURN_CLEAR: f32 = 0.8;

// Two numbers in [0, 1) for a pixel's point on a light's disc this frame
// (rt_shadows.wgsl's sun, rt_lights.wgsl's lamps): a sequence that fills
// the disc evenly from frame to frame (two of R3's three, Roberts 2018:
// rt_lights.wgsl `turn` is the third), from a start that differs evenly
// from a pixel to its neighbours (interleaved gradient noise, Jimenez
// 2014).
fn ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn disc_point(id: vec2<u32>, frame: u32) -> vec2<f32> {
    let p = vec2<f32>(id);
    let start = vec2<f32>(ign(p), ign(p.yx + vec2<f32>(31.0, 17.0)));
    let step = vec2<f32>(vec2<u32>(frame * 2882110345u, frame * 2360945575u) >> vec2<u32>(8u)) / 16777216.0;
    return fract(start + step);
}
