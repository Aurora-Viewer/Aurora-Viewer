// `AURORA_RT_NOISE` (rt_noise.rs): how much each traced light speckles, as
// numbers. A pixel of four of the screen a frame measures, for the sun's
// shadow, the local lights' share, the bounced light and the sky's share,
// how far its value stands from the middle of the two pixels either side of
// it, along the row, the column and the two diagonals, and keeps the least
// of the four: a dot that stands alone differs along all of them, the edge
// of a shadow and a gradient do not along one at least. The least is
// divided by what it averages to for noise of size 1 (`LEAST_OF`), so its
// mean square is the noise's variance. Each light's is summed apart for the
// pixels its history has just begun on, those it is young on and those it
// has settled on, a pixel away (the dots) and three pixels away (the
// blotches a filter leaves).
//
// The sun's is summed once more where little of it arrives (the dark end of
// a penumbra, under `DARK_MOST` of the sun around the pixel), against what
// the pixel shows there: that little and the shade (`SHADE`, taken as a
// share of the sun), not the whole sun. A ray that arrives where one in a
// hundred does is a dot many times the shade, and a thousandth of the sun.

struct Params {
    // x, y: the screen's size, z: the screen pixels a side of a pixel of the
    // indirect light (0 without it), w: the frame
    size: vec4<u32>,
    // x: what the bounced light is multiplied by (1 over its mean)
    scale: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
// r: the sun's shadow, gba: the local lights' share by colour
@group(0) @binding(1) var mask_tex: texture_2d<f32>;
// b: the frames the sun's history averages, a: the share's (rt_lights.wgsl
// `sun_frames_kept`, `share_frames_kept`)
@group(0) @binding(2) var share_tex: texture_2d<f32>;
// xy: the normal, z: the distance from the eye
@group(0) @binding(3) var guide_tex: texture_2d<f32>;
// rgb: the bounced light, a: the sky's share
@group(0) @binding(4) var gi_tex: texture_2d<f32>;
// a: the frames the bounced light averages, a traced pixel each
@group(0) @binding(5) var gi_frames_tex: texture_2d<f32>;
// r: the frames the sky's share averages, whole, and the share under them
@group(0) @binding(6) var sky_frames_tex: texture_2d<f32>;
@group(0) @binding(7) var<storage, read_write> sums: array<atomic<u32>>;
// rt_lights.wgsl `diag_note`'s notes (x the sun's frames, y its bits, z its
// rays of this frame)
@group(0) @binding(8) var note_tex: texture_2d<u32>;

const SIGNALS: u32 = 4u;
const STRIDES: u32 = 2u;
const AGES: u32 = 3u;
// (must match rt_noise.rs)
const SLOTS: u32 = 16u;
const WORDS: u32 = 96u;
// Where the counts of why the sun's history is short begin (rt_noise.rs
// `WHY_NAMES`).
const WHY: u32 = 80u;
const VALUES: u32 = 48u;
const DARK: u32 = 56u;
// (a sharp shadow's pixels apart, after the soft ones': they hold how much
// of each the shadow covers, which no pass filters)
const DARK_KINDS: u32 = 2u;
// The sun's share around a pixel under which it is the dark end, the least
// that counts as any, the shade's light as a share of the sun's, and what a
// square of 1 (a dot as bright as what the pixel shows) is stored as
// (`DARK_SQUARE_MOST` at most).
const DARK_MOST: f32 = 0.1;
const DARK_LEAST: f32 = 0.00002;
const SHADE: f32 = 0.003;
const DARK_UNIT: f32 = 256.0;
const DARK_SQUARE_MOST: f32 = 64.0;
const SQUARE_UNIT: f32 = 16384.0;
const VALUE_UNIT: f32 = 256.0;
// The mean of the least of two, three and four squared differences for
// noise of variance 1 (rt_noise.rs `least_of_matches_noise`).
const LEAST_OF: vec3<f32> = vec3<f32>(0.788, 0.543, 0.418);
// The frames under which a history has just begun, and from which it has
// settled.
const NEW_FRAMES: f32 = 4.0;
const SETTLED_FRAMES: f32 = 12.0;

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The four lights' values at `p`: the sun's shadow, the local lights'
// share, the bounced light over its mean, the sky's share.
fn values(p: vec2<i32>) -> vec4<f32> {
    let m = textureLoad(mask_tex, p, 0);
    let g = textureLoad(gi_tex, p, 0);
    return vec4<f32>(m.r, (m.g + m.b + m.a) / 3.0, luma(g.rgb) * params.scale.x, g.a);
}

fn age(frames: f32) -> u32 {
    return select(select(2u, 1u, frames < SETTLED_FRAMES), 0u, frames < NEW_FRAMES);
}

// `x`, rounded up or down at random so that its mean stays `x`.
fn rounded(x: f32, seed: ptr<function, u32>) -> u32 {
    *seed = pcg(*seed);
    return u32(floor(x + f32(*seed >> 8u) / 16777216.0));
}

@compute @workgroup_size(8, 8)
fn cs_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(params.size.xy);
    let frame = params.size.w;
    let p = vec2<i32>(id.xy) * 2 + vec2<i32>(i32(frame & 1u), i32((frame >> 1u) & 1u));
    if (any(p < vec2<i32>(3)) || any(p >= size - vec2<i32>(3))) {
        return;
    }
    let here = textureLoad(guide_tex, p, 0);
    if (here.z <= 0.0) {
        return;
    }
    let v = values(p);
    let kept = textureLoad(share_tex, p, 0);
    var frames = vec4<f32>(floor(abs(kept.b)), floor(kept.a), 0.0, 0.0);
    let traced = params.size.z > 0u;
    if (traced) {
        let hp = p / i32(params.size.z);
        frames.z = textureLoad(gi_frames_tex, hp, 0).a;
        frames.w = floor(textureLoad(sky_frames_tex, hp, 0).r);
    }
    var seed = pcg(u32(p.x) + pcg(u32(p.y) + pcg(frame)));
    let base = (((id.x >> 3u) + (id.y >> 3u) * 5u) % SLOTS) * WORDS;
    let lights = select(2u, SIGNALS, traced);
    for (var s = 0u; s < lights; s++) {
        atomicAdd(&sums[base + VALUES + s * 2u], rounded(clamp(v[s], 0.0, 4.0) * VALUE_UNIT, &seed));
        atomicAdd(&sums[base + VALUES + s * 2u + 1u], 1u);
    }
    // why the sun's history is short here, by the reuse's notes
    let note = textureLoad(note_tex, p, 0);
    let brief = frames.x < SETTLED_FRAMES;
    let bits = note.y;
    var why = array<bool, 12>(
        true,
        brief,
        brief && (bits & 1u) != 0u,
        brief && (bits & 2u) != 0u,
        brief && (bits & 4u) != 0u,
        brief && (bits & 32u) != 0u,
        brief && (bits & 8u) != 0u,
        brief && (bits & 47u) == 0u,
        (bits & 2u) != 0u,
        (bits & 4u) != 0u,
        note.z > 1u,
        brief && (bits & 16u) != 0u,
    );
    for (var i = 0u; i < 12u; i++) {
        if (why[i]) {
            atomicAdd(&sums[base + WHY + i], 1u);
        }
    }
    for (var k = 0u; k < STRIDES; k++) {
        let reach = select(3, 1, k == 0u);
        var least = vec4<f32>(1e9);
        var sides = 0u;
        // the sun's shadow either side, summed
        var around = 0.0;
        for (var d = 0u; d < 4u; d++) {
            let step = vec2<i32>(select(1, 0, d == 1u), select(select(1, 0, d == 0u), -1, d == 3u)) * reach;
            let a = textureLoad(guide_tex, p + step, 0);
            let b = textureLoad(guide_tex, p - step, 0);
            // the same face: the three distances in a line, as a plane's
            // are, and the same normal
            let flat = abs(a.z + b.z - 2.0 * here.z) < 0.01 * here.z;
            let facing = max(distance(a.xy, here.xy), distance(b.xy, here.xy)) < 0.08;
            if (a.z <= 0.0 || b.z <= 0.0 || !flat || !facing) {
                continue;
            }
            let middle = 0.5 * (values(p + step) + values(p - step));
            let apart = v - middle;
            around += middle.x;
            least = min(least, apart * apart);
            sides += 1u;
        }
        if (sides < 2u) {
            continue;
        }
        let square = least / LEAST_OF[sides - 2u];
        for (var s = 0u; s < lights; s++) {
            let at = base + ((s * STRIDES + k) * AGES + age(frames[s])) * 2u;
            atomicAdd(&sums[at], rounded(min(square[s], 1.0) * SQUARE_UNIT, &seed));
            atomicAdd(&sums[at + 1u], 1u);
        }
        // (the mask holds the shadow: 1 where none of the sun arrives)
        let lit = 1.0 - around / f32(sides);
        if (lit < DARK_MOST && max(lit, 1.0 - v.x) > DARK_LEAST) {
            let shown = SHADE + max(lit, 0.0);
            let kind = select(0u, 1u, kept.b < 0.0);
            let at = base + DARK + ((kind * STRIDES + k) * AGES + age(frames.x)) * 2u;
            atomicAdd(&sums[at], rounded(min(square.x / (shown * shown), DARK_SQUARE_MOST) * DARK_UNIT, &seed));
            atomicAdd(&sums[at + 1u], 1u);
        }
    }
}
