// Shadow casters no light reaches (shadow_occlusion.rs): under a roof, behind
// a wall, everything a cascade would draw there is behind what the light
// meets first, and its map keeps the nearest depth alone. As the main view's
// occlusion (occlusion.wgsl), seen from the light and per cascade:
//   cs_first:     the opaque casters seen from the light last frame, drawn
//                 first into each tile;
//   cs_hiz_first, cs_hiz_down: a pyramid of each tile, the farthest depth per
//                 texel (1: nothing drawn there);
//   cs_test:      every caster's sphere against the pyramid of its cascade;
//                 what passes and was not drawn first is drawn next.
// What is left out is behind a caster of this frame in each texel it could
// cover, so the map is the same to the bit.

// Must match gpu_cull.rs.
const BIN_SHADOW: u32 = 4u;
const BIN_SHADOW_ALPHA: u32 = 10u;
const COUNT_SHADOW_LEFT: u32 = 57u;
const OBJ_POSED: u32 = 32u;
const OBJ_BOUNDED: u32 = 1024u;
const FACE_OLD_LEVEL: u32 = 32u;
// Must match shadow_occlusion.rs: the lists of draws, three cascades each.
const LIST_FIRST: u32 = 0u;
const LIST_NEXT: u32 = 3u;
const LIST_ALPHA: u32 = 6u;
// texels of a tile per texel of the pyramid's first level
const BLOCK: u32 = 8u;

struct Params {
    cascades: array<mat4x4<f32>, 3>,
    // per cascade k: clip position in the cascade before from the one in k
    // (scale x, y, offset x, y; ShadowMerge)
    to_fine: array<vec4<f32>, 3>,
    // the farthest a depth of the cascade before may be laid in k (scale,
    // offset); how much nearer the light than a caster its occluder must be,
    // as a depth of k; the depth of a metre
    depth: array<vec4<f32>, 3>,
    // side of a tile in texels, slots per list, objects
    sizes: vec4<u32>,
}

@group(0) @binding(0) var<uniform> params: Params;

// ---- the pyramids

struct Tile {
    // atlas origin in texels, cascade, 1: the cascade before covers part
    // of this one
    at: vec4<u32>,
}

@group(0) @binding(1) var<uniform> tile: Tile;
@group(0) @binding(2) var atlas: texture_depth_2d;
@group(0) @binding(3) var nearest: sampler;
// the whole pyramid of the cascade before (cs_hiz_first), the level before
// (cs_hiz_down)
@group(0) @binding(4) var source: texture_2d<f32>;
@group(0) @binding(5) var level: texture_storage_2d<r32float, write>;

// The farthest depth of the pyramid `t` over the texels `lo` to `hi` of its
// tile, both inside it.
fn farthest(t: texture_2d<f32>, lo: vec2<f32>, hi: vec2<f32>) -> f32 {
    let first = lo / f32(BLOCK);
    let last = hi / f32(BLOCK);
    let span = max(last.x - first.x, last.y - first.y);
    // at most four texels a side
    var l = 0u;
    if (span > 3.0) {
        l = u32(ceil(log2(span / 3.0)));
    }
    l = min(l, textureNumLevels(t) - 1u);
    let dims = vec2<i32>(textureDimensions(t, l)) - vec2<i32>(1);
    let a = clamp(vec2<i32>(floor(first)) >> vec2<u32>(l), vec2<i32>(0), dims);
    let b = clamp(vec2<i32>(floor(last)) >> vec2<u32>(l), vec2<i32>(0), dims);
    var far = 0.0;
    for (var y = a.y; y <= b.y; y++) {
        for (var x = a.x; x <= b.x; x++) {
            far = max(far, textureLoad(t, vec2<i32>(x, y), l).r);
        }
    }
    return far;
}

fn max4(v: vec4<f32>) -> f32 {
    return max(max(v.x, v.y), max(v.z, v.w));
}

