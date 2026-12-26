// Ground cover prototype (ground_cover.rs; Aurora's own, no reference viewer
// has it): grass, flowers, small bushes and pebbles grown on the terrain
// around the camera, for this viewer only. A module of its own, made while the
// cover is on (ground_cover.rs `shader_source`: after
// common.wgsl, object.wgsl, env.wgsl and debris.wgsl).
//
// The ground map (`fs_ground_map`) is the terrain seen from straight above,
// drawn with the shelter map's terrain draws into a target of its own: the
// terrain's own colour under each tuft ("the pixel below it"). Each tuft
// reads it and grows by what it finds there: lush grass on green, a little
// dry grass and pebbles on earth, pebbles and stones on grey rock, short
// grass with snow on its tips on white. No compute pass: one instance a
// cell of a grid fixed in the world around the camera, the cells thinned
// with distance (what is left grows wider), and a cell that grows nothing
// draws nothing (degenerate triangles).

struct GroundCoverU {
    // the ground map's view-projection (the shelter map's as it was drawn)
    vp: mat4x4<f32>,
    // x a cell's side (m), y reach (m), z the share of the
    // cells grown (1 at most: a density past it closes the cells up,
    // ground_cover.rs `cells`), w 1 when the map is drawn
    grid: vec4<f32>,
    // xy the grid's first cell (cell index in region coordinates), z cells
    // a side, w how many `touches`
    origin: vec4<i32>,
    // the prints pressed in the last 1.5 s near the camera
    // (ground_cover.rs `touches`): x, y, the brush's reach round them (m),
    // their age (s)
    touches: array<vec4<f32>, 16>,
};

// How long a tuft jiggles once brushed (s): ground_cover.rs `JIGGLE`.
const GC_JIGGLE: f32 = 1.5;

// How hard a tuft `size` m across at `xy` jiggles now (0..1): the nearest
// fresh print reaching it, dying out over `GC_JIGGLE` s.
fn gc_jiggle(xy: vec2<f32>, size: f32) -> f32 {
    var most = 0.0;
    let n = u32(clamp(ground_cover.origin.w, 0, 16));
    for (var i = 0u; i < n; i++) {
        let tc = ground_cover.touches[i];
        let d = distance(xy, tc.xy) - size;
        let near = 1.0 - smoothstep(tc.z * 0.6, tc.z, d);
        let left = clamp(1.0 - tc.w / GC_JIGGLE, 0.0, 1.0);
        most = max(most, near * left * left);
    }
    return most;
}

@group(3) @binding(20) var ground_cover_map: texture_2d<f32>;
@group(3) @binding(21) var<uniform> ground_cover: GroundCoverU;
@group(3) @binding(22) var ground_cover_height: texture_2d<f32>;

// One tuft's draw: five parts of three quads (eighteen vertices) each.
const GC_PART_VERTICES: u32 = 18u;
const GC_PARTS: u32 = 5u;

const GC_GRASS: u32 = 1u;
const GC_FLOWER: u32 = 2u;
const GC_BUSH: u32 = 3u;
const GC_PEBBLE: u32 = 4u;
// a flower's head and a bush's leaves (cut out in the fragment shader)
const GC_HEAD: u32 = 5u;
const GC_LEAVES: u32 = 6u;
// a flower's heart, in the middle of its petals (GC_HEAD a petal)
const GC_HEART: u32 = 7u;

struct GroundCoverOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // a blade: x across (-1..1), y up it (0 root, 1 tip); a card: -1..1
    @location(2) uv: vec2<f32>,
    // rgb the tuft's colour (linear), w how snowed it is
    @location(3) colour: vec4<f32>,
    // x the part's kind, y its variant
    @location(4) @interpolate(flat) info: vec2<u32>,
    // the ground's own colour under the tuft (linear): the snow a blade
    // comes up out of
    @location(5) @interpolate(flat) ground: vec3<f32>,
    // how far it has faded in (a bush: dithered, as objects fade)
    @location(6) @interpolate(flat) fade: f32,
};

fn gc_none() -> GroundCoverOut {
    var out: GroundCoverOut;
    out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    out.world = vec3<f32>(0.0);
    out.normal = vec3<f32>(0.0, 0.0, 1.0);
    out.uv = vec2<f32>(0.0);
    out.colour = vec4<f32>(0.0);
    out.info = vec2<u32>(0u);
    out.ground = vec3<f32>(0.0);
    out.fade = 0.0;
    return out;
}

