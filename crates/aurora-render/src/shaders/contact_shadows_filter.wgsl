// Softens the contact shadows' mask (contact_shadows.wgsl) before the
// shading reads it: each pixel's shadow is decided on its own along one ray,
// so the mask's borders are hard steps of whole pixels, and the gap under a
// hovering foot seen from above is a dotted line one pixel wide (issue 988).
// A 5 x 5 tent over the pixels of the same surface: a neighbour counts as
// far as its depth lies on the plane the pixel's own neighbours describe, so
// the shadow never spreads from the ground onto the caster nor from the
// caster onto the ground behind it (no halo).
//
// A surface turned from the light takes no contact shadow and says nothing of
// the one beside it (`is_turned`): it keeps its 0 and does not count for
// the others. The near side of what stands on the ground is one, and at its
// foot it is still within the tolerance of the ground's plane: counted as
// lit, it opened a pale line between every thing and its shadow.
//
// Two passes. `main` takes the pixels' steps away. `spread` then widens the
// edge with the distance to what casts it, which the march writes beside the
// shadow (`.g`): sharp where a foot meets the ground, softer the further the
// shadow falls from it, as the shadow map's own edge is, so that the two do
// not show as two outlines. The sun's disc alone would give an edge a
// hundredth of that distance wide, under a pixel here.

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var mask_tex: texture_2d<f32>;
@group(0) @binding(2) var out_tex: texture_storage_2d<rgba8unorm, write>;

// Reversed depth: the far plane (the sky) at 0.
const FAR_DEPTH: f32 = 0.0;
// How far off the pixel's plane a neighbour may lie, as a share of the
// pixel's depth (relative depth is relative distance), before it stops
// counting: 1 %, 3 cm at 3 m.
const PLANE_TOLERANCE: f32 = 0.01;
const RADIUS: i32 = 2;
// The workgroup's 8 x 8 pixels and RADIUS around them, read once into
// workgroup memory: depth, and the mask (the shadow, -1 outside the screen
// and on a surface turned from the light, the distance to its caster and the
// march's guesses).
const TILE: i32 = 8 + 2 * RADIUS;
var<workgroup> tile_depth: array<f32, 144>;
var<workgroup> tile_mask: array<vec4<f32>, 144>;
// Whether any pixel of the tile is in contact shadow. Most of the screen has
// none: there the result is lit (a weighted sum of zeros) and the 25 taps are
// skipped, 0.05 ms of the pass's 0.25 at 1920 x 1080 (demo plaza, RTX 4090).
// Off (`Filter::new`, contact_shadows.rs) on the AMD RX 9000 cards, whose
// pass runs without workgroup memory: no atomic there either.
override SKIP_LIT: bool = true;
var<workgroup> any_shadow: atomic<u32>;

// What the mask holds on a surface turned from the light
// (contact_shadows.wgsl `TURNED`): a caster at the march's end, that lays no
// shadow.
const TURNED: vec4<f32> = vec4<f32>(0.0, 1.0, 0.0, 0.0);

fn darkest(mask: vec4<f32>) -> f32 {
    return max(mask.r, max(mask.b, mask.a));
}

fn is_turned(mask: vec4<f32>) -> bool {
    return mask.g > 0.99 && darkest(mask) <= 0.0;
}

fn tile_at(t: vec2<i32>) -> i32 {
    return (t.y + RADIUS) * TILE + t.x + RADIUS;
}

// The smaller of the one-sided slopes: across an edge one side jumps, the
// other follows the surface.
fn slope(before: f32, centre: f32, after: f32) -> f32 {
    let a = centre - before;
    let b = after - centre;
    return select(b, a, abs(a) < abs(b));
}

@compute @workgroup_size(8, 8, 1)
fn main(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let size = vec2<i32>(textureDimensions(out_tex));
    let origin = vec2<i32>(group.xy) * 8 - RADIUS;
    for (var k = i32(index); k < TILE * TILE; k += 64) {
        let q = origin + vec2<i32>(k % TILE, k / TILE);
        let inside = all(q >= vec2<i32>(0)) && all(q < size);
        let c = clamp(q, vec2<i32>(0), size - 1);
        tile_depth[k] = textureLoad(depth_tex, c, 0);
        let mask = textureLoad(mask_tex, c, 0);
        tile_mask[k] = select(vec4<f32>(-1.0, 0.0, 0.0, 0.0), mask, inside && !is_turned(mask));
        if (SKIP_LIT && inside && darkest(mask) > 0.0) {
            atomicOr(&any_shadow, 1u);
        }
    }
    workgroupBarrier();
    let t = vec2<i32>(local.xy);
    let p = origin + RADIUS + t;
    if (any(p >= size)) {
        return;
    }
    let turned = tile_mask[tile_at(t)].r < 0.0;
    if (SKIP_LIT && atomicLoad(&any_shadow) == 0u) {
        // (the tile beside it may have a shadow, which must not take a
        // surface turned from the light for a lit one)
        textureStore(out_tex, p, select(vec4<f32>(0.0), TURNED, turned));
        return;
    }
    let d0 = tile_depth[tile_at(t)];
    if (d0 <= FAR_DEPTH) {
        textureStore(out_tex, p, vec4<f32>(0.0));
        return;
    }
    if (turned) {
        textureStore(out_tex, p, TURNED);
        return;
    }
    let gx = slope(tile_depth[tile_at(t - vec2<i32>(1, 0))], d0, tile_depth[tile_at(t + vec2<i32>(1, 0))]);
    let gy = slope(tile_depth[tile_at(t - vec2<i32>(0, 1))], d0, tile_depth[tile_at(t + vec2<i32>(0, 1))]);
    let tolerance = PLANE_TOLERANCE * d0;
    var sum = 0.0;
    var gap = 0.0;
    var some = 0.0;
    var guess = vec2<f32>(0.0);
    var weight = 0.0;
    for (var j = -RADIUS; j <= RADIUS; j++) {
        for (var i = -RADIUS; i <= RADIUS; i++) {
            let at = tile_at(t + vec2<i32>(i, j));
            let mask = tile_mask[at];
            let expected = d0 + gx * f32(i) + gy * f32(j);
            let off_plane = abs(tile_depth[at] - expected);
            let tent = f32((RADIUS + 1 - abs(i)) * (RADIUS + 1 - abs(j)));
            let w = select(0.0, tent * saturate(1.0 - off_plane / tolerance), mask.r >= 0.0);
            sum += w * mask.r;
            gap += w * darkest(mask) * mask.g;
            some += w * darkest(mask);
            guess += w * mask.ba;
            weight += w;
        }
    }
    // the pixel itself always counts (weight 9 at least); the distance is
    // the mean of the shadow's
    textureStore(out_tex, p, vec4<f32>(sum / weight, gap / max(some, 1e-6), guess / weight));
}

