// The passes of true_lens.rs, Aurora's own: the pictures of a scene seen from many
// points of a lens, averaged in linear light, and its lamps, each drawn over the
// patch of the lens every picture stands for. (iris.wgsl is joined before this
// file: the lens's circle and its opening.)
//
// What counts as a lamp, and how much, follows the depth of field's discs
// (bokeh.wgsl, which says where that comes from): the two must agree.

struct Lens {
    inv_proj: mat4x4<f32>,
    // the picture's point of the opening (radius 1, y up), how far its patch goes,
    // the lens's rim
    point: vec4<f32>,
    // the opening's sides (iris_edge)
    iris: vec4<f32>,
    // the whole lens's circle: scale, focus; the highlights' gain; pixels of the
    // image for each of the window's
    circle: vec4<f32>,
    // the image's width and height, pixels a cell, a cut-out photo
    image: vec4<f32>,
    // the points beside it, two by two
    around: array<vec4<f32>, 8>,
    // how the smallest lamps are spread around the point (lens_points.rs `spread`): how
    // steeply, how far, and how large its own patch is
    spread: vec4<f32>,
};

@group(0) @binding(0) var<uniform> lens: Lens;
@group(0) @binding(1) var a: texture_2d<f32>;
@group(0) @binding(2) var b: texture_2d<f32>;

fn largest(c: vec3<f32>) -> f32 {
    return max(max(c.r, c.g), c.b);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@vertex
fn vs_whole(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((vi << 1u) & 2u) * 2.0 - 1.0, f32(vi & 2u) * 2.0 - 1.0, 0.0, 1.0);
}

// A picture (a), for its share of the light (the blend's constant). Its alpha is how
// much of the pixel glows: kept as the light that does, or a lamp spread over its
// circle would lose its glow twice, with its light and with its alpha. In a cut-out
// photo it is how much of the pixel is covered, by colours that are premultiplied.
@fragment
fn fs_add(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = clamp(textureLoad(a, vec2<i32>(at.xy), 0), vec4<f32>(0.0), vec4<f32>(65504.0));
    let part = clamp(c.a, 0.0, 1.0);
    return vec4<f32>(c.rgb, select(luma(c.rgb) * part, part, lens.image.w > 0.5));
}

// `a` as it is.
@fragment
fn fs_copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(a, vec2<i32>(at.xy), 0);
}

// How much a lamp's disc hides what is behind it at most: 1 - e^-3 (FULL in
// bokeh.wgsl).
const FULL: f32 = 3.0;

// The lamps' layer (b, half the size) at the pixel `at`.
fn lamps_at(at: vec2<f32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(b)) - 1;
    let p = at * 0.5 - 0.5;
    let corner = vec2<i32>(floor(p));
    let f = p - floor(p);
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let o = vec2<i32>(i & 1, i >> 1u);
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        sum += w * textureLoad(b, clamp(corner + o, vec2<i32>(0), last), 0);
    }
    return sum;
}

// The sum of the pictures (a), with their lamps over it (b).
fn shown(at: vec2<f32>, lamps: vec4<f32>) -> vec4<f32> {
    let sum = textureLoad(a, vec2<i32>(at), 0);
    if (lens.image.w > 0.5) {
        return sum;
    }
    var color = sum.rgb;
    let light = lamps.a * lens.circle.z;
    if (light > 0.0) {
        // their mean colour, hiding what is behind the more the more of them there are
        // (bokeh.wgsl `layer`)
        let through = exp(-light * FULL / (light + FULL));
        color = sum.rgb * through + lamps.rgb / lamps.a * (1.0 - through);
    }
    // (the light that glows is the sum's: a lamp glows as much, whatever its disc)
    return vec4<f32>(color, clamp(sum.a / max(luma(color), 1e-6), 0.0, 1.0));
}

@fragment
fn fs_show(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return shown(at.xy, vec4<f32>(0.0));
}

@fragment
fn fs_show_lamps(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return shown(at.xy, lamps_at(at.xy));
}

// ---- the lamps of a picture

struct Lamp {
    // its colour, and how much of a disc's light it is: over its circle, as a share
    // of a half pixel
    light: vec4<f32>,
    // its middle (pixels), its circle (positive in front of the focus)
    place: vec3<f32>,
    // its width (pixels) and how small it is (`smallness`), packed
    width: u32,
};

struct Lamps {
    // the arguments of their draw: 6 vertices, as many instances as there are
    vertices: u32,
    count: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
    all: array<Lamp>,
};