// PCG hash: a cell's numbers, the same every frame wherever the camera is
fn gc_hash(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn gc_cell_hash(c: vec2<i32>) -> u32 {
    return gc_hash(bitcast<u32>(c.x) * 1597334677u ^ gc_hash(bitcast<u32>(c.y)));
}

fn gc_rand(h: ptr<function, u32>) -> f32 {
    *h = gc_hash(*h);
    return f32(*h >> 8u) / 16777216.0;
}

// smooth value noise on the ground (patches of flowers, taller grass)
fn gc_noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = f32(gc_cell_hash(i) & 0xffffu) / 65535.0;
    let b = f32(gc_cell_hash(i + vec2<i32>(1, 0)) & 0xffffu) / 65535.0;
    let c = f32(gc_cell_hash(i + vec2<i32>(0, 1)) & 0xffffu) / 65535.0;
    let d = f32(gc_cell_hash(i + vec2<i32>(1, 1)) & 0xffffu) / 65535.0;
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// The terrain's colour under `xy` (linear), w 1 where the map has terrain.
// Where `xy` falls in the ground map (texels, its continuous position), z
// 1 when it does.
fn gc_map_at(xy: vec2<f32>, z: f32) -> vec3<f32> {
    if (ground_cover.grid.w < 0.5) { return vec3<f32>(0.0); }
    let lp = ground_cover.vp * vec4<f32>(xy, z, 1.0);
    if (lp.w < 0.5) { return vec3<f32>(0.0); }
    let ndc = lp.xy / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) { return vec3<f32>(0.0); }
    return vec3<f32>(uv * vec2<f32>(textureDimensions(ground_cover_map)), 1.0);
}

fn gc_ground_colour(at: vec3<f32>) -> vec4<f32> {
    if (at.z < 0.5) { return vec4<f32>(0.0); }
    return textureLoad(ground_cover_map, vec2<i32>(at.xy), 0);
}

