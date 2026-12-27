// The shadow of a light with a size (the photo mode's softbox), from the one
// map drawn from its centre: the share of the light's disc that the point
// sees, every ray to the disc tested against the casters on its own way.
//
// Heights over the point are written t = z / c - 1, for a surface at distance
// c along the light's axis and the point at distance z: 0 at the point, 1
// halfway to the light. The stored depth is a + b / c, so t grows evenly with
// it, and in the map a ray is a straight line: the one to the place r of the
// disc is over the offset r * t at the height t. Therefore
// - the rays of one direction of the disc all pass over the same line of the
//   map: each read along it serves every one of them;
// - a caster of height t seen from s0 to s1 on that line blocks the rays from
//   r = s0 / t to s1 / t. One that only just comes within reach blocks the
//   outermost rays alone, then more as it comes nearer: the light has no
//   step. And one far above does not blur the edge of one that touches, since
//   each has its own height, never a mean.
// The rays of a direction are the bits of a word, equal shares of the disc:
// two casters in the way of the same ray count once. This is backprojection
// (Guennebaud, Barthe, Paulin, "Real-time Soft Shadow Mapping by
// Backprojection", 2006) on a mask of the light (Schwarz, Stamminger, "Bitmask
// Soft Shadows", 2007), one line of the disc at a time.
//
// What the light's centre does not see is not in the map, and is guessed. A
// ray that comes out from under a caster over a lower one is blocked, as if
// the lower one, or the side of the first, went on underneath; one that comes
// out over the point's own surface is lit. What this costs is below, in shares
// of the light, under a lamp 3 m over the floor: "at most" is the limit that
// softbox_shadow_tests.rs holds over all the scenes of a test, and the rest is
// said to be an example.
// - a caster that touches leaks no light beside the edge of a far one. But
//   where a far one hides the edge of a lower one, the light that passes
//   between them is lost. Between two long edges that meet, or overlap by up
//   to 5 cm: a half too dark at most. Beside an arm 1.2 to 1.8 m up laid over
//   the edge of a torso: less, but wide, and more the nearer the arm is to the
//   light; 0.23 at most with a softbox of 1 m, over 54 cm of floor at most,
//   and 0.2 over 92 cm with one of 2 m;
// - what such a hidden edge stops is let through where the rays come out over
//   the floor: in the shadow of the same torso, 0.47 too light at most with a
//   softbox of 1 m, over 60 cm at most, and 0.48 over 72 cm with one of 2 m;
// - the sides of a post turned away from the light stop nothing: right behind
//   it, a third of the light too much at most with a softbox of 1 m, and a half
//   with one of 2 m;
// - a caster hidden whole casts nothing.
// In a skybox, what the rounding of the map cannot tell from a surface is no
// caster on it (see softbox_point): the farther the lamp, the more centimetres
// that is, and the contact shadow of what stands so low is lost. Examples, each
// in a test: a plate 3 cm over the floor casts nothing 2500 m up and 6 m from the
// lamp, 4000 m up and 10 m away, nor 2040 m up and 14 m away; its shadow is whole
// from 5, 8 and 12 cm. In between, how the card rounds decides.
// And some grain is left. A pixel whose reads miss a thin caster is lit whole,
// a white dot in its shadow. Around one alone (an arm 8 cm wide from 0.4 to 2 m
// up, a stand 4 cm wide 1 m up, a pole 5 cm wide 1.8 m up), fewer than 1 pixel
// in a thousand is more than 0.05 from the mean. Where the reads are too few
// there are more; examples, in a thousand, with a softbox of 1 m and of 2 m: 10
// and 36 around an arm 2 m up over a torso, 8 and none around one four fifths of
// the way to the light, 17 and 128 under eight slats 4 cm wide. From pixel to
// pixel the light deviates by 0.05 at most at the foot of a post and around an
// arm over a torso, and by 0.03 at most in the other tests that measure it.

