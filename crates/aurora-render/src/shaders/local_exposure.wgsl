// Local exposure: how far from the frame's level each part of the picture
// is, for post.wgsl `local_gain`, which lifts the dark parts of a contrasted
// view and holds back its bright ones where one exposure cannot serve both.
// Aurora's own: the Second Life viewer has none. Four dispatches: a grid of
// 64 x 36 tiles by 32 steps of brightness (a bilateral grid, so that a wall
// keeps its own level up to the edge of a bright doorway), its blur, the
// frame's level, and a wide blur of the tiles. local_exposure.rs.

struct Params {
    // x the seconds since the last frame, y the easing's speed (1/s), z 1:
    // start from the target, w 1: hold the last level, whatever z says
    a: vec4<f32>,
    // x the most exposureF.glsl's curve gives under this sky, 0 where the
    // exposure takes nothing that could be given back
    b: vec4<f32>,
};

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var grid_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(2) var grid_in: texture_3d<f32>;
@group(0) @binding(3) var wide_out: texture_storage_2d<rgba16float, write>;
// each tile's mean log2 luminance and its mean luminance
@group(0) @binding(4) var<storage, read_write> tiles: array<vec2<f32>, 2304>;
// [0] the frame's level (log2 of its mean luminance), eased, [1] its target,
// [2] 1 once there is one, [3] the stops the exposure took from the view,
// 0 to 1: the most the shadows are given back
@group(0) @binding(5) var<storage, read_write> level: array<f32, 4>;
// exposure.wgsl `state`: [3] the whole exposure, [5] the curve's value
@group(0) @binding(6) var<storage, read> exposure: array<f32, 6>;
@group(0) @binding(7) var<uniform> p: Params;

const TILES: vec2<u32> = vec2<u32>(64u, 36u);
const BINS: u32 = 32u;
// post.wgsl has the same two
const LE_LOW: f32 = -10.0;
const LE_HIGH: f32 = 6.0;
const TAPS: u32 = 16u;
// Where the tone mapping reaches white, as exposed light.
const WHITE: f32 = 1.58;

// The light shown as white. What is over it counts as white: a sky ten times
// as bright looks the same, and taken whole it would put the frame's level
// over all the rest, which would then be lifted as if it stood in shadow.
fn white() -> f32 {
    return select(64.0, clamp(WHITE / max(exposure[3], 1e-6), 1e-3, 64.0), exposure[3] > 0.0);
}

fn lum(c: vec3<f32>) -> f32 {
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    // NaN and negative light count as black
    return select(0.0, clamp(l, 0.0, 64.0), l == l);
}

@compute @workgroup_size(8, 8)
fn cs_build(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= TILES)) {
        return;
    }
    let dims = textureDimensions(scene);
    let size = vec2<f32>(dims);
    // (sum, count) of each step of brightness, as shares of the taps: a sum
    // of 256 logs would lose its last digits in 16 bits
    var bins: array<vec2<f32>, 32>;
    var sum = vec2<f32>(0.0);
    let share = 1.0 / f32(TAPS * TAPS);
    let most = white();
    for (var j = 0u; j < TAPS; j++) {
        for (var i = 0u; i < TAPS; i++) {
            let uv = (vec2<f32>(id.xy) + (vec2<f32>(f32(i), f32(j)) + 0.5) / f32(TAPS)) / vec2<f32>(TILES);
            let c = textureLoad(scene, min(vec2<u32>(uv * size), dims - vec2<u32>(1u)), 0).rgb;
            let l = min(lum(c), most);
            let v = clamp(log2(max(l, 1e-9)), LE_LOW, LE_HIGH);
            let bin = min(u32((v - LE_LOW) / (LE_HIGH - LE_LOW) * f32(BINS)), BINS - 1u);
            bins[bin] += vec2<f32>(v, 1.0) * share;
            sum += vec2<f32>(v, l) * share;
        }
    }
    for (var k = 0u; k < BINS; k++) {
        textureStore(grid_out, vec3<i32>(vec3<u32>(id.xy, k)), vec4<f32>(bins[k], 0.0, 0.0));
    }
    tiles[id.y * TILES.x + id.x] = sum;
}

@compute @workgroup_size(4, 4, 4)
fn cs_blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let top = vec3<i32>(vec3<u32>(TILES, BINS)) - vec3<i32>(1);
    let at = vec3<i32>(id);
    if (any(at > top)) {
        return;
    }
    var sum = vec2<f32>(0.0);
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let o = vec3<i32>(x, y, z);
                let w = vec3<f32>(2.0) - abs(vec3<f32>(o));
                sum += textureLoad(grid_in, clamp(at + o, vec3<i32>(0), top), 0).rg * (w.x * w.y * w.z / 64.0);
            }
        }
    }
    textureStore(grid_out, at, vec4<f32>(sum, 0.0, 0.0));
}

var<workgroup> column: array<f32, 64>;

@compute @workgroup_size(64)
fn cs_level(@builtin(local_invocation_index) li: u32) {
    var sum = 0.0;
    for (var y = 0u; y < TILES.y; y++) {
        sum += tiles[y * TILES.x + li].y;
    }
    column[li] = sum;
    workgroupBarrier();
    if (li != 0u) {
        return;
    }
    var mean = 0.0;
    for (var i = 0u; i < TILES.x; i++) {
        mean += column[i];
    }
    let goal = clamp(log2(max(mean / f32(TILES.x * TILES.y), 1e-9)), LE_LOW, LE_HIGH);
    if (level[2] < 0.5 || p.a.z > 0.5 && p.a.w < 0.5) {
        level[0] = goal;
    } else if (p.a.w < 0.5) {
        level[0] = mix(level[0], goal, 1.0 - exp(-p.a.y * p.a.x));
    }
    level[1] = goal;
    level[2] = 1.0;
    let curve = exposure[5];
    level[3] = 0.0;
    if (p.b.x > 0.0 && curve > 0.0) {
        level[3] = clamp(log2(p.b.x / curve), 0.0, 1.0);
    }
}

@compute @workgroup_size(8, 8)
fn cs_wide(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= TILES)) {
        return;
    }
    let top = vec2<i32>(TILES) - vec2<i32>(1);
    let at = vec2<i32>(id.xy);
    var sum = 0.0;
    var weight = 0.0;
    for (var y = -12; y <= 12; y++) {
        for (var x = -12; x <= 12; x++) {
            let q = clamp(at + vec2<i32>(x, y), vec2<i32>(0), top);
            // sigma 6 tiles
            let w = exp(-f32(x * x + y * y) / 72.0);
            sum += tiles[u32(q.y) * TILES.x + u32(q.x)].x * w;
            weight += w;
        }
    }
    textureStore(wide_out, at, vec4<f32>(sum / weight, level[0], level[3], log2(white())));
}