// The terrain's own height at `at` (the ground map's, as rasterized from
// the shelter map's view), blended between its four nearest texels;
// -1e9 where it has none.
fn gc_ground_height(at: vec3<f32>) -> f32 {
    if (at.z < 0.5) { return -1e9; }
    let size = vec2<i32>(textureDimensions(ground_cover_height));
    let p = at.xy - vec2<f32>(0.5);
    let i = clamp(vec2<i32>(floor(p)), vec2<i32>(0), size - vec2<i32>(2));
    let f = clamp(p - vec2<f32>(i), vec2<f32>(0.0), vec2<f32>(1.0));
    let a = textureLoad(ground_cover_height, i, 0).r;
    let b = textureLoad(ground_cover_height, i + vec2<i32>(1, 0), 0).r;
    let c = textureLoad(ground_cover_height, i + vec2<i32>(0, 1), 0).r;
    let d = textureLoad(ground_cover_height, i + vec2<i32>(1, 1), 0).r;
    if (min(min(a, b), min(c, d)) < -1e8) {
        return textureLoad(ground_cover_height, clamp(vec2<i32>(at.xy), vec2<i32>(0), size - vec2<i32>(1)), 0).r;
    }
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// What the ground's colour says grows there: x grass, y rock, z snow, w
// earth (bare soil and sand), summing to 1.
fn gc_classify(c: vec3<f32>) -> vec4<f32> {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let lum = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    let sat = (mx - mn) / max(mx, 1e-4);
    // (snow textures are dimmer than they look, often 20-30 % linear, and
    // most are tinted blue: a cool colour may be far from grey and still
    // be snow; earth and grass lean warm)
    let cool = smoothstep(0.0, 0.08, c.b - c.r);
    let limit = mix(0.25, 0.6, cool);
    let snow = smoothstep(0.12, 0.26, lum) * (1.0 - smoothstep(limit - 0.15, limit, sat));
    let green = clamp((c.g - 0.5 * (c.r + c.b)) / max(mx, 1e-4) * 3.0, 0.0, 1.0) * (1.0 - snow);
    let rock = (1.0 - snow) * (1.0 - green) * (1.0 - smoothstep(0.1, 0.3, sat)) * smoothstep(0.015, 0.05, lum);
    let earth = max(1.0 - green - rock - snow, 0.0);
    return vec4<f32>(green, rock, snow, earth);
}

// The grass's own colour from the ground's, never lighter than the ground
// (it is lit as the terrain is, so the same albedo reads the same): the
// ground's hue a little richer on green; a straw hue at the ground's
// brightness on earth and sand; winter grass where the ground is snow (its
// own white says nothing of the grass).
fn gc_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn gc_grass_colour(ground: vec3<f32>, k: vec4<f32>, h: ptr<function, u32>) -> vec3<f32> {
    let lum = gc_luma(ground);
    let rich = max(mix(vec3<f32>(lum), ground, 1.2), vec3<f32>(0.0));
    let straw_hue = vec3<f32>(0.32, 0.25, 0.10);
    let straw = mix(ground, straw_hue * (lum / gc_luma(straw_hue)), 0.5);
    let stony = mix(ground * 0.9, vec3<f32>(0.10, 0.13, 0.05) * (lum / 0.12), 0.4);
    // dead grass, grey-tan, darker than the snow it stands in
    let winter = vec3<f32>(0.12, 0.10, 0.06);
    var c = (rich * k.x + stony * k.y + winter * k.z + straw * k.w) / max(dot(k, vec4<f32>(1.0)), 1e-4);
    // each tuft its own shade: some yellower, some darker
    let v = gc_rand(h);
    c *= 0.9 + 0.2 * gc_rand(h);
    c = mix(c, c * vec3<f32>(1.25, 1.1, 0.6), smoothstep(0.75, 1.0, v) * 0.6);
    return max(c, vec3<f32>(0.012, 0.016, 0.006));
}

// A blade, a stem or a strip of three quads standing at `root`: `corner`
// 0..5 of quad `q`; `facing` the direction it leans to, `lean` how far its
// tip goes (m), `height` and `width` its size (it tapers to its tip).
struct GcStrip {
    pos: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
};

fn gc_corner(k: u32) -> vec2<f32> {
    let c = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    return c[k];
}

fn gc_blade(root: vec3<f32>, q: u32, corner: u32, facing: vec2<f32>, lean: vec2<f32>, height: f32, width: f32, taper: f32) -> GcStrip {
    let c = gc_corner(corner);
    let t = (f32(q) + c.y) / 3.0;
    let side = vec3<f32>(-facing.y, facing.x, 0.0);
    // curved: the tip leans the most
    let bend = lean * t * t;
    let up = height * t * (1.0 - 0.25 * min(length(lean) / max(height, 1e-3), 1.0) * t);
    let w = width * pow(max(1.0 - t, 0.0), taper) * (c.x * 2.0 - 1.0);
    var s: GcStrip;
    s.pos = root + vec3<f32>(bend, up) + side * w * 0.5;
    // the blade's face: across it, along it
    let along = normalize(vec3<f32>(lean * 2.0 * t, height) + vec3<f32>(0.0, 0.0, 1e-4));
    s.normal = normalize(cross(side, along));
    s.uv = vec2<f32>(c.x * 2.0 - 1.0, t);
    return s;
}

@vertex
fn vs_ground_cover(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> GroundCoverOut {
    let n = u32(max(ground_cover.origin.z, 1));
    let cell = ground_cover.origin.xy + vec2<i32>(i32(instance % n), i32(instance / n));
    let spacing = ground_cover.grid.x;
    let reach = ground_cover.grid.y;
    var h = gc_cell_hash(cell);
    let xy = (vec2<f32>(cell) + vec2<f32>(gc_rand(&h), gc_rand(&h))) * spacing;
    let cam = frame.camera_pos.xyz;
    let d = distance(xy, cam.xy);
    if (d > reach) { return gc_none(); }
    // thinned with distance: every cell near, fewer farther (each wider);
    // bushes, large and few, kept twice as far
    let keep = min(1.0, pow(7.0 / max(d, 1e-3), 1.6));
    let keep_bush = min(1.0, pow(14.0 / max(d, 1e-3), 1.6));
    let rank = gc_rand(&h);
    // (what decides the kind, drawn now: past the plants' share a cell can
    // only be a bush, and most are not)
    let u = gc_rand(&h);
    let bush_most = 0.02 * ground_cover.grid.z;
    if (rank >= keep_bush || (rank >= keep && u >= bush_most)) { return gc_none(); }
    let edge = 1.0 - smoothstep(reach * 0.8, reach, d);
    // the plants grow in as they come into the kept share, and out at the
    // reach; a bush fades in at its full size over a wider band
    var grow = clamp((keep - rank) / (0.2 * keep), 0.0, 1.0) * edge;
    let bush_fade = clamp((keep_bush - rank) / (0.5 * keep_bush), 0.0, 1.0) * edge;
    let ground_z = rain_terrain(xy);
    if (ground_z < -1e8) { return gc_none(); }
    // in view (its middle, half a metre up, with a margin)
    let mid = world_clip(vec3<f32>(xy, ground_z + 0.3));
    if (mid.w < -1.0 || (mid.w > 0.0 && any(abs(mid.xy) > vec2<f32>(mid.w * 1.2 + 1.5)))) { return gc_none(); }
    // nothing under the water, nor under a floor, a path or a rug laid on
    // the ground (the shelter map's top just over the terrain; a tree or a
    // roof higher up keeps it)
    if (ground_z < frame.cam_up.w + 0.05) { return gc_none(); }
    let at = gc_map_at(xy, ground_z);
    let ground = gc_ground_colour(at);
    if (ground.w < 0.5) { return gc_none(); }
    // the slope: grass thins on steep ground, stones gather there
    let gx = rain_terrain(xy + vec2<f32>(0.5, 0.0)) - rain_terrain(xy - vec2<f32>(0.5, 0.0));
    let gy = rain_terrain(xy + vec2<f32>(0.0, 0.5)) - rain_terrain(xy - vec2<f32>(0.0, 0.5));
    let slope = length(vec2<f32>(gx, gy));
    // the terrain's exact height (the coarse heights a few cm off), what
    // the tufts stand on and what a floor is judged against: a paving laid
    // a centimetre or two over the ground keeps them off (the two maps'
    // texels apart on a slope: a margin as steep)
    let exact = gc_ground_height(at);
    let base_z = select(ground_z, exact, exact > -1e8);
    let top = rain_surface_height(xy, base_z);
    if (top > base_z + 0.012 + 0.06 * slope && top < base_z + 3.5) { return gc_none(); }
    let k = gc_classify(ground.rgb);
    let steep = smoothstep(0.7, 1.4, slope);
    let sandy = smoothstep(0.14, 0.28, dot(ground.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)));
    // a beach: bare ground just over the water is sand far more often than
    // soil (rock and sand are alike by colour alone)
    let shore = 1.0 - smoothstep(0.8, 3.0, ground_z - frame.cam_up.w);
    let density = ground_cover.grid.z;
    let flowers = gc_noise(xy / 5.0);
    let grass_p = (k.x * 0.95 + k.w * 0.25 * (1.0 - 0.7 * sandy) * (1.0 - 0.85 * shore) + k.y * 0.1 * (1.0 - 0.7 * shore) + k.z * 0.3) * (1.0 - steep) * density;
    // (stones gather on a slope, but none stays on a cliff's face: the
    // heights there, half-metre cells, are too coarse to sit them on it)
    let cliff = smoothstep(1.1, 1.6, slope);
    let pebble_p = (k.y * 0.4 + k.w * 0.07 + steep * 0.15 * (1.0 - k.z)) * (1.0 - cliff) * density;
    let flower_p = k.x * 0.12 * smoothstep(0.55, 0.85, flowers) * (1.0 - steep) * density;
    let bush_p = min((k.x * 0.012 + k.w * 0.006 * (1.0 - sandy) * (1.0 - shore) + k.z * 0.004) * smoothstep(0.35, 0.6, gc_noise(xy / 11.0 + vec2<f32>(17.0))) * (1.0 - steep) * density, bush_most);
    // (bushes first: the cells past the plants' share are tested on them
    // alone, above)
    var kind = 0u;
    if (u < bush_p) {
        kind = GC_BUSH;
    } else if (rank >= keep) {
        return gc_none();
    } else if (u < bush_p + flower_p) {
        kind = GC_FLOWER;
    } else if (u < bush_p + flower_p + pebble_p) {
        kind = GC_PEBBLE;
    } else if (u < bush_p + flower_p + pebble_p + grass_p) {
        kind = GC_GRASS;
    }
    if (kind == 0u) { return gc_none(); }
    if (kind == GC_BUSH) { grow = select(0.0, 1.0, bush_fade > 0.0); }

    // thinned cells cover for the ones left out: wider, not taller
    let wide = min(inverseSqrt(max(keep, 0.01)), 3.0);
    let part = vertex / GC_PART_VERTICES;
    let local = vertex % GC_PART_VERTICES;
    let q = local / 6u;
    let corner = local % 6u;
    var ph = gc_hash(h + part * 7919u);
    let root_z = base_z - 0.02;
    // the wind: the weather's, or a light breeze
    var wind = frame.rain_wind.zw;
    if (length(wind) < 0.5) { wind = vec2<f32>(1.2, 0.7); }
    let gust = weather_gust();
    let t = frame.camera_pos.w;
    let wave = sin(t * 1.9 + dot(xy, normalize(wind)) * 0.45 + f32(h & 255u) * 0.02) * 0.5 + 0.5;
    // trodden: the footprints' map (env.wgsl `snow_print_at`, kept on for
    // the grass and filling in with time without snow: renderer.rs
    // `trail_on`, the viewer's `GRASS_SPRING`): laid flat away from the
    // print's middle, downhill of how hard it was pressed, where a foot
    // came down on it (a foot presses 0.8 at most); round a print just
    // pressed, not laid flat, it jiggles for a moment (`gc_jiggle`)
    let pressed = clamp(snow_print_at(xy) / 0.8, 0.0, 1.0);
    let flat = smoothstep(0.3, 0.7, pressed);
    let jig = gc_jiggle(xy, 0.05) * (1.0 - flat);
    var away = vec2<f32>(0.0);
    if (pressed > 0.03) {
        let o = 0.12;
        let g = vec2<f32>(
            snow_print_at(xy + vec2<f32>(o, 0.0)) - snow_print_at(xy - vec2<f32>(o, 0.0)),
            snow_print_at(xy + vec2<f32>(0.0, o)) - snow_print_at(xy - vec2<f32>(0.0, o)));
        if (length(g) > 1e-4) { away = -normalize(g); }
    }
    let sway = normalize(wind) * min(length(wind) / 8.0, 1.0) * (0.25 + 0.35 * gust) * (0.4 + 0.6 * wave) * (1.0 - 0.8 * flat);
    var out: GroundCoverOut;
    var s: GcStrip;
    var colour = gc_grass_colour(ground.rgb, k, &h);
    var snow = k.z;
    var variant = h & 0xffu;
    var part_kind = kind;
    let tall = mix(0.7, 1.35, gc_noise(xy / 3.0 + vec2<f32>(5.0)));
    if (kind == GC_GRASS || (kind == GC_FLOWER && part < 2u)) {
        // a blade (a flower's leaves: shorter ones); in snow only the
        // tallest few stand out of it
        if (kind == GC_GRASS && part >= 2u + u32(3.0 * (1.0 - k.z) + 0.5)) { return gc_none(); }
        let a = gc_rand(&ph) * 6.2831853;
        let facing = vec2<f32>(cos(a), sin(a));
        let r = gc_rand(&ph) * 0.07 * wide;
        let ra = gc_rand(&ph) * 6.2831853;
        let root = vec3<f32>(xy + vec2<f32>(cos(ra), sin(ra)) * r, root_z);
        var height = (0.22 + 0.25 * gc_rand(&ph)) * tall;
        // dry, rocky and snowed ground: short
        height *= mix(1.0, 0.55, k.y + k.w * 0.6 + k.z * 0.4);
        if (kind == GC_FLOWER) { height *= 0.55; }
        let shake = vec2<f32>(sin(t * 11.0 + f32(ph & 255u) * 0.1), cos(t * 8.5 + f32((ph >> 8u) & 255u) * 0.1));
        var lean = (facing * height * (0.15 + 0.4 * gc_rand(&ph)) + sway * height + shake * height * 0.3 * jig) * grow;
        let width = (0.03 + 0.02 * gc_rand(&ph)) * wide;
        // trodden: laid down away from the foot (each blade a little its
        // own way), low, darker where crushed
        let laid = normalize(select(facing, away * 0.7 + facing * 0.3, length(away) > 0.5) + vec2<f32>(1e-4, 0.0));
        lean = mix(lean, laid * height * 1.1 * grow, flat);
        s = gc_blade(root, q, corner, facing, lean, height * grow * (1.0 - 0.7 * flat), width, 0.8);
        part_kind = GC_GRASS;
        colour *= (0.92 + 0.16 * gc_rand(&ph)) * (1.0 - 0.22 * flat);
    } else if (kind == GC_FLOWER) {
        let a = f32(h & 1023u) * 0.0061359;
        let facing = vec2<f32>(cos(a), sin(a));
        let stem = (0.28 + 0.18 * gc_rand(&h)) * tall * (1.0 - 0.6 * flat);
        let shake = vec2<f32>(sin(t * 9.0 + f32(h & 255u) * 0.1), cos(t * 7.0 + f32((h >> 8u) & 255u) * 0.1));
        let lean = facing * 0.03 + sway * stem * 0.6 + select(facing, away, length(away) > 0.5) * stem * 0.9 * flat + shake * stem * 0.25 * jig;
        // at the bent stem's tip (gc_blade lowers it as it leans)
        let stem_h = stem * grow;
        let head = vec3<f32>(xy + lean, root_z + stem_h * (1.0 - 0.25 * min(length(lean) / max(stem_h, 1e-3), 1.0)));
        if (part == 2u) {
            // the stem
            s = gc_blade(vec3<f32>(xy, root_z), q, corner, facing, lean, stem * grow, 0.012, 0.2);
            part_kind = GC_GRASS;
            colour = vec3<f32>(0.06, 0.12, 0.03);
            snow = 0.0;
        } else {
            // the head, turned the way the stem's top points: five petals
            // rising from its middle into an open cup (flatter or deeper
            // by the flower), each a quad wider at its tip, its outline cut
            // in the fragment shader; its facing turns from the cup's axis
            // at its base to outward at its tip, as if curved; then the
            // heart, a small disc over them
            let size = (0.035 + 0.03 * gc_rand(&h)) * grow * min(wide, 1.6);
            let up = normalize(vec3<f32>(lean * 2.0, max(stem, 1e-3)));
            let helper = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(up.x) > 0.9);
            let ax = normalize(cross(helper, up));
            let ay = cross(up, ax);
            let c = gc_corner(corner);
            let idx = (part - 3u) * 3u + q;
            if (idx < 5u) {
                let spin = f32((h >> 10u) & 1023u) * 0.0061359;
                let aj = spin + f32(idx) * 1.2566371;
                let d = ax * cos(aj) + ay * sin(aj);
                let w = cross(up, d);
                let cup = 0.35 + 0.55 * f32((variant >> 1u) & 7u) / 7.0;
                let tip = d * cos(cup) + up * sin(cup);
                let half_w = mix(0.14, 0.5, c.y);
                s.pos = head + up * size * 0.02 + d * size * 0.06 + tip * size * c.y + w * (c.x * 2.0 - 1.0) * half_w * size;
                var np = normalize(cross(tip, w));
                if (dot(np, up) < 0.0) { np = -np; }
                s.normal = normalize(mix(up, np - d * 0.4, c.y));
                s.uv = vec2<f32>(c.x * 2.0 - 1.0, c.y);
                part_kind = GC_HEAD;
            } else {
                let cc = c * 2.0 - vec2<f32>(1.0);
                s.pos = head + up * size * 0.08 + (ax * cc.x + ay * cc.y) * size * 0.22;
                s.normal = up;
                s.uv = cc;
                part_kind = GC_HEART;
            }
            snow = 0.0;
        }
    } else if (kind == GC_BUSH) {
        // a dome of leafy cards, each turned out from the middle
        let radius = (0.25 + 0.25 * gc_rand(&h)) * mix(0.8, 1.2, tall) * grow;
        // brushed: anything pressed over its spread shakes it (the whole
        // bush, each card fluttering its own way); stepped well into, it
        // is pushed aside and down a little instead
        let pushed = smoothstep(0.5, 0.9, pressed);
        let shaken = gc_jiggle(xy, radius * 0.8) * (1.0 - pushed);
        let bush_shake = vec3<f32>(sin(t * 7.0 + f32(h & 255u) * 0.1), cos(t * 6.0 + f32((h >> 8u) & 255u) * 0.1), 0.0) * radius * 0.08 * shaken;
        let centre = vec3<f32>(xy + away * radius * 0.3 * pushed, root_z + radius * 0.55 * (1.0 - 0.35 * pushed)) + bush_shake;
        let a = gc_rand(&ph) * 6.2831853 + f32(q) * 2.0944;
        let el = 0.1 + 1.1 * gc_rand(&ph) * (f32(q) + 1.0) / 3.0;
        let dir = vec3<f32>(cos(a) * cos(el), sin(a) * cos(el), sin(el));
        let flutter = vec2<f32>(sin(t * 13.0 + f32(ph & 255u) * 0.1), cos(t * 11.0 + f32((ph >> 8u) & 255u) * 0.1)) * radius * 0.1 * shaken;
        let swayed = vec3<f32>(sway * 0.08 * dir.z + flutter * dir.z, 0.0);
        let at = centre + dir * radius * 0.45 + swayed;
        let ax = normalize(cross(vec3<f32>(0.0, 0.0, 1.0), dir) + vec3<f32>(1e-5, 0.0, 0.0));
        let ay = cross(dir, ax);
        let c = gc_corner(corner) * 2.0 - vec2<f32>(1.0);
        let size = radius * 0.75;
        s.pos = at + (ax * c.x + ay * c.y) * size;
        s.normal = dir;
        s.uv = c;
        part_kind = GC_LEAVES;
        variant = gc_hash(ph) & 0xffffu;
        let leaf = vec3<f32>(0.05, 0.10, 0.03);
        colour = mix(colour, leaf * (gc_luma(colour) / gc_luma(leaf)), 0.5) * (0.9 + 0.2 * gc_rand(&ph));
    } else {
        // pebbles: a few low domes of six faces, a stone now and then on
        // rocky ground
        let pebbles = 2u + (h & 3u);
        if (part >= pebbles) { return gc_none(); }
        let big = select(1.0, 3.0, k.y > 0.5 && gc_rand(&ph) < 0.12);
        let r = (0.025 + 0.05 * gc_rand(&ph)) * big * mix(1.0, 1.6, wide - 1.0) * grow;
        let off = vec2<f32>(gc_rand(&ph) - 0.5, gc_rand(&ph) - 0.5) * 0.35 * wide;
        // on the ground under itself, not the tuft's middle, laid along the
        // slope (rise over run: gx, gy are over a metre) and a little deeper
        // in it the steeper it is
        var pz = rain_terrain(xy + off) + (base_z - ground_z);
        if (pz < -1e8) { pz = base_z; }
        let tilt = vec2<f32>(gx, gy);
        let centre = vec3<f32>(xy + off, pz - r * (0.25 + 0.3 * min(slope, 1.0)));
        let peak = vec3<f32>((gc_rand(&ph) - 0.5) * r * 0.5, (gc_rand(&ph) - 0.5) * r * 0.5, r * (0.45 + 0.4 * gc_rand(&ph)));
        // the triangle q*2 + (corner / 3) of the six: the peak and two rim
        // points
        let tri = q * 2u + corner / 3u;
        let which = corner % 3u;
        let spin = gc_rand(&ph) * 6.2831853;
        var p = peak;
        if (which != 0u) {
            let i = (tri + which - 1u) % 6u;
            let a = spin + f32(i) * 1.0471976;
            var rh = gc_hash(ph + i * 31u);
            let rr = r * (0.75 + 0.5 * gc_rand(&rh));
            p = vec3<f32>(cos(a) * rr, sin(a) * rr * (0.7 + 0.3 * gc_rand(&rh)), 0.0);
        }
        s.pos = centre + p + vec3<f32>(0.0, 0.0, dot(tilt, p.xy));
        s.normal = vec3<f32>(0.0, 0.0, 1.0);
        s.uv = vec2<f32>(0.0, f32(which != 0u));
        part_kind = GC_PEBBLE;
        // the rock's own colour, a little darker and varied
        colour = mix(ground.rgb, vec3<f32>(dot(ground.rgb, vec3<f32>(0.333))), 0.6) * (0.8 + 0.35 * gc_rand(&ph));
        snow = k.z * 0.6;
    }
    if (grow <= 0.001) { return gc_none(); }
    out.world = s.pos;
    out.clip = world_clip(s.pos);
    out.normal = s.normal;
    out.uv = s.uv;
    out.colour = vec4<f32>(colour, snow);
    out.info = vec2<u32>(part_kind, variant);
    out.ground = ground.rgb;
    out.fade = select(1.0, bush_fade, kind == GC_BUSH);
    return out;
}