// The march's samples, in pixels: what a distance of 1 is
// (contact_shadows.rs `samples`), or a part of them in the first passes of
// a photo (`spread_lengths`).
override LENGTH: f32 = 60.0;
// How wide the edge gets for each pixel between the shadow and its caster,
// half of it on each side.
const SPREAD: f32 = 0.16;
// The most, in pixels for a march of 60: 5 taps across it, 3.5 apart, over
// what `main` has already smoothed over 5.
const SPREAD_MOST: f32 = 7.0;
// Where the shadows around a pixel are looked for, in pixels for a march of
// 60, along each axis: as far as the widest edge reaches, less what `main`
// spreads.
const LOOK: f32 = 4.0;

fn depth_at(q: vec2<i32>, size: vec2<i32>) -> f32 {
    return textureLoad(depth_tex, clamp(q, vec2<i32>(0), size - 1), 0);
}

// The edges of `main`'s mask widened with the distance to the caster.
@compute @workgroup_size(8, 8, 1)
fn spread(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(out_tex));
    let p = vec2<i32>(id.xy);
    if (any(p >= size)) {
        return;
    }
    // the mean distance of the shadows around: a lit pixel beside a soft
    // edge takes its share of it
    let own = textureLoad(mask_tex, p, 0);
    if (is_turned(own)) {
        textureStore(out_tex, p, own);
        return;
    }
    let scale = LENGTH / 60.0;
    let look = i32(round(LOOK * scale));
    var shadow = darkest(own);
    var gap = shadow * own.g;
    // (the four corners of a square: its sides as well took longer for the
    // same edges)
    for (var k = 0; k < 4; k++) {
        let q = p + vec2<i32>((k & 1) * 2 - 1, (k & 2) - 1) * look;
        if (any(q < vec2<i32>(0)) || any(q >= size)) {
            continue;
        }
        let m = textureLoad(mask_tex, q, 0);
        shadow += darkest(m);
        gap += darkest(m) * m.g;
    }
    let d0 = depth_at(p, size);
    let reach = min(SPREAD * LENGTH * gap / max(shadow, 1e-6), SPREAD_MOST * scale);
    // (nothing to widen: lit all round, the sky, or an edge under the width
    // `main` gives it)
    if (shadow <= 0.0 || d0 <= FAR_DEPTH || reach < 1.0) {
        textureStore(out_tex, p, own);
        return;
    }
    let gx = slope(depth_at(p - vec2<i32>(1, 0), size), d0, depth_at(p + vec2<i32>(1, 0), size));
    let gy = slope(depth_at(p - vec2<i32>(0, 1), size), d0, depth_at(p + vec2<i32>(0, 1), size));
    let tolerance = PLANE_TOLERANCE * d0;
    let step = reach * 0.5;
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var j = -2; j <= 2; j++) {
        for (var i = -2; i <= 2; i++) {
            let o = vec2<i32>(round(vec2<f32>(f32(i), f32(j)) * step));
            let q = p + o;
            if (any(q < vec2<i32>(0)) || any(q >= size)) {
                continue;
            }
            let off_plane = abs(depth_at(q, size) - (d0 + gx * f32(o.x) + gy * f32(o.y)));
            let tent = f32((3 - abs(i)) * (3 - abs(j)));
            let mask = textureLoad(mask_tex, q, 0);
            let w = tent * saturate(1.0 - off_plane / tolerance) * select(1.0, 0.0, is_turned(mask));
            sum += w * mask.rba;
            weight += w;
        }
    }
    // (the distance goes on to the next, wider pass of a photo:
    // contact_shadows.rs `spread_lengths`)
    textureStore(out_tex, p, vec4<f32>(sum.x / weight, gap / shadow, sum.yz / weight));
}

// The mask as it is (`AURORA_CONTACT_SOFT=0`).
@compute @workgroup_size(8, 8, 1)
fn copy(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = vec2<i32>(id.xy);
    if (all(p < vec2<i32>(textureDimensions(out_tex)))) {
        textureStore(out_tex, p, textureLoad(mask_tex, p, 0));
    }
}