@group(0) @binding(3) var t_depth: texture_depth_2d;
@group(0) @binding(4) var<storage, read_write> found: Lamps;

// As in bokeh.wgsl, by the same names.
const DIM: f32 = 0.08;
const LIT: f32 = 0.5;
const BRIGHT: f32 = 8.0;
const LIFT: f32 = 1.6;
const LIFTED: f32 = 3.0;
const GLINT: f32 = 0.6;
const AROUND: f32 = 200.0;
const UNLIKE: f32 = 0.3;
// How much the colour of a pixel beside a lamp counts in the lamp's (BESIDE there).
const ASIDE: f32 = 0.02;
// How far beside a cell a lamp it holds an edge of is looked for (pixels).
const BESIDE: i32 = 3;

fn share(much: f32) -> f32 {
    return (pow(1.0 + lens.circle.z, much) - 1.0) / lens.circle.z;
}

fn circle_at(z: f32) -> f32 {
    return lens_circle(z, lens.circle.x, lens.circle.y, lens.circle.y, 65504.0);
}

// The scene's own images may be smaller than the picture (an upscaler).
fn in_scene(px: vec2<i32>, size: vec2<u32>) -> vec2<i32> {
    let at = (vec2<f32>(px) + 0.5) / lens.image.xy * vec2<f32>(size);
    return clamp(vec2<i32>(at), vec2<i32>(0), vec2<i32>(size) - 1);
}

fn away(px: vec2<i32>) -> f32 {
    let size = textureDimensions(t_depth);
    let d = textureLoad(t_depth, in_scene(px, size), 0);
    let uv = (vec2<f32>(px) + 0.5) / lens.image.xy;
    let p = lens.inv_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return select(max(-p.z / p.w, 1e-3), 1e9, abs(p.w) < 1e-9);
}

// The scene's light at the pixel `px`, or right beside it, as a thin one falls between
// the pixels of its mask (bokeh.wgsl `lamp_at`).
fn lamp_at(px: vec2<i32>) -> vec4<f32> {
    let size = textureDimensions(b);
    let at = in_scene(px, size);
    var lamp = vec4<f32>(0.0);
    for (var i = 0; i < 9; i++) {
        let q = clamp(at + vec2<i32>(i % 3, i / 3) - 1, vec2<i32>(0), vec2<i32>(size) - 1);
        lamp = max(lamp, textureLoad(b, q, 0));
    }
    return lamp;
}

// How much of the scene's light is in the pixel `px` itself.
fn lamp_in(px: vec2<i32>) -> f32 {
    let lamp = textureLoad(b, in_scene(px, textureDimensions(b)), 0);
    return max(lamp.r, smoothstep(DIM, LIT, lamp.g));
}

// Whether two colours are of two things: how bright each is does not count.
fn unlike(one: vec3<f32>, other: vec3<f32>) -> bool {
    return largest(abs(one / max(largest(one), 1e-6) - other / max(largest(other), 1e-6))) > UNLIKE;
}

// Around the pixel `at`: how bright the picture is, and how much of it is lights.
fn around_it(at: vec2<f32>) -> vec2<f32> {
    let last = vec2<i32>(lens.image.xy) - 1;
    var sum = vec2<f32>(0.0);
    for (var i = 0; i < 16; i++) {
        let turn = f32(i) * 2.39996323;
        let r = sqrt((f32(i) + 0.5) / 16.0) * AROUND * lens.circle.w;
        let px = clamp(vec2<i32>(at + vec2<f32>(cos(turn), sin(turn)) * r), vec2<i32>(0), last);
        sum.x += clamp(largest(textureLoad(a, px, 0).rgb), 0.0, BRIGHT);
        let lamp = textureLoad(b, in_scene(px, textureDimensions(b)), 0);
        sum.y += max(lamp.r, smoothstep(DIM, LIT, lamp.g));
    }
    return max(sum / 16.0, vec2<f32>(1e-4, 0.0));
}