// The reads of the search for casters, for a light of 1 m or less. The larger
// the light, the farther they spread, and the more of them it takes to meet a
// caster as thin as an arm: in proportion above 1 m, twice as many at 2 m, the
// largest.
const SOFTBOX_SEARCH: u32 = 64u;
// The reads of the filter: directions of the disc, and reads along each.
const SOFTBOX_WAYS: u32 = 16u;
const SOFTBOX_READS: u32 = 8u;
// The reads kept for where the others are not enough. A search that found
// nothing within reach looks again with them: most of the thin casters that it
// missed are met there, and a pixel in a shadow already found pays nothing for
// it. What is left closes in on the edges between the reads of the filter,
// shared by all its directions.
// So a pixel takes at most 64 + 64 + 16 * 8 = 256 reads up to 1 m and 320 at
// 2 m, and 128 to 192 where there is no caster at all.
const SOFTBOX_SPARE: u32 = 64u;
// The point is moved this far along its normal (m).
const SOFTBOX_LIFT: f32 = 0.01;
// What must be this much nearer the light than the point's plane to cast (m).
const SOFTBOX_MARGIN: f32 = 0.01;
// The height up to which a caster is followed over its whole reach: six
// sevenths of the way to the light.
const SOFTBOX_TOP: f32 = 6.0;

// A point in the light's map. Offsets from it are in radii of the light, a
// metre at the point being 1 / radius: a caster of height t then reaches the
// point from an offset of t at most.
struct SoftboxPoint {
    uv: vec2<f32>, // in the map, 0 to 1
    depth: f32,
    radius: vec2<f32>, // the light's, in map units
    plane: vec2<f32>, // the depth the point's own plane gains per map unit
    margin: f32, // SOFTBOX_MARGIN in depth
    height: f32, // the height of a unit of depth
    origin: vec2<f32>, // the map in the atlas, in texels
    side: f32,
}

// The direction `turns` round the disc (1 a full turn).
fn softbox_way(turns: f32) -> vec2<f32> {
    return vec2<f32>(cos(6.28318531 * turns), sin(6.28318531 * turns));
}

// The direction `way`, at the part `part` (0 to 1) of its share of the disc.
fn softbox_fan(way: u32, part: f32) -> vec2<f32> {
    return softbox_way((f32(way) + part) / f32(SOFTBOX_WAYS));
}

// The height of the caster that the light's centre sees at the offset `o`; 0
// where it sees the point's own surface, one behind it, or nothing.
fn softbox_caster(map: texture_depth_2d, p: SoftboxPoint, o: vec2<f32>, least: f32) -> f32 {
    let local = clamp(p.uv + o * p.radius, vec2<f32>(0.5 / p.side), vec2<f32>(1.0 - 0.5 / p.side));
    let at = vec2<i32>(floor(p.origin + local * p.side));
    let stored = textureLoad(map, at, 0);
    // against the plane where the texel was drawn, at its centre
    let centre = (vec2<f32>(at) + 0.5 - p.origin) / p.side;
    let casts = stored < 1.0 && stored < p.depth + dot(p.plane, centre - p.uv) - p.margin;
    let t = (stored - p.depth) * p.height;
    return select(0.0, max(t, least), casts && t > 0.0);
}

// The rays of a direction that go nearer the centre of the disc than `r` (in
// its radii). `dither`, 0 to 1, rounds each direction its own way.
fn softbox_within(r: f32, dither: f32) -> u32 {
    let count = u32(32.0 * min(r * r, 1.0) + dither);
    return select((1u << (count & 31u)) - 1u, 0xffffffffu, count > 31u);
}

// A direction of the disc, as far as its line of the map has been read.
struct SoftboxLine {
    caster: f32, // the height last read, 0 for none
    over: u32, // the rays that were above it where it began
    blocked: u32,
}

// The line goes on, from the offset `edge`, over a caster of height `next` (0:
// none).
fn softbox_step(line: SoftboxLine, next: f32, edge: f32, dither: f32) -> SoftboxLine {
    var to = line;
    var under = 0u; // the rays that come out from under the last caster
    if (line.caster > 0.0) {
        // those below it where it began and above it where it ends went
        // through it
        let passed = softbox_within(edge / line.caster, dither);
        to.blocked |= passed & ~line.over;
        under = ~passed;
    }
    to.caster = next;
    to.over = 0xffffffffu;
    if (next > 0.0) {
        to.over = softbox_within(edge / next, dither);
        // out over a lower one: blocked by what it hides (see the top)
        to.blocked |= under & to.over;
    }
    return to;
}

