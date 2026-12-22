// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/app_settings/shaders/class1/deferred/shadowUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed here
// under GPL-3.0-or-later.
// See NOTICE.md.

// The sun's shadow map read against the plane of the surface it falls on:
// for the shading (common.wgsl `cascade_shadow`) and for the soft shadows'
// mask (soft_shadows.wgsl `plane_filter`), each of which joins this file.
//
// A map holds one depth a texel, that of the caster at the texel's centre.
// Compared with the depth of the point shaded, a slanted face shadows itself
// between two centres, unless the casters are pushed back with their slope
// and the point is moved towards the light, as before (and as the Second
// Life viewer: RenderShadowOffset and RenderShadowBias, shadowUtil.glsl
// `sampleDirectionalShadow` and `pcfShadow`). What keeps the face clean also
// lights what is really in the shadow: under a ledge, a balcony or a
// cornice a lit band stayed on the wall, several texels wide and
// saw-toothed by them.
//
// Here each texel is compared with the depth of the receiver's plane at that
// texel's own centre. On the receiver itself the two are the same number,
// whatever its slant, so a fraction of a texel is margin enough, and the
// shadow starts where the caster does. The casters of the cascades are drawn
// without the slope's bias for it (renderer.rs, "shadow exact").
//
// That holds for flat surfaces: walls, floors, ledges, the ground. A round
// mesh (a body, a cloth) is made of small triangles shaded as if they were
// one curve, and the shadow of each on its own plane would show them: crumbs
// of light along every shadow. Such a surface keeps the wide margin, which
// follows its smooth normal (`flat` in `shadow_plane`).

// Width of the shadow filter in metres, the same in every cascade: with a
// filter sized in texels, each cascade (texels from ~6 mm to ~7 cm) had its
// own softness and the cascade borders showed as steps. Firestorm softens
// its shadows in screen space (RenderShadowBlurSize).
const SHADOW_PENUMBRA: f32 = 0.03;

// Taps per axis for a filter spanning `span` (tile coordinates), so that
// two taps are never more than a texel apart: 4 when they already are not,
// up to 7 (a span of six texels, the most `shadow_span` gives).
// Mirrored by `shadow_cull::shadow_taps`, which the tests check.
fn shadow_taps(span: f32, texel: f32) -> u32 {
    return clamp(u32(ceil(span / texel - 1e-3)) + 1u, 4u, 7u);
}

// The width the taps cover, in tile coordinates, in a cascade whose square is
// `radius` metres on each side of its centre and whose texel is `texel`: the
// penumbra spans three spacings of 4 taps, a spacing kept between half a
// texel and two texels.
fn shadow_span(radius: f32, texel: f32) -> f32 {
    let half_uv = SHADOW_PENUMBRA * 0.5 / radius;
    return 3.0 * clamp(half_uv * (2.0 / 3.0), 0.5 * texel, 2.0 * texel);
}

// The margin kept between a texel and the plane, in texels along the light:
// its part under the point, and what a texel of distance from it adds (the
// rounding of the depths, of the plane and of the casters' own transform).
const PLANE_MARGIN: f32 = 0.25;
const PLANE_MARGIN_FAR: f32 = 0.25;
// How square to the light a plane must be (the cosine) for its slope to be
// followed whole, and the least the slope is worked out from: a face the
// light skims shows almost none of it, and its slope runs to infinity.
const PLANE_FACING: f32 = 0.30;
const PLANE_SKIMMED: f32 = 0.08;
// The most the plane may move away over the filter's half width, in texels
// along the light: a steeper one narrows the filter along that axis, down to
// PLANE_LEAST texels, so that its far taps do not compare with a depth the
// plane only has behind the next wall.
const PLANE_REACH: f32 = 5.0;
const PLANE_LEAST: f32 = 0.75;

// How round a surface may be, one over its radius in metres, to be read as
// flat, and from where it is read as round: a wall's normals may lean a
// little from one end to the other, a body turns within a few centimetres.
const PLANE_FLAT: f32 = 0.25;
const PLANE_ROUND: f32 = 1.0;

// The steepest slope a round surface's margin follows, in texels along the
// light per texel: past it (a face the light hardly brightens) the margin
// would reach over a head's height and light the collar under it, pixel by
// pixel.
const ROUND_STEEP: f32 = 4.0;

// How flat a surface is (1 flat, 0 round) from its curvature.
fn plane_flatness(curvature: f32) -> f32 {
    return 1.0 - smoothstep(PLANE_FLAT, PLANE_ROUND, curvature);
}

// The plane of a surface seen from the light, in one cascade.
struct ShadowPlane {
    rise: vec2<f32>, // the depth it gains per texel along the tile's u and v
    unit: f32,       // the depth of one texel's width along the light
    near: f32,       // the margin at the point, in texels
    far: f32,        // what a texel of distance from it adds, in texels
}

// How many texels a plane of normal `n` goes along the light per texel of the
// tile's u and v, and how square it is to the light (the cosine).
fn plane_slope(n: vec3<f32>, row_x: vec3<f32>, row_y: vec3<f32>, row_z: vec3<f32>) -> vec3<f32> {
    let radius = 1.0 / max(length(row_x), 1e-6);
    let along = dot(n, row_z) / max(length(row_z), 1e-12);
    let facing = select(max(along, PLANE_SKIMMED), min(along, -PLANE_SKIMMED), along < 0.0);
    // (the tile's v goes down)
    return vec3<f32>(vec2<f32>(-dot(n, row_x), dot(n, row_y)) * radius / facing, abs(along));
}