// How much the lamp whose light is around the pixel `at` is one that may fall between
// the pixels of a picture, and is in some of them only: 1 for a pixel or two, 0 from
// five pixels across. Told from the fullest 5 x 5 pixels that hold `at`, wherever the
// cell ends, as the edge of a large lamp may be all it has, and in another picture it has
// more; and by degrees, for the same reason. (`known`: its own pixels are in the scene's
// lights, and count alone, not those of a sky nearly as bright around it.)
fn smallness(at: vec2<i32>, brightest: f32, known: bool) -> f32 {
    let size = vec2<i32>(lens.image.xy);
    var lit: array<f32, 81>;
    for (var i = 0; i < 81; i++) {
        let px = at + vec2<i32>(i % 9, i / 9) - 4;
        if (all(px >= vec2<i32>(0)) && all(px < size)) {
            let c = textureLoad(a, px, 0);
            lit[i] = clamp(largest(c.rgb) / brightest, 0.0, 1.0);
            if (known) {
                lit[i] *= max(lamp_in(px), smoothstep(0.02, 0.1, c.a));
            }
        }
    }
    var fullest = 0.0;
    for (var i = 0; i < 25; i++) {
        var full = 0.0;
        for (var j = 0; j < 25; j++) {
            full += lit[(i / 5 + j / 5) * 9 + i % 5 + j % 5];
        }
        fullest = max(fullest, full);
    }
    return 1.0 - smoothstep(0.3, 0.9, fullest / 25.0);
}

// The lamps of a cell summed up as one point. a: the picture before its own depth of
// field, b: the scene's lights (object.wgsl `fs_lens_light`).
@compute @workgroup_size(8, 8)
fn find(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = i32(lens.image.z);
    let base = vec2<i32>(id.xy) * cell;
    let size = vec2<i32>(lens.image.xy);
    if (any(base >= size)) {
        return;
    }
    var color = vec3<f32>(0.0);
    var place = vec3<f32>(0.0);
    var light = 0.0;
    var most = 0.0;
    var wide = 0.0;
    var held = 0.0;
    var around = vec2<f32>(0.0);
    // The brightest pixel of the cell, or right beside it. The others hold a part of a
    // lamp, and so may the whole cell: told by their own brightness, they would count for
    // less in one picture than in the next, as the lamp falls between the pixels and the
    // cells. (Up to twice what the cell has: a dim lamp beside a strong one is dim.)
    var brightest = 0.0;
    var beside = 0.0;
    // (the colour of the brightest pixel there that is a lamp's own)
    var known_hue = vec4<f32>(0.0);
    let wide_cell = cell + 2 * BESIDE;
    for (var i = 0; i < wide_cell * wide_cell; i++) {
        let at = vec2<i32>(i % wide_cell, i / wide_cell) - BESIDE;
        let px = base + at;
        if (any(px < vec2<i32>(0)) || any(px >= size)) {
            continue;
        }
        let seen = textureLoad(a, px, 0).rgb;
        let peak = largest(seen);
        if (!(peak < 65504.0)) {
            continue;
        }
        beside = max(beside, peak);
        if (peak > known_hue.a && lamp_in(px) > 0.05) {
            known_hue = vec4<f32>(seen, peak);
        }
        if (all(at >= vec2<i32>(0)) && all(at < vec2<i32>(cell))) {
            brightest = max(brightest, peak);
        }
    }
    if (brightest <= DIM) {
        return;
    }
    let own_brightest = brightest;
    brightest = min(beside, 2.0 * brightest);
    for (var i = 0; i < cell * cell; i++) {
        let at = vec2<i32>(i % cell, i / cell);
        let px = base + at;
        if (any(px >= size)) {
            continue;
        }
        let c = textureLoad(a, px, 0);
        let peak = largest(c.rgb);
        // (written so that what is not a number is left out)
        if (!(peak > DIM * 0.25 && c.r + c.g + c.b < 65504.0)) {
            continue;
        }
        let lamp = lamp_at(px);
        let near = select(lamp.w, lamp.z, lamp.z > 0.0);
        // (only a glint is told by its brightness: nothing else is asked how far it is)
        if (near <= 0.0 && c.a <= 0.02 && peak <= 1.0) {
            continue;
        }
        var own = 0.0;
        if (near > 0.0) {
            own = circle_at(1.0 / near);
        } else {
            own = circle_at(away(px));
        }
        let circle = abs(own) / lens.circle.w;
        if (!(circle > 1.5)) {
            continue;
        }
        if (around.x == 0.0) {
            around = around_it(vec2<f32>(base) + 0.5 * lens.image.z);
        }
        let apart = 1.0 - smoothstep(0.45, 0.75, around.y);
        let alone = 1.0 - smoothstep(0.05, 0.2, around.y);
        let lit = min(peak, BRIGHT);
        let shines = max(smoothstep(0.05, 0.3, lamp.x), smoothstep(0.4, 0.8, lamp.y / brightest));
        let known = max(shines, smoothstep(0.02, 0.1, c.a)) * apart * smoothstep(DIM, LIT, brightest);
        let glint = GLINT * smoothstep(4.0, 10.0, min(peak, 64.0) / around.x) * smoothstep(1.0, 2.0, peak);
        let w = 0.25 * lit * smoothstep(1.5, 4.0, circle) * share(max(known, glint));
        if (!(w > 0.0)) {
            continue;
        }
        // Its colour is that of the lamp's own pixels, not of a bright sky beside it,
        // which is looked at for the light of a thin one.
        let in_mask = lamp_in(px);
        let its = max(max(in_mask, smoothstep(0.02, 0.1, c.a)), smoothstep(1.0, 2.0, peak / around.x));
        color += c.rgb * (w / peak) * mix(ASIDE, 1.0, its);
        held = max(held, select(its, 1.0, in_mask > 0.05));
        place += vec3<f32>(vec2<f32>(at) + 0.5, own) * w;
        light += w;
        wide += dot(vec2<f32>(at) + 0.5, vec2<f32>(at) + 0.5) * w;
        let whole = min(brightest, BRIGHT);
        most = max(most, whole * mix(1.0, clamp(LIFT * around.x / whole, 1.0, LIFTED), known * alone));
    }
    if (light <= 0.0) {
        return;
    }
    // (a cell that holds only what is beside a lamp, and of another colour)
    if (held < 0.25 && known_hue.a > 0.0 && unlike(color, known_hue.rgb)) {
        return;
    }
    let k = atomicAdd(&found.count, 1u);
    if (k >= arrayLength(&found.all)) {
        return;
    }
    let middle = place / light;
    let half_side = sqrt(max(wide / light - dot(middle.xy, middle.xy), 0.0) * 1.5);
    let radius = max(abs(middle.z) * 0.5, 0.5);
    let area = 3.14159265 * radius * radius * lens.iris.w;
    // (their hue, as bright as the brightest)
    let hue = color * (most / max(largest(color), 1e-6));
    let small = smallness(base + vec2<i32>(middle.xy), own_brightest, held > 0.25);
    let width = pack2x16float(vec2<f32>(half_side, small));
    found.all[k] = Lamp(vec4<f32>(hue, light / area), vec3<f32>(vec2<f32>(base) + middle.xy, middle.z), width);
}