// The point `q` of a surface of normal `n` in the map of matrix `m`.
//
// The stored depth is a + b / distance. In a skybox, thousands of metres up,
// the clip z and w are each the difference of two numbers of that size, good
// to a quarter of a millimetre: nothing for a distance, but centimetres once
// it is in the depth, where all but the lamp's first metres is within a few
// hundredths of 1. Since a is close to 1, z and w are nearly the same: z - w
// is taken from the matrix first, where that loses nothing, and the depth is
// 1 + (z - w) / w.
fn softbox_point(m: mat4x4<f32>, q: vec3<f32>, n: vec3<f32>, origin: vec2<f32>, side: f32, light: f32) -> SoftboxPoint {
    let row_x = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row_y = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let row_z = vec3<f32>(m[0].z, m[1].z, m[2].z);
    let row_w = vec3<f32>(m[0].w, m[1].w, m[2].w);
    let lp = m * vec4<f32>(q, 1.0);
    let z = lp.w;
    let ndc = lp.xy / z;
    let less = row_z - row_w;
    let over = dot(less, q) + (m[3].z - m[3].w);
    let b = over - dot(less, row_w) / max(dot(row_w, row_w), 1e-12) * z;
    let across = row_x / max(dot(row_x, row_x), 1e-12);
    let down = row_y / max(dot(row_y, row_y), 1e-12);
    // how much the surface faces the ray from the light, for a metre of the
    // axis: 1 / distance grows evenly over a plane, by what its normal leans
    let facing = dot(n, row_w / max(dot(row_w, row_w), 1e-12) + ndc.x * across + ndc.y * down);
    var p: SoftboxPoint;
    p.uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    p.depth = 1.0 + over / z;
    p.radius = 0.5 * light * vec2<f32>(length(row_x), length(row_y)) / z;
    p.plane = vec2<f32>(0.0);
    if (abs(facing) > 1e-5) {
        p.plane = 2.0 * b / (z * facing) * vec2<f32>(dot(n, across), -dot(n, down));
    }
    // the map was drawn from the clip z itself, good to a step of a 32-bit
    // float of the size of the world's coordinates (it doubles at each power
    // of two): what lies within that step is no caster
    let digit = exp2(floor(log2(max(dot(abs(row_z), abs(q)), 1e-3)))) * 1.1920929e-7;
    p.margin = max(max(SOFTBOX_MARGIN * abs(b) / z, digit) / z, 1e-6);
    p.height = z / b;
    p.origin = origin;
    p.side = side;
    return p;
}

// What the search has found: the nearest and the farthest reach the filter must
// read for, the height of what covers the point itself (`far` and `centre`: 0
// for no caster), whether a caster was met within its reach of the point, and
// the reads left of SOFTBOX_SPARE.
struct SoftboxFound {
    near: f32,
    far: f32,
    centre: f32,
    within: bool,
    spare: u32,
}

// A read of the search, in the direction `turns`, at the offset `away` (0: on
// the point itself).
fn softbox_search(map: texture_depth_2d, p: SoftboxPoint, found: SoftboxFound, turns: f32, away: f32, least: f32) -> SoftboxFound {
    var to = found;
    let caster = softbox_caster(map, p, softbox_way(turns) * away, least);
    if (away == 0.0) {
        to.centre = caster;
    }
    if (caster > 0.0) {
        // one out of reach asks for reads fine enough to keep its edge out of
        // reach
        to.near = min(to.near, max(caster, away / 1.5));
        // its edge may be nearer than the read that meets it: found from three
        // times its reach, or its first rays would go unseen
        if (away < 3.0 * caster) {
            to.far = max(to.far, caster);
        }
        to.within = to.within || away <= caster;
    }
    return to;
}

// The offset of the read of the search that is `step` (0 to 1) of the way
// through it: closer together near the point, where a caster close above has
// its whole reach. Most stay within the light's radius or so, where one as thin
// as an arm is easily missed; the last few go far out, for a caster near the
// light: it is large in the map.
fn softbox_out(step: f32) -> f32 {
    let cube = step * step * step;
    return 1.2 * step * sqrt(step) + (SOFTBOX_TOP - 1.2) * cube * cube * cube * cube;
}