// The receiver of normal `face`, `flat` or not (1 to 0; 0 too when the face is
// not known), in the cascade of matrix rows `row_x`, `row_y` and `row_z`
// whose texel is `texel_m` metres. `n`: the surface's smooth normal, `slack`:
// the texels of margin a round surface takes per texel of its slope, which
// casters drawn with the slope's bias already have.
fn shadow_plane(face: vec3<f32>, flat_: f32, n: vec3<f32>, slack: f32, row_x: vec3<f32>, row_y: vec3<f32>, row_z: vec3<f32>, texel_m: f32) -> ShadowPlane {
    var p: ShadowPlane;
    p.unit = texel_m * max(length(row_z), 1e-12);
    let own = plane_slope(face, row_x, row_y, row_z);
    let smooth_ = plane_slope(n, row_x, row_y, row_z);
    // 1 where the light only skims the face: its slope says little
    let skim = 1.0 - smoothstep(PLANE_SKIMMED, PLANE_FACING, own.z);
    p.rise = own.xy * p.unit * flat_;
    let steep = min(max(abs(smooth_.x), abs(smooth_.y)), ROUND_STEEP);
    p.near = mix(2.0 + slack * steep, mix(PLANE_MARGIN, 2.0, skim), flat_);
    p.far = PLANE_MARGIN_FAR * (1.0 - skim) * flat_;
    return p;
}

// The margin of texels `far` texels from the point, as a depth.
fn shadow_plane_margin(plane: ShadowPlane, far: vec4<f32>) -> vec4<f32> {
    return (plane.near + plane.far * far) * plane.unit;
}

// The light a point of the plane takes (1 lit, 0 in the shadow): the same
// filter as `taps` x `taps` bilinear compare taps over `span` (tile
// coordinates), each texel compared with the plane at its centre. `uv`,
// `depth`: the point in the cascade's tile; `atlas`: the map's size in
// texels, its tiles half its width; `nearest`: a sampler that does not
// filter.
//
// The taps' bilinear weights are products of an x and a y part, so each
// texel's weight is worked out once per column and per row, and the texels
// come four at a time: 4 to 16 reads for the 16 to 49 taps they stand for.
fn shadow_plane_light(
    map: texture_depth_2d,
    nearest: sampler,
    cascade: u32,
    uv: vec2<f32>,
    depth: f32,
    span: f32,
    taps: u32,
    plane: ShadowPlane,
) -> f32 {
    let atlas = vec2<f32>(textureDimensions(map));
    let size = atlas.x * 0.5;
    let origin = vec2<f32>(f32(cascade % 2u), f32(cascade / 2u)) * size;
    let p = uv * size;
    let center = 0.5 * f32(taps - 1u);
    // half the taps' width along each axis, in texels
    let full = 0.5 * span * size;
    let steep = max(abs(plane.rise) / plane.unit, vec2<f32>(1e-4));
    let halves = clamp(vec2<f32>(PLANE_REACH) / steep, vec2<f32>(min(PLANE_LEAST, full)), vec2<f32>(full));
    let step = halves / center;
    // the texels a tap touches, in pairs: 8 a side at the widest span
    let reach = halves + 1.0;
    let first = floor(p - reach + 0.5);
    let count = floor(p + reach + 0.5) - first;
    let pairs = min(vec2<i32>(ceil(count * 0.5)), vec2<i32>(4));
    var wx = array<vec2<f32>, 4>();
    var wy = array<vec2<f32>, 4>();
    for (var i = 0; i < 4; i++) {
        let at = first + 2.0 * f32(i) - p;
        let dx = vec2<f32>(at.x + 0.5, at.x + 1.5);
        let dy = vec2<f32>(at.y + 0.5, at.y + 1.5);
        for (var t = 0u; t < taps; t++) {
            let o = (f32(t) - center) * step;
            wx[i] += max(vec2<f32>(1.0) - abs(dx - o.x), vec2<f32>(0.0));
            wy[i] += max(vec2<f32>(1.0) - abs(dy - o.y), vec2<f32>(0.0));
        }
    }
    var sum = 0.0;
    for (var y = 0; y < pairs.y; y++) {
        for (var x = 0; x < pairs.x; x++) {
            // the corner the four texels share, kept inside the tile: past
            // its edge the edge's texels, never those of the tile beside it
            let corner = clamp(first + 2.0 * vec2<f32>(f32(x), f32(y)) + 1.0, vec2<f32>(1.0), vec2<f32>(size - 1.0));
            let stored = textureGather(map, nearest, (corner + origin) / atlas);
            let c = corner - p;
            // (textureGather's order: from the lower left, counterclockwise)
            let dx = vec4<f32>(c.x - 0.5, c.x + 0.5, c.x + 0.5, c.x - 0.5);
            let dy = vec4<f32>(c.y + 0.5, c.y + 0.5, c.y - 0.5, c.y - 0.5);
            let margin = shadow_plane_margin(plane, max(abs(dx), abs(dy)));
            let expected = vec4<f32>(depth) + plane.rise.x * dx + plane.rise.y * dy - margin;
            let lit = select(vec4<f32>(0.0), vec4<f32>(1.0), expected <= stored);
            let w = vec4<f32>(wx[x].x, wx[x].y, wx[x].y, wx[x].x) * vec4<f32>(wy[y].y, wy[y].y, wy[y].x, wy[y].x);
            sum += dot(lit, w);
        }
    }
    return sum / f32(taps * taps);
}