@compute @workgroup_size(8, 8)
fn cs_hiz_first(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(level))) {
        return;
    }
    let size = f32(params.sizes.x);
    let first = id.xy * BLOCK;
    let inv = 1.0 / vec2<f32>(textureDimensions(atlas));
    var far = 0.0;
    for (var y = 0u; y < BLOCK / 2u; y++) {
        for (var x = 0u; x < BLOCK / 2u; x++) {
            // (the corner of four texels)
            let corner = 2u * vec2<u32>(x, y) + 1u;
            far = max(far, max4(textureGather(atlas, nearest, vec2<f32>(tile.at.xy + first + corner) * inv)));
        }
    }
    let k = tile.at.z;
    if (tile.at.w != 0u && far > 0.0) {
        // where the cascade before holds this block, its casters are drawn
        // there alone and laid over this tile afterwards (shadow_merge.rs)
        let lo = vec2<f32>(first) / size * 2.0 - 1.0;
        let hi = vec2<f32>(first + BLOCK) / size * 2.0 - 1.0;
        // (rows go down while clip y goes up)
        let c0 = vec2<f32>(lo.x, -hi.y) * params.to_fine[k].xy + params.to_fine[k].zw;
        let c1 = vec2<f32>(hi.x, -lo.y) * params.to_fine[k].xy + params.to_fine[k].zw;
        if (all(c0 >= vec2<f32>(-1.0)) && all(c1 <= vec2<f32>(1.0))) {
            let t0 = vec2<f32>(c0.x * 0.5 + 0.5, 0.5 - c1.y * 0.5) * size - 1.0;
            let t1 = vec2<f32>(c1.x * 0.5 + 0.5, 0.5 - c0.y * 0.5) * size + 1.0;
            let fine = farthest(source, max(t0, vec2<f32>(0.0)), min(t1, vec2<f32>(size - 1.0)));
            if (fine < 1.0) {
                // (it is read between its texels' centres, along their slope,
                // which may add MERGE_BIAS_MAX, once more from each cascade
                // to the next: the offset has it)
                far = min(far, fine * params.depth[k].x + params.depth[k].y);
            }
        }
    }
    textureStore(level, id.xy, vec4<f32>(far, 0.0, 0.0, 0.0));
}

@compute @workgroup_size(8, 8)
fn cs_hiz_down(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(level);
    if (any(id.xy >= dims)) {
        return;
    }
    let lim = vec2<i32>(textureDimensions(source)) - vec2<i32>(1);
    let p = vec2<i32>(id.xy) * 2;
    // a level of odd size: its last texel also holds the third one
    let more = vec2<i32>(id.xy + vec2<u32>(1u) == dims) * (lim - p);
    let q = min(max(p + vec2<i32>(1), p + more), lim);
    var far = 0.0;
    for (var y = p.y; y <= q.y; y++) {
        for (var x = p.x; x <= q.x; x++) {
            far = max(far, textureLoad(source, vec2<i32>(x, y), 0).r);
        }
    }
    textureStore(level, id.xy, vec4<f32>(far, 0.0, 0.0, 0.0));
}

// ---- the casters

struct CullFace {
    index_count: u32,
    first_index: u32,
    base_vertex: i32,
    object: u32,
    bits: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
}

struct CullObject {
    sphere: vec4<f32>,
    flags: u32,
    avatar: u32,
    state: u32,
    anchor: u32,
    boxes: u32,
    box_count: u32,
    binds: u32,
    arrive: u32,
}

@group(1) @binding(0) var<storage, read> faces: array<CullFace>;
// this frame's bins and spheres (cull.wgsl)
@group(1) @binding(1) var<storage, read> bins: array<u32>;
@group(1) @binding(2) var<storage, read_write> bin_counts: array<atomic<u32>>;
@group(1) @binding(3) var<storage, read> spheres: array<vec4<f32>>;
// DrawIndexedIndirect, `sizes.y` slots a list, and the lists' lengths
@group(1) @binding(4) var<storage, read_write> lists: array<u32>;
@group(1) @binding(5) var<storage, read_write> counts: array<atomic<u32>, 9>;
// by record, a bit per cascade: an opaque caster the light saw last frame
@group(1) @binding(6) var<storage, read_write> lit: array<atomic<u32>>;
@group(1) @binding(7) var pyramids: texture_2d_array<f32>;
// the scene's objects (cull.wgsl)
@group(1) @binding(8) var<storage, read> objects: array<CullObject>;

fn bin_arg(bin: u32, j: u32) -> u32 {
    return (bin * params.sizes.y + j) * 5u;
}

fn append(list: u32, a: u32) {
    let at = (list * params.sizes.y + atomicAdd(&counts[list], 1u)) * 5u;
    for (var n = 0u; n < 5u; n++) {
        lists[at + n] = bins[a + n];
    }
}

// A caster not drawn this frame, for the figures and for the choice of the
// next frames (shadow_occlusion.rs `Worth`).
fn leave_out(k: u32, a: u32) {
    atomicAdd(&bin_counts[COUNT_SHADOW_LEFT + k], 1u);
    atomicAdd(&bin_counts[COUNT_SHADOW_LEFT + 3u + k], bins[a] / 3u);
}