// The search: is there a caster in reach of the point, and which are the nearest
// and the farthest reach the filter must read for? It spaces the filter's reads
// and gives no light itself, so that what it finds in one pixel and not in the
// next changes little. Only a caster so thin that no read meets it is left out
// whole. `light` and `turn` as `softbox_light` has them, `texel` and `least` in
// radii of the light.
fn softbox_find(map: texture_depth_2d, p: SoftboxPoint, light: f32, turn: f32, texel: f32, least: f32) -> SoftboxFound {
    let begin = fract(5.0 * turn + 0.5);
    // (not a whole number between two sizes: the spiral of the reads tightens
    // evenly as the light grows, and no size shows a jump)
    let reads = f32(SOFTBOX_SEARCH) * clamp(2.0 * light, 1.0, 2.0);
    var found = SoftboxFound(SOFTBOX_TOP, 0.0, 0.0, false, SOFTBOX_SPARE);
    for (var i = 0u; i < SOFTBOX_SEARCH; i++) {
        // (the first on the point)
        let away = select(max(softbox_out((f32(i) + begin) / reads), texel), 0.0, i == 0u);
        found = softbox_search(map, p, found, 0.38196601 * f32(i) + turn, away, least);
    }
    // the others in a loop of their own: a single one that may stop early costs
    // a light of 1 m more time for the same reads
    if (light > 0.5) {
        for (var i = SOFTBOX_SEARCH; i < 2u * SOFTBOX_SEARCH; i++) {
            let step = (f32(i) + begin) / reads;
            if (step >= 1.0) {
                break;
            }
            found = softbox_search(map, p, found, 0.38196601 * f32(i) + turn, max(softbox_out(step), texel), least);
        }
    }
    // The second look, where the first is thin: evenly over two radii, the reach
    // of a caster two thirds of the way to the light, and the last few up to
    // four, that of one four fifths of the way. What was met out of reach does
    // not spare it: a torso that shades nothing here would hide that the arm
    // over it was missed.
    if (!found.within) {
        for (var i = 0u; i < SOFTBOX_SPARE; i++) {
            let step = (f32(i) + begin) / f32(SOFTBOX_SPARE);
            let cube = step * step * step;
            let away = max(2.0 * sqrt(step) + 2.0 * cube * cube, texel);
            found = softbox_search(map, p, found, 0.38196601 * f32(i) + turn + 0.5, away, least);
            found.spare -= 1u;
            if (found.within) {
                break;
            }
        }
    }
    return found;
}

