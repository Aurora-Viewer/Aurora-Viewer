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
// It is right, to the spacing of the reads, for all that the light's centre
// sees. What a caster hides from the centre is not in the map, and is
// guessed: a ray that comes out from under a caster over a lower one is
// blocked, as if the lower one, or the side of the first, went on underneath;
// one that comes out over the point's own surface is lit. So a caster that
// touches leaks no light beside the edge of a far one, but one hidden whole
// casts nothing, and the foot of a post is lighter than it should be.

// The reads of the search for casters, then of the filter: directions of the
// disc, reads along each, and reads that close in on an edge between two of
// those. 64 + 16 * (10 + 2) = 256, the most a pixel takes.
const SOFTBOX_SEARCH: u32 = 64u;
const SOFTBOX_WAYS: u32 = 16u;
const SOFTBOX_READS: u32 = 10u;
const SOFTBOX_CLOSER: u32 = 2u;
// The point is moved this far along its normal (m).
const SOFTBOX_LIFT: f32 = 0.01;
// What must be this much nearer the light than the point's plane to cast (m).
const SOFTBOX_MARGIN: f32 = 0.01;
// The height up to which a caster is followed over its whole reach: two
// thirds of the way to the light.
const SOFTBOX_TOP: f32 = 2.0;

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

// The light (1 lit, 0 in the shadow) at `world`, on a surface of normal `n`.
// `m`: the world in the map's clip space; `origin`, `side`: the map's square
// in the atlas (texels); `light`: the light's radius (m); `turn`, 0 to 1: how
// far the reads are turned. `compare` is not used: a comparison does not tell
// the height.
fn softbox_light(map: texture_depth_2d, compare: sampler_comparison, m: mat4x4<f32>, world: vec3<f32>, n: vec3<f32>,
    origin: vec2<f32>, side: f32, light: f32, turn: f32) -> f32 {
    let q = world + n * SOFTBOX_LIFT;
    let lp = m * vec4<f32>(q, 1.0);
    let z = lp.w;
    if (z <= 0.0) {
        return 1.0;
    }
    let row_x = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row_y = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let row_z = vec3<f32>(m[0].z, m[1].z, m[2].z);
    let row_w = vec3<f32>(m[0].w, m[1].w, m[2].w);
    // the stored depth is a + b / distance
    let a = dot(row_z, row_w) / max(dot(row_w, row_w), 1e-12);
    let b = m[3].z - a * m[3].w;
    var p: SoftboxPoint;
    p.uv = vec2<f32>(lp.x / z * 0.5 + 0.5, 0.5 - lp.y / z * 0.5);
    p.depth = lp.z / z;
    p.radius = 0.5 * light * vec2<f32>(length(row_x), length(row_y)) / z;
    p.margin = max(SOFTBOX_MARGIN * abs(b) / (z * z), 1e-6);
    p.height = z / b;
    p.origin = origin;
    p.side = side;
    // the depth of the point's plane across the map, from two steps on it
    let t = normalize(cross(n, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9)));
    let pa = m * vec4<f32>(q + t * 0.05, 1.0);
    let pb = m * vec4<f32>(q + cross(n, t) * 0.05, 1.0);
    let da = vec3<f32>(pa.x / pa.w * 0.5 + 0.5 - p.uv.x, 0.5 - pa.y / pa.w * 0.5 - p.uv.y, pa.z / pa.w - p.depth);
    let db = vec3<f32>(pb.x / pb.w * 0.5 + 0.5 - p.uv.x, 0.5 - pb.y / pb.w * 0.5 - p.uv.y, pb.z / pb.w - p.depth);
    let det = da.x * db.y - da.y * db.x;
    p.plane = vec2<f32>(0.0);
    if (abs(det) > 1e-12) {
        p.plane = vec2<f32>(db.y * da.z - da.y * db.z, da.x * db.z - db.x * da.z) / det;
    }

    // The search: is there a caster in reach, and which are the nearest and
    // the farthest reach the filter must read for? It spaces the filter's
    // reads and gives no light itself, so that what it finds in one pixel and
    // not in the next changes little. Only a caster so thin that no read
    // meets it is left out whole.
    let texel = 1.0 / (side * p.radius.x);
    // the least reach: under it, an edge would show the texels
    let least = 1.5 * texel;
    var near = SOFTBOX_TOP;
    var far = 0.0;
    var centre = 0.0; // the height of what covers the point itself
    for (var i = 0u; i < SOFTBOX_SEARCH; i++) {
        // the first on the point, then closer together near it, where a
        // caster close above has its whole reach
        let step = (f32(i) + fract(5.0 * turn + 0.5)) / f32(SOFTBOX_SEARCH);
        let away = select(max(SOFTBOX_TOP * step * step, texel), 0.0, i == 0u);
        let caster = softbox_caster(map, p, softbox_way(0.38196601 * f32(i) + turn) * away, least);
        if (i == 0u) {
            centre = caster;
        }
        if (caster > 0.0) {
            // one out of reach asks for reads fine enough to keep its edge
            // out of reach
            near = min(near, max(caster, 0.8 * away));
            // its edge may be nearer than the read that meets it: found from
            // three times its reach, or its first rays would go unseen
            if (away < 3.0 * caster) {
                far = max(far, caster);
            }
        }
    }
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
        var last = 0.0; // the offset of the last read, and its angle
        var last_turns = 0.0;
        var closed_in = false;
        for (var i = 0u; i < SOFTBOX_READS; i++) {
            let share = rise * ((f32(i) + shift) / f32(SOFTBOX_READS)) + start;
            let away = sqrt(max(share.x, max(share.y, share.z)));
            // (the reads of a direction fan out over its share of the disc:
            // in line, they would all cross a straight edge at once, a grain)
            let turns = (f32(way) + fract(0.61803399 * f32(i) + turn)) / f32(SOFTBOX_WAYS);
            let caster = softbox_caster(map, p, softbox_way(turns) * away, least);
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
                // where the edge between the two reads lies: from `last` to
                var to = away;
                var to_turns = turns;
                let height = max(caster, line.caster);
                let decides = softbox_within(away / height, dither) & ~softbox_within(last / height, dither);
                if (!closed_in && (caster > 0.0) != (line.caster > 0.0) && decides != 0u) {
                    // the first edge that decides of some rays: halve the
                    // stretch it lies in, or the narrow side of a post, which
                    // stops all that comes out from behind it, would be met in
                    // one pixel and missed in the next
                    closed_in = true;
                    for (var k = 0u; k < SOFTBOX_CLOSER; k++) {
                        let half_way = sqrt(0.5 * (last * last + to * to));
                        let half_turns = 0.5 * (last_turns + to_turns);
                        let between = softbox_caster(map, p, softbox_way(half_turns) * half_way, least);
                        if ((between > 0.0) == (line.caster > 0.0)) {
                            line = softbox_step(line, between, sqrt(0.5 * (last * last + half_way * half_way)), dither);
                            last = half_way;
                            last_turns = half_turns;
                        } else {
                            to = half_way;
                            to_turns = half_turns;
                        }
                    }
                }
                // it is taken halfway, in area
                line = softbox_step(line, caster, sqrt(0.5 * (last * last + to * to)), dither);
            }
            last = away;
            last_turns = turns;
        }
        // the last caster goes on past the end of the line: what is still
        // under it goes through it
        let blocked = line.blocked | ~line.over;
        // the part of the disc below the point's own plane gives it no light,
        // shadow or not: it does not count
        let climb = dot(p.plane * p.radius, softbox_way((f32(way) + 0.5) / f32(SOFTBOX_WAYS))) * p.height;
        let faced = select(0xffffffffu, softbox_within(1.0 / max(climb, 1e-6), dither), climb > 0.0);
        lit += countOneBits(faced & ~blocked);
        open += countOneBits(faced);
    }
    return f32(lit) / f32(max(open, 1u));
}