fn was_lit(rec: u32, k: u32) -> bool {
    return rec < arrayLength(&lit) && ((atomicLoad(&lit[rec]) >> k) & 1u) != 0u;
}

@compute @workgroup_size(64)
fn cs_first(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    let k = group.y;
    let bin = BIN_SHADOW + k;
    if (id.x >= atomicLoad(&bin_counts[bin])) {
        return;
    }
    let a = bin_arg(bin, id.x);
    if (was_lit(bins[a + 4u], k)) {
        append(LIST_FIRST + k, a);
    }
}

// Whether the sphere `s` of a caster holds what it draws. A posed mesh whose
// pose gives nothing sane keeps the sphere of its skeleton (cull.wgsl
// `world_sphere`), whatever it measures.
fn bounded(face: CullFace, s: vec4<f32>) -> bool {
    let flags = objects[face.object].flags;
    return (flags & OBJ_BOUNDED) != 0u && (face.bits & FACE_OLD_LEVEL) == 0u
        && ((flags & OBJ_POSED) == 0u || s.w != objects[face.object].sphere.w);
}

// Whether the light may see a caster of cascade `k` past what was drawn
// first. The cascades are orthographic along the light.
fn seen_by_light(k: u32, s: vec4<f32>) -> bool {
    let m = params.cascades[k];
    let p = (m * vec4<f32>(s.xyz, 1.0)).xyz;
    let r = s.w * length(vec3<f32>(m[0].x, m[1].x, m[2].x));
    let size = f32(params.sizes.x);
    // its square in the tile, a texel around it (rasterization), what is out
    // of the tile left out: nothing is drawn there
    let lo = vec2<f32>(p.x - r, -p.y - r);
    let hi = vec2<f32>(p.x + r, -p.y + r);
    let t0 = max((lo * 0.5 + 0.5) * size - 1.0, vec2<f32>(0.0));
    let t1 = min((hi * 0.5 + 0.5) * size + 1.0, vec2<f32>(size - 1.0));
    if (!(all(t0 <= t1))) {
        return true;
    }
    let first = t0 / f32(BLOCK);
    let last = t1 / f32(BLOCK);
    let span = max(last.x - first.x, last.y - first.y);
    var l = 0u;
    if (span > 3.0) {
        l = u32(ceil(log2(span / 3.0)));
    }
    l = min(l, textureNumLevels(pyramids) - 1u);
    let dims = vec2<i32>(textureDimensions(pyramids, l)) - vec2<i32>(1);
    let a = clamp(vec2<i32>(floor(first)) >> vec2<u32>(l), vec2<i32>(0), dims);
    let b = clamp(vec2<i32>(floor(last)) >> vec2<u32>(l), vec2<i32>(0), dims);
    // the nearest the light its sphere comes, less the margin
    let near = p.z - s.w * params.depth[k].w - params.depth[k].z;
    for (var y = a.y; y <= b.y; y++) {
        for (var x = a.x; x <= b.x; x++) {
            // (a depth that is not a number passes)
            if (!(near > textureLoad(pyramids, vec2<i32>(x, y), k, l).r)) {
                return true;
            }
        }
    }
    return false;
}

fn abs_radius(s: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(s.xyz, abs(s.w));
}

@compute @workgroup_size(64)
fn cs_test(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    let k = group.y % 3u;
    let alpha = group.y >= 3u;
    let bin = select(BIN_SHADOW, BIN_SHADOW_ALPHA, alpha) + k;
    if (id.x >= atomicLoad(&bin_counts[bin])) {
        return;
    }
    let a = bin_arg(bin, id.x);
    let rec = bins[a + 4u];
    let face = faces[rec];
    var seen = true;
    if (face.object < params.sizes.z) {
        // (its radius's sign says something else: cull.wgsl WEATHER_SIGN)
        let s = abs_radius(spheres[face.object]);
        seen = !bounded(face, s) || seen_by_light(k, s);
    }
    if (alpha) {
        if (seen) {
            append(LIST_ALPHA + k, a);
        } else {
            leave_out(k, a);
        }
    } else {
        let was = was_lit(rec, k);
        if (seen && !was) {
            append(LIST_NEXT + k, a);
        } else if (!seen && !was) {
            leave_out(k, a);
        }
        if (seen != was && rec < arrayLength(&lit)) {
            if (seen) {
                atomicOr(&lit[rec], 1u << k);
            } else {
                atomicAnd(&lit[rec], ~(1u << k));
            }
        }
    }
}