// The light (1 lit, 0 in the shadow) at `world`, on a surface of normal `n`,
// which faces the centre of the light (common.wgsl `softbox_plane`). A shorter
// one than 1 lifts the point by less; zero is no surface, and the whole disc
// counts.
// `m`: the world in the map's clip space; `origin`, `side`: the map's square
// in the atlas (texels); `light`: the light's radius (m); `turn`, 0 to 1: how
// far the reads are turned.
fn softbox_light(map: texture_depth_2d, m: mat4x4<f32>, world: vec3<f32>, n: vec3<f32>, origin: vec2<f32>, side: f32,
    light: f32, turn: f32) -> f32 {
    let q = world + n * SOFTBOX_LIFT;
    if (dot(vec4<f32>(m[0].w, m[1].w, m[2].w, m[3].w), vec4<f32>(q, 1.0)) <= 0.0) {
        return 1.0;
    }
    let p = softbox_point(m, q, n, origin, side, light);

    let texel = 1.0 / (side * p.radius.x);
    // the least reach: under it, an edge would show the texels
    let least = 1.5 * texel;
    let found = softbox_find(map, p, light, turn, texel, least);
    var spare = found.spare;
    let centre = found.centre;
    var near = found.near;
    var far = found.far;
    if (far == 0.0) {
        return 1.0;
    }
    far = min(far, SOFTBOX_TOP);
    near = min(near, far);

    // The filter's reads: half of them spread evenly over the disc of the
    // nearest reach, 30 % over that of the farthest, 20 % over one halfway in
    // ratio, so that a low caster and a high one each have enough. The square
    // of the offset of the share `u` of the reads is the highest of three
    // lines, `rise * u + start`.
    let area = vec3<f32>(near * near, near * far, far * far);
    let outmost = 0.3 / area.z;
    let middle = outmost + 0.2 / area.y;
    let inmost = middle + 0.5 / area.x;
    let rise = 1.0 / vec3<f32>(inmost, middle, outmost);
    let first = area.x * inmost;
    let second = first + (area.y - area.x) * middle;
    let start = vec3<f32>(0.0, area.x - first * rise.y, area.y - second * rise.z);
    var lit = 0u;
    var open = 0u;
    for (var way = 0u; way < SOFTBOX_WAYS; way++) {
        let shift = fract(0.61803399 * f32(way) + 5.0 * turn);
        let dither = fract(0.75487767 * f32(way) + 3.0 * turn);
        var line: SoftboxLine;
        var last = 0.0; // the offset of the last read, and its part of the fan
        var last_part = 0.0;
        for (var i = 0u; i < SOFTBOX_READS; i++) {
            let share = rise * ((f32(i) + shift) / f32(SOFTBOX_READS)) + start;
            let away = sqrt(max(share.x, max(share.y, share.z)));
            // (the reads of a direction fan out over its share of the disc:
            // in line, they would all cross a straight edge at once, a grain)
            let part = fract(0.61803399 * f32(i) + turn);
            let caster = softbox_caster(map, p, softbox_fan(way, part) * away, least);
            if (i == 0u) {
                // a caster met by the first read goes on inward by its own
                // reach: over the point if it is in reach. No further, or a
                // low one that the search missed, a fold of the surface
                // itself, would shut the whole direction from out of reach.
                // Short of the point, the rays start under what covers it.
                line = SoftboxLine(centre, select(0xffffffffu, 0u, centre > 0.0), 0u);
                let edge = select(0.0, sqrt(max(away * away - caster * caster, 0.0)), caster > 0.0);
                line = softbox_step(line, caster, edge, dither);
            } else {
                // The two reads may be of two surfaces. For the rays that come
                // out from under the last, what counts is what lies right
                // beyond its edge: a strip of floor, however narrow, lights
                // them, the side of a post stops them. Halve the stretch
                // between the reads, or some pixels would meet the strip and
                // others miss it: up to 6 times (a texel or two) while a lower
                // caster shows beyond the edge, 3 once it is the point's own
                // surface. Of an edge that rays go in by, only the place
                // counts: 2 times.
                var to = away;
                var to_part = part;
                var beyond = caster;
                let high = max(caster, line.caster);
                if (min(caster, line.caster) < 0.7 * high && softbox_within(last / high, dither) != 0xffffffffu) {
                    let comes_out = line.caster > caster;
                    let between = 0.5 * (caster + line.caster);
                    for (var k = 0u; k < 6u; k++) {
                        let most = select(2u, select(3u, 6u, beyond > 0.0), comes_out);
                        if (k >= most || spare == 0u || to - last < texel) {
                            break;
                        }
                        spare -= 1u;
                        let half_way = sqrt(0.5 * (last * last + to * to));
                        let half_part = 0.5 * (last_part + to_part);
                        let there = softbox_caster(map, p, softbox_fan(way, half_part) * half_way, least);
                        if ((there >= between) == comes_out) {
                            line = softbox_step(line, there, sqrt(0.5 * (last * last + half_way * half_way)), dither);
                            last = half_way;
                            last_part = half_part;
                        } else {
                            to = half_way;
                            to_part = half_part;
                            beyond = there;
                        }
                    }
                }
                // an edge is taken halfway between two reads, in area
                line = softbox_step(line, beyond, sqrt(0.5 * (last * last + to * to)), dither);
                if (to < away) {
                    line = softbox_step(line, caster, sqrt(0.5 * (to * to + away * away)), dither);
                }
            }
            last = away;
            last_part = part;
        }
        // the last caster goes on past the end of the line: what is still
        // under it goes through it
        let blocked = line.blocked | ~line.over;
        // the part of the disc below the point's own plane gives it no light,
        // shadow or not: it does not count
        let climb = dot(p.plane * p.radius, softbox_fan(way, 0.5)) * p.height;
        let faced = select(0xffffffffu, softbox_within(1.0 / max(climb, 1e-6), dither), climb > 0.0);
        lit += countOneBits(faced & ~blocked);
        open += countOneBits(faced);
    }
    return f32(lit) / f32(max(open, 1u));
}
