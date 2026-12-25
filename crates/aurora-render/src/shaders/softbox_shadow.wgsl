// The shadow of a light with a size (the photo mode's softbox): percentage-
// closer soft shadows (Fernando, SIGGRAPH 2005) in a projector's map. Unlike
// `projector_soft` (common.wgsl), a caster counts only where the light's size
// brings its shadow to the point, so that one far above does not blur the
// edge of one that touches; and the margins are in metres, small enough for
// a nose to shadow a cheek under a wide beam.
//
// The search for casters is the same at every pixel; only the filter's taps
// turn with the pixel. A search that turned found a caster in some pixels and
// not in their neighbours, where only one or two of its samples could meet it
// (one close above, its penumbra a few centimetres; a far one only just
// within reach), and so dotted the edge or blurred it by fits. What a sample
// misses is now missed alike by neighbouring pixels: no dots. Where a caster
// is first met the light can still step, in a clean line, which neither a
// turned search nor more samples takes away.

const SOFTBOX_SEARCH: u32 = 64u;
const SOFTBOX_TAPS: u32 = 64u;
// The point is moved this far along its normal (m).
const SOFTBOX_LIFT: f32 = 0.01;
// What must be this much nearer the light to cast (m).
const SOFTBOX_MARGIN: f32 = 0.01;

// The direction of sample `i`: the golden angle, turned by `turn` (0 to 1).
fn softbox_way(i: u32, turn: f32) -> vec2<f32> {
    let angle = 2.39996323 * f32(i) + 6.28318531 * turn;
    return vec2<f32>(cos(angle), sin(angle));
}

fn softbox_light(map: texture_depth_2d, compare: sampler_comparison, m: mat4x4<f32>, world: vec3<f32>, n: vec3<f32>,
    origin: vec2<f32>, side: f32, light: f32, turn: f32) -> f32 {
    let q = world + n * SOFTBOX_LIFT;
    let lp = m * vec4<f32>(q, 1.0);
    let z = lp.w;
    if (z <= 0.0) {
        return 1.0;
    }
    let receiver = lp.z / z;
    let uv = vec2<f32>(lp.x / z * 0.5 + 0.5, 0.5 - lp.y / z * 0.5);
    let row_x = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row_y = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let row_z = vec3<f32>(m[0].z, m[1].z, m[2].z);
    let row_w = vec3<f32>(m[0].w, m[1].w, m[2].w);
    // the stored depth is a + b / distance
    let a = dot(row_z, row_w) / max(dot(row_w, row_w), 1e-12);
    let b = m[3].z - a * m[3].w;
    let margin = max(SOFTBOX_MARGIN * abs(b) / (z * z), 1e-6);
    // map units across a metre at the point
    let per_metre = 0.5 * vec2<f32>(length(row_x), length(row_y)) / z;
    // the depth of the receiver's plane across the map, from two steps on it
    let t = normalize(cross(n, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9)));
    let pa = m * vec4<f32>(q + t * 0.05, 1.0);
    let pb = m * vec4<f32>(q + cross(n, t) * 0.05, 1.0);
    let da = vec3<f32>(pa.x / pa.w * 0.5 + 0.5 - uv.x, 0.5 - pa.y / pa.w * 0.5 - uv.y, pa.z / pa.w - receiver);
    let db = vec3<f32>(pb.x / pb.w * 0.5 + 0.5 - uv.x, 0.5 - pb.y / pb.w * 0.5 - uv.y, pb.z / pb.w - receiver);
    let det = da.x * db.y - da.y * db.x;
    var slope = vec2<f32>(0.0);
    if (abs(det) > 1e-12) {
        slope = vec2<f32>(db.y * da.z - da.y * db.z, da.x * db.z - db.x * da.z) / det;
    }
    let texel = 1.0 / side;
    let low = vec2<f32>(0.5 * texel);
    let high = vec2<f32>(1.0 - 0.5 * texel);
    // the widest penumbra, each way: the light's own radius, that of a
    // caster halfway to the light
    var width = 0.0;
    var casters = 0.0;
    for (var i = 0u; i < SOFTBOX_SEARCH; i++) {
        // closer together near the point, where the small gaps are, and
        // where a caster close above has its whole reach
        let step = (f32(i) + 0.5) / f32(SOFTBOX_SEARCH);
        let away = light * step * sqrt(step);
        let at = vec2<i32>(floor(origin + clamp(uv + softbox_way(i, 0.0) * away * per_metre, low, high) * side));
        let stored = textureLoad(map, at, 0);
        let centre = (vec2<f32>(at) + 0.5 - origin) / side;
        if (stored < 1.0 && stored < receiver + dot(slope, centre - uv) - margin) {
            let caster = b / (stored - a);
            let reach = min(light * (z - caster) / max(caster, 1e-3), light);
            if (caster > 0.0 && caster < z && away <= reach + texel / per_metre.x) {
                width += reach;
                casters += 1.0;
            }
        }
    }
    if (casters == 0.0) {
        return 1.0;
    }
    let radius = max(width / casters * per_metre, vec2<f32>(1.5 * texel));
    var sum = 0.0;
    for (var i = 0u; i < SOFTBOX_TAPS; i++) {
        let o = softbox_way(i, turn) * sqrt((f32(i) + 0.5) / f32(SOFTBOX_TAPS)) * radius;
        let local = clamp(uv + o, low, high);
        sum += textureSampleCompareLevel(map, compare, (origin + local * side) / vec2<f32>(textureDimensions(map)),
            receiver + dot(slope, local - uv) - margin);
    }
    return sum / f32(SOFTBOX_TAPS);
}