struct Drawn {
    vertices: u32,
    count: u32,
    first_vertex: u32,
    first_instance: u32,
    all: array<Lamp>,
};
@group(0) @binding(5) var<storage, read> lamps: Drawn;

// What the points give together of a lamp spread around each of them (lens_points.rs
// `evenness`), four places in each.
@group(0) @binding(8) var<uniform> even: array<vec4<f32>, 144>;
const EVEN: i32 = 24;

fn even_at(e: vec2<f32>) -> f32 {
    let p = clamp((e * 0.5 + 0.5) * f32(EVEN - 1), vec2<f32>(0.0), vec2<f32>(f32(EVEN) - 1.001));
    let corner = vec2<i32>(p);
    let f = p - vec2<f32>(corner);
    var sum = 0.0;
    for (var i = 0; i < 4; i++) {
        let o = vec2<i32>(i & 1, i >> 1u);
        let k = (corner.y + o.y) * EVEN + corner.x + o.x;
        sum += select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1) * even[k / 4][k % 4];
    }
    return sum;
}

struct Patch {
    @builtin(position) clip: vec4<f32>,
    // from the picture's point of the lens
    @location(0) by: vec2<f32>,
    @location(1) @interpolate(flat) light: vec4<f32>,
    // a pixel of the image, and the lamp's own width, in radii of its circle
    @location(2) @interpolate(flat) fine: vec2<f32>,
    // how much of it is spread
    @location(3) @interpolate(flat) small: f32,
};