fn gc_dither(frag: vec2<f32>) -> f32 {
    let shift = f32(frame.anim_clock.x % 64u) * 5.588238;
    return fract(52.9829189 * fract(dot(frag + vec2<f32>(shift), vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_ground_cover(in: GroundCoverOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let kind = in.info.x;
    let variant = in.info.y;
    // (before any branch: derivatives in uniform control flow)
    let flat_n = cross(dpdx(in.world), dpdy(in.world));
    let r = length(in.uv);
    let r_aa = max(fwidth(r), 1e-4);
    let uv_aa = fwidth(in.uv);
    let view = normalize(frame.camera_pos.xyz - in.world);
    var base = in.colour.rgb;
    var n = normalize(in.normal);
    var through = 0.0;
    var occlusion = 1.0;
    if (kind == GC_GRASS) {
        // darker at the root, among the others
        occlusion = 0.55 + 0.45 * smoothstep(0.0, 0.6, in.uv.y);
        base *= 0.9 + 0.25 * in.uv.y;
        // in snow: its foot buried (the snow's own colour, no dark root),
        // a little caught on its tip
        let w = in.colour.w;
        let wobble = 0.08 * sin(in.uv.x * 5.0 + f32(variant));
        let buried = w * (1.0 - smoothstep(0.12, 0.38, in.uv.y + wobble));
        let capped = w * smoothstep(0.72, 0.95, in.uv.y + wobble) * 0.7;
        let s = max(buried, capped);
        occlusion = mix(occlusion, 1.0, w);
        base = mix(base, in.ground, s);
        through = 0.5 * (1.0 - s);
        // soft, as a lawn: half its normal up
        if (dot(n, view) < 0.0) { n = -n; }
        n = normalize(mix(n, vec3<f32>(0.0, 0.0, 1.0), 0.7));
    } else if (kind == GC_HEAD) {
        // a petal: narrow at the heart, round at its tip (pointed on some
        // flowers), within its quad (half as wide at its base as at its
        // tip: vs_ground_cover)
        let y = clamp(in.uv.y, 0.0, 1.0);
        let pointed = select(0.55, 1.0, (variant & 1u) == 1u);
        let half = 0.08 + 0.4 * pow(max(sin(3.14159 * min(pow(y, 0.7), 1.0)), 0.0), pointed);
        let quad = mix(0.14, 0.5, y);
        let edge = half - abs(in.uv.x) * quad;
        let cover = clamp(edge / max(uv_aa.x * quad + uv_aa.y * 0.5, 1e-4) + 0.5, 0.0, 1.0);
        if (cover <= gc_dither(in.clip.xy)) { discard; }
        let palette = array<vec3<f32>, 6>(
            vec3<f32>(0.85, 0.85, 0.82), vec3<f32>(0.85, 0.65, 0.05), vec3<f32>(0.45, 0.2, 0.65),
            vec3<f32>(0.75, 0.12, 0.10), vec3<f32>(0.25, 0.35, 0.85), vec3<f32>(0.85, 0.45, 0.6));
        base = palette[(variant >> 4u) % 6u];
        // deeper toward the heart, a faint vein down the middle
        base *= (0.7 + 0.3 * smoothstep(0.0, 0.5, y)) * (1.0 - 0.12 * (1.0 - smoothstep(0.0, 0.08, abs(in.uv.x) * quad)));
        through = 0.45;
        if (dot(n, view) < 0.0) { n = -n; }
    } else if (kind == GC_HEART) {
        let cover = clamp((1.0 - r) / r_aa + 0.5, 0.0, 1.0);
        if (cover <= gc_dither(in.clip.xy)) { discard; }
        // yellow or brown, its florets a fine bumpy grain
        let hearts = array<vec3<f32>, 3>(vec3<f32>(0.8, 0.55, 0.05), vec3<f32>(0.85, 0.7, 0.1), vec3<f32>(0.25, 0.14, 0.05));
        base = hearts[(variant >> 2u) % 3u] * (0.85 + 0.15 * sin(in.uv.x * 23.0) * sin(in.uv.y * 23.0));
        if (dot(n, view) < 0.0) { n = -n; }
    } else if (kind == GC_LEAVES) {
        // a cluster of small leaves in the card: a few ellipses in cells
        let cells = in.uv * 2.2 + vec2<f32>(f32(variant & 15u), f32(variant >> 4u & 15u));
        let id = floor(cells);
        var hh = gc_cell_hash(vec2<i32>(id) + vec2<i32>(i32(variant)));
        let centre = vec2<f32>(gc_rand(&hh), gc_rand(&hh)) * 0.6 + vec2<f32>(0.2);
        let a = gc_rand(&hh) * 6.2831853;
        var lp = fract(cells) - centre;
        lp = vec2<f32>(cos(a) * lp.x + sin(a) * lp.y, -sin(a) * lp.x + cos(a) * lp.y);
        let leaf = 1.0 - length(lp / vec2<f32>(0.42, 0.24));
        let rim = 1.0 - smoothstep(0.75, 1.0, length(in.uv));
        // (its edge as wide as the card's pixels, times the leaves' scale)
        let cover = clamp(leaf / max(r_aa * 2.2 / 0.24, 1e-3) + 0.5, 0.0, 1.0) * rim * in.fade;
        if (cover <= gc_dither(in.clip.xy)) { discard; }
        base *= 0.75 + 0.5 * gc_rand(&hh);
        through = 0.45;
        if (dot(n, view) < 0.0) { n = -n; }
        n = normalize(n + vec3<f32>(0.0, 0.0, 0.4));
        occlusion = 0.75 + 0.25 * (in.uv.y * 0.5 + 0.5);
        // in snow, snow on its top
        base = mix(base, in.ground, in.colour.w * smoothstep(0.3, 0.75, n.z));
    } else if (kind == GC_PEBBLE) {
        // flat faces
        n = normalize(flat_n + vec3<f32>(0.0, 0.0, 1e-7));
        if (n.z < 0.0) { n = -n; }
        base = mix(base, in.ground, in.colour.w * smoothstep(0.4, 0.8, n.z));
        occlusion = 0.8 + 0.2 * (1.0 - in.uv.y);
    }
    // lit as the terrain is (env.wgsl `terrain_pixel`): the classic sky's
    // sun and ambient with its haze, or the PBR shading of an EEP sky; the
    // root's darkness on the albedo, and the sun through a leaf seen
    // against it
    base *= occlusion;
    let dist = distance(in.world, frame.camera_pos.xyz);
    let sh = sun_shadow(in.world, n, dist, in.clip.xy);
    let behind = pow(max(dot(-view, frame.sun_dir.xyz), 0.0), 3.0);
    let glow = base * frame.sun_color.rgb * frame.sun_dir.w * sh * behind * through * 0.6;
    var color: vec3<f32>;
    if (is_classic_sky()) {
        let a = ll_atmos(in.world - frame.camera_pos.xyz);
        color = weather_fog(ll_haze(ll_classic_diffuse(base, n, in.world, sh, in.clip.xy, a) + glow, a), in.world);
    } else {
        color = apply_fog(shade_pbr(base, 0.0, 0.92, 0.92, 1.0, n, view, in.world, sh, in.clip.xy, true) + glow, in.world);
    }
    return vec4<f32>(color, 0.0);
}

// ---------------------------------------------------------- the ground map
// The terrain from straight above (`vs_shadow_terrain` with the shelter
// map's view): its colour as it is drawn (classic: the four detail
// textures by the composition; PBR: the materials' base colour), linear.
// The shadow pass binds no frame uniform: explicit gradients throughout.
struct GroundMapOut {
    @location(0) colour: vec4<f32>,
    // the terrain's height (m)
    @location(1) height: f32,
};

@fragment
fn fs_ground_map(in: TerrainShadowOut) -> GroundMapOut {
    let dx = dpdx(in.region_pos);
    let dy = dpdy(in.region_pos);
    let blend_dx = dpdx(vec2<f32>(in.comp, in.blend_noise));
    let blend_dy = dpdy(vec2<f32>(in.comp, in.blend_noise));
    let rec = records[in.record];
    var c: vec3<f32>;
    if ((rec.flags.x & FLAG_PBR) != 0u) {
        var surface: TerrainPbrOut;
        surface.normal = in.normal;
        surface.region_pos = in.region_pos;
        surface.comp = in.comp;
        surface.blend_noise = in.blend_noise;
        surface.record = in.record;
        c = terrain_material(surface, dx, dy, blend_dx, blend_dy, true, shadow_clamp).color.rgb;
    } else {
        let scale = max(rec.uv_st.x, 0.1);
        let tc = in.region_pos.xy / scale;
        let gx = dx.xy / scale;
        let gy = dy.xy / scale;
        let t0 = terrain_sample(rec.tex.x, tc, gx, gy).rgb;
        let t1 = terrain_sample(rec.tex.y, tc, gx, gy).rgb;
        let t2 = terrain_sample(rec.tex.z, tc, gx, gy).rgb;
        let t3 = terrain_sample(rec.tex.w, tc, gx, gy).rgb;
        let w = terrain_weights(clamp(in.comp, 0.0, 3.0));
        c = srgb_to_linear(t0 * w.x + t1 * w.y + t2 * w.z + t3 * w.w);
        if (rec.tex.x == 0u && rec.tex.y == 0u) {
            // env.wgsl terrain_color's flat palette (no detail textures)
            let p = vec3<f32>(0.62, 0.55, 0.40) * w.x + vec3<f32>(0.20, 0.32, 0.14) * w.y + vec3<f32>(0.30, 0.25, 0.18) * w.z + vec3<f32>(0.42, 0.42, 0.44) * w.w;
            c = srgb_to_linear(p) * 1.6;
        }
    }
    return GroundMapOut(vec4<f32>(c, 1.0), in.world_pos.z);
}