// A lamp is seen by the points of the patch at the places its circle has for them.
@vertex
fn vs_patch(@builtin(vertex_index) vi: u32, @builtin(instance_index) i: u32) -> Patch {
    var o: Patch;
    o.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if (i >= arrayLength(&lamps.all)) {
        return o;
    }
    let lamp = lamps.all[i];
    let circle = lamp.place.z;
    let r = max(abs(circle), 1e-3);
    let width = unpack2x16float(lamp.width);
    o.fine = vec2<f32>(1.0, width.x) / r;
    o.small = width.y;
    let patch_reach = select(0.0, lens.point.z + 2.0 * max(o.fine.x, o.fine.y), o.small < 1.0);
    let reach = max(patch_reach, select(0.0, lens.spread.y, o.small > 0.0)) + o.fine.x;
    let corner = vec2<f32>(f32((0x32u >> vi) & 1u), f32((0x2cu >> vi) & 1u)) * 2.0 - 1.0;
    o.by = corner * reach;
    // (behind the focus, whose circle is negative, the image goes with the eye)
    let at = lamp.place.xy + vec2<f32>(-o.by.x, o.by.y) * circle;
    o.clip = vec4<f32>(at.x / lens.image.x * 2.0 - 1.0, 1.0 - at.y / lens.image.y * 2.0, 0.0, 1.0);
    o.light = lamp.light;
    return o;
}

@fragment
fn fs_patch(in: Patch) -> @location(0) vec4<f32> {
    // Nearer to this picture's point than to those beside it. The sides are as soft as
    // the layer's pixels are large, and what one patch leaves its neighbours take,
    // where three of them meet too: together they are 1 everywhere.
    let soft_side = 2.0 * in.fine.x;
    let own = dot(in.by, in.by);
    let e = lens.point.xy + in.by;
    var inside = 0.0;
    if (in.small > 0.0) {
        // (spread farther, its share of what all of them give)
        inside = in.small * lens.spread.z * exp(-own * lens.spread.x) / max(even_at(e), 1e-4);
    }
    if (in.small < 1.0) {
        let steep = 2.0 / (lens.point.z * soft_side);
        var others = 1.0;
        for (var i = 0; i < 16; i++) {
            let pair = lens.around[i / 2];
            let to = in.by - (select(pair.xy, pair.zw, (i & 1) == 1) - lens.point.xy);
            others += exp(min(steep * (own - dot(to, to)), 60.0));
        }
        inside += (1.0 - in.small) / others;
    }
    let r = length(e);
    let edge = iris_edge(lens.iris, atan2(-e.y, e.x));
    inside *= clamp(0.5 + (edge - r) / max(soft_side, 2.0 * in.fine.y), 0.0, 1.0);
    if (inside <= 1e-4) {
        discard;
    }
    // the rim of the depth of field's discs (bokeh.wgsl `fs_disc`)
    let u = min(r / edge, 1.0);
    let rim = lens.point.w;
    let soft = mix(1.0, 1.0 - u * u, max(-rim, 0.0));
    let ring = 1.0 + max(rim, 0.0) * (1.6 * smoothstep(0.78, 0.96, u) - 0.5);
    let light = in.light.a * inside * soft;
    return vec4<f32>(in.light.rgb * (ring * light), light);
}

// ---- how far what each pixel shows is

struct Mirror {
    // the frame's own camera
    inv_view_proj: mat4x4<f32>,
    // the mirror's box, whose sides are at a half, and its plane (facing the camera)
    in_box: mat4x4<f32>,
    plane: vec4<f32>,
};
@group(0) @binding(6) var<uniform> mirror: Mirror;
@group(0) @binding(7) var t_mirror: texture_depth_2d;

// How far from its plane a mirror's surface is, at most (m): one is built a few
// centimetres in front of it or behind.
const THIN: f32 = 0.06;

// The scene's depth, but on a mirror, where it is that of what the mirror shows: its
// image is drawn by the camera seen in it, as far from what it shows as the light
// goes. (By the depth of the glass, a reflection in focus was blurred, and one out of
// focus was not joined from a point of the lens to the next.)
@fragment
fn fs_seen(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    let px = vec2<i32>(at.xy);
    let own = textureLoad(t_depth, px, 0);
    let uv = at.xy / vec2<f32>(textureDimensions(t_depth));
    let p = mirror.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, own, 1.0);
    if (own <= 0.0 || abs(p.w) < 1e-9) {
        return own;
    }
    let world = p.xyz / p.w;
    let within = (mirror.in_box * vec4<f32>(world, 1.0)).xyz;
    let off = dot(mirror.plane.xyz, world) + mirror.plane.w;
    if (max(max(abs(within.x), abs(within.y)), abs(within.z)) > 0.5 || abs(off) > THIN) {
        return own;
    }
    let size = vec2<i32>(textureDimensions(t_mirror));
    return textureLoad(t_mirror, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0);
}
