// Far terrain's surface (far_terrain.rs, Aurora's own): the regions past the
// draw distance as a few hundred low-detail patches, appended to the scene's
// shaders so that they take the same light, haze, fog and curvature as the
// terrain they continue. far_terrain_cull.wgsl chose the patches and their
// detail.

struct FarNode {
    origin: vec2<f32>,      // south-west corner (region m)
    size: f32,              // side (m)
    slot: u32,              // layer of the pictures, block of the heights
    heights: vec2<f32>,     // lowest, highest (m)
    skirt: f32,             // how far the edges hang down (m)
    real: u32,              // 1: `mask` says where the real terrain is
    mask: vec2<u32>,        // the 8 x 8 chunks of 32 m with real terrain
    blocks: vec2<u32>,      // x how many blocks stand on it
    errors: vec4<f32>,      // how far each level strays from the finest (m)
};

struct FarParams {
    planes: array<vec4<f32>, 5>,
    eye: vec4<f32>,         // xyz the camera (region m), w pixels per radian
    reach: vec4<f32>,       // x where it starts (the real terrain's end, m), y the crossfade's width, z how far it goes, w the last part it fades over
    sea: vec4<f32>,         // x the water's height (m), y under it nothing is drawn, z patches, w the curvature's 1 / 2R
    jitter: vec4<f32>,      // x the frame's dither offset, y where the blocks start (m), z their crossfade's width
};

@group(3) @binding(0) var<storage, read> far_nodes: array<FarNode>;
@group(3) @binding(1) var<storage, read> far_heights: array<f32>;
@group(3) @binding(2) var<storage, read> far_visible: array<u32>;
@group(3) @binding(3) var<uniform> far: FarParams;
@group(3) @binding(4) var far_pictures: texture_2d_array<f32>;
@group(3) @binding(5) var far_sampler: sampler;
// x: corner and sides (8 bits each, in 256ths of the patch), y and z: foot
// and top (m); FAR_BLOCKS to a slot
@group(3) @binding(6) var<storage, read> far_blocks: array<vec4<f32>>;

const FAR_BLOCKS: u32 = 128u;

const FAR_SIDE: u32 = 33u;
const FAR_GRID: u32 = FAR_SIDE * FAR_SIDE;
// the heights kept: one more on either side, for the light
const FAR_KEPT: u32 = FAR_SIDE + 2u;
// The real terrain goes on a little past where this starts (its chunks are
// kept whole): this is drawn that much nearer there, so that it wins over it.
const FAR_PULL: f32 = 0.01;
const FAR_PULL_LENGTH: f32 = 96.0;

struct FarOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) slot: u32,
    @location(4) @interpolate(flat) real: u32,
    @location(5) @interpolate(flat) mask: vec2<u32>,
};

fn far_height(base: u32, p: vec2<i32>) -> f32 {
    let q = vec2<u32>(p + vec2<i32>(1));
    return far_heights[base + q.y * FAR_KEPT + q.x];
}

@vertex
fn vs_far(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FarOut {
    let node = far_nodes[far_visible[instance]];
    // the grid's vertices, then the skirt's: the four edges in turn
    var at = vec2<u32>(vertex % FAR_SIDE, vertex / FAR_SIDE);
    var drop = 0.0;
    if (vertex >= FAR_GRID) {
        let edge = (vertex - FAR_GRID) / FAR_SIDE;
        let k = (vertex - FAR_GRID) % FAR_SIDE;
        let last = FAR_SIDE - 1u;
        switch edge {
            case 0u: { at = vec2<u32>(k, 0u); }
            case 1u: { at = vec2<u32>(last, k); }
            case 2u: { at = vec2<u32>(k, last); }
            default: { at = vec2<u32>(0u, k); }
        }
        drop = node.skirt;
    }
    let base = node.slot * FAR_KEPT * FAR_KEPT;
    let p = vec2<i32>(at);
    let h = far_height(base, p);
    let share = vec2<f32>(at) / f32(FAR_SIDE - 1u);
    let step = node.size / f32(FAR_SIDE - 1u);
    let slope = vec2<f32>(
        far_height(base, p + vec2<i32>(1, 0)) - far_height(base, p - vec2<i32>(1, 0)),
        far_height(base, p + vec2<i32>(0, 1)) - far_height(base, p - vec2<i32>(0, 1)),
    ) / (2.0 * step);
    var out: FarOut;
    out.world_pos = vec3<f32>(node.origin + share * node.size, h - drop);
    out.clip = world_clip(out.world_pos);
    if (node.real != 0u) {
        let d = distance(out.world_pos, far.eye.xyz);
        let pull = FAR_PULL * (1.0 - smoothstep(far.reach.x, far.reach.x + FAR_PULL_LENGTH, d));
        out.clip.z *= 1.0 + pull;
    }
    out.normal = normalize(vec3<f32>(-slope, 1.0));
    // the picture's first row is its north edge
    out.uv = vec2<f32>(share.x, 1.0 - share.y);
    out.slot = node.slot;
    out.real = node.real;
    out.mask = node.mask;
    return out;
}

// Whether the real terrain is drawn in the 32 m chunk this point is in.
fn far_real_chunk(in: FarOut) -> bool {
    if (in.real == 0u) { return false; }
    let c = vec2<u32>(clamp(vec2<f32>(in.uv.x, 1.0 - in.uv.y) * 8.0, vec2<f32>(0.0), vec2<f32>(7.0)));
    let bit = c.y * 8u + c.x;
    return (select(in.mask.x, in.mask.y, bit >= 32u) & (1u << (bit % 32u))) != 0u;
}

// Whether this pixel is the far terrain's: dithered in where the real
// terrain ends, out where this does, nothing deep under the sea.
fn far_kept(in: FarOut) -> bool {
    if (in.world_pos.z < far.sea.y) { return false; }
    var keep = 1.0;
    let d = distance(in.world_pos, far.eye.xyz);
    if (far_real_chunk(in)) {
        keep = clamp((d - (far.reach.x - far.reach.y)) / max(far.reach.y, 1e-3), 0.0, 1.0);
    }
    keep = min(keep, clamp((far.reach.z - d) / max(far.reach.w, 1e-3), 0.0, 1.0));
    return keep > 0.0 && fract(fog_ign(in.clip.xy) + far.jitter.x) < keep;
}

struct FarShaded {
    color: vec3<f32>,
    albedo: vec3<f32>,
    normal: vec3<f32>,
};

// terrain_color (env.wgsl) without what far away cannot be seen: no detail
// textures, shadows, wet sand, caustics nor local lights.
fn far_shade(in: FarOut, dx: vec2<f32>, dy: vec2<f32>) -> FarShaded {
    let albedo = textureSampleGrad(far_pictures, far_sampler, in.uv, i32(in.slot), dx, dy).rgb;
    return far_lit(albedo, normalize(in.normal), in.world_pos, in.clip.xy);
}

fn far_lit(albedo: vec3<f32>, n: vec3<f32>, world_pos: vec3<f32>, pixel: vec2<f32>) -> FarShaded {
    var out: FarShaded;
    if (is_classic_sky()) {
        let a = ll_atmos(world_pos - frame.camera_pos.xyz);
        let lit = ll_haze(ll_classic_sun_ambient(albedo, n, 1.0, pixel, a) * ll_final_scale(), a);
        if (water_fogs_source(world_pos)) {
            out.color = apply_fog_known(lit, world_pos, true);
        } else {
            out.color = weather_fog(lit, world_pos);
        }
    } else {
        let v = normalize(frame.camera_pos.xyz - world_pos);
        let lit = shade_pbr(albedo, 0.0, 0.95, 0.95, 1.0, n, v, world_pos, 1.0, pixel, true);
        out.color = apply_fog(lit, world_pos);
    }
    out.albedo = albedo;
    out.normal = n;
    return out;
}

@fragment
fn fs_far(in: FarOut) -> @location(0) vec4<f32> {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    // (the shading on the branch that keeps the pixel, as fs_terrain)
    var out = vec4<f32>(0.0);
    if (far_kept(in)) {
        out = vec4<f32>(far_shade(in, dx, dy).color, 1.0);
    } else {
        discard;
    }
    return out;
}

@fragment
fn fs_far_g(in: FarOut) -> GOut {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    var o: GOut;
    if (far_kept(in)) {
        let s = far_shade(in, dx, dy);
        o.color = vec4<f32>(s.color, 1.0);
        // matte, not metallic: no screen-space reflection on it
        o.gbuf = vec4<f32>(oct_encode(s.normal), 1.0, 0.0);
        o.albedo = vec4<f32>(s.albedo, 1.0);
    } else {
        discard;
    }
    return o;
}

// ------------------------------------------------- what stands on the land
//
// Plain blocks for the buildings seen when the land was surveyed
// (far_survey.rs): five faces, coloured by the patch's picture from above.

@vertex
fn vs_far_block(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FarOut {
    let node = far_nodes[instance / FAR_BLOCKS];
    let block = far_blocks[node.slot * FAR_BLOCKS + instance % FAR_BLOCKS];
    let packed = bitcast<u32>(block.x);
    let corner = vec2<f32>(f32(packed & 0xffu), f32((packed >> 8u) & 0xffu)) / 256.0;
    let sides = vec2<f32>(f32((packed >> 16u) & 0xffu), f32(packed >> 24u)) / 256.0;
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = quad[vertex % 6u];
    var at = vec3<f32>(c, 1.0);
    var n = vec3<f32>(0.0, 0.0, 1.0);
    switch vertex / 6u {
        case 1u: { at = vec3<f32>(c.x, 0.0, c.y); n = vec3<f32>(0.0, -1.0, 0.0); }
        case 2u: { at = vec3<f32>(1.0, c.x, c.y); n = vec3<f32>(1.0, 0.0, 0.0); }
        case 3u: { at = vec3<f32>(1.0 - c.x, 1.0, c.y); n = vec3<f32>(0.0, 1.0, 0.0); }
        case 4u: { at = vec3<f32>(0.0, 1.0 - c.x, c.y); n = vec3<f32>(-1.0, 0.0, 0.0); }
        default: {}
    }
    let share = corner + at.xy * sides;
    var out: FarOut;
    out.world_pos = vec3<f32>(node.origin + share * node.size, mix(block.y, block.z, at.z));
    out.clip = world_clip(out.world_pos);
    out.normal = n;
    // (a wall takes its roof's colour, a little inside the edge)
    let inside = corner + mix(vec2<f32>(0.12), vec2<f32>(0.88), at.xy) * sides;
    let uv = select(inside, share, n.z > 0.5);
    out.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    out.slot = node.slot;
    out.real = node.real;
    out.mask = node.mask;
    return out;
}

// The objects themselves are drawn up to the draw distance, nearer than the
// real land's end.
fn far_block_kept(in: FarOut) -> bool {
    var keep = 1.0;
    let d = distance(in.world_pos, far.eye.xyz);
    if (far_real_chunk(in)) {
        keep = clamp((d - far.jitter.y) / max(far.jitter.z, 1e-3), 0.0, 1.0);
    }
    keep = min(keep, clamp((far.reach.z - d) / max(far.reach.w, 1e-3), 0.0, 1.0));
    return keep > 0.0 && fract(fog_ign(in.clip.xy) + far.jitter.x) < keep;
}

@fragment
fn fs_far_block(in: FarOut) -> @location(0) vec4<f32> {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    var out = vec4<f32>(0.0);
    if (far_block_kept(in)) {
        out = vec4<f32>(far_shade(in, dx, dy).color, 1.0);
    } else {
        discard;
    }
    return out;
}

@fragment
fn fs_far_block_g(in: FarOut) -> GOut {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    var o: GOut;
    if (far_block_kept(in)) {
        let s = far_shade(in, dx, dy);
        o.color = vec4<f32>(s.color, 1.0);
        o.gbuf = vec4<f32>(oct_encode(s.normal), 1.0, 0.0);
        o.albedo = vec4<f32>(s.albedo, 1.0);
    } else {
        discard;
    }
    return o;
}

// ------------------------------------------------- the regions' light objects
//
// One mesh a region (far_objects.rs), coloured at its vertices.

struct FarPlace {
    origin: vec2<f32>,      // the region's corner (region m)
    hidden: f32,            // objects nearer than that are the scene's
    push: f32,              // drawn that much farther (part of the distance)
};

@group(3) @binding(7) var<storage, read> far_places: array<FarPlace>;
// each object's centre from the corner, and radius (m)
@group(3) @binding(8) var<storage, read> far_objects: array<vec4<f32>>;

// far_objects.rs LOWEST, SPAN
const FAR_LOWEST: f32 = -64.0;
const FAR_SPAN: f32 = 384.0;

struct FarModelOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_far_model(
    @location(0) xy: vec2<f32>,
    @location(1) z: f32,
    @location(2) object: u32,
    @location(3) color: vec4<f32>,
    @builtin(instance_index) instance: u32,
) -> FarModelOut {
    let place = far_places[instance];
    var out: FarModelOut;
    out.world_pos = vec3<f32>(place.origin + xy * FAR_SPAN + FAR_LOWEST, z);
    out.clip = world_clip(out.world_pos);
    // (reverse-Z: the depth of a point `push` farther, at the same place on
    // the screen; behind the scene's own object while both are drawn)
    out.clip.z = out.clip.z / (1.0 + place.push);
    // (as the scene's own cull, cull.wgsl: one or the other draws it)
    let o = far_objects[object];
    if (distance(vec3<f32>(place.origin, 0.0) + o.xyz, far.eye.xyz) - o.w <= place.hidden) {
        out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    }
    out.color = vec4<f32>(srgb_to_linear(color.rgb), color.a);
    return out;
}

// Whether this pixel is drawn: out where the far terrain ends, and a
// see-through surface (leaves) only in part.
fn far_model_kept(in: FarModelOut) -> bool {
    if (in.world_pos.z < far.sea.y) { return false; }
    let d = distance(in.world_pos, far.eye.xyz);
    let there = select(in.color.a, 1.0, in.color.a > 0.95);
    let keep = there * clamp((far.reach.z - d) / max(far.reach.w, 1e-3), 0.0, 1.0);
    return keep > 0.0 && fract(fog_ign(in.clip.xy) + far.jitter.x) < keep;
}

// A simplified mesh has no normals worth keeping: each triangle's own,
// turned to the eye.
fn far_model_shade(in: FarModelOut, dx: vec3<f32>, dy: vec3<f32>) -> FarShaded {
    var n = cross(dx, dy);
    let size = length(n);
    n = select(vec3<f32>(0.0, 0.0, 1.0), n / size, size > 1e-12);
    if (dot(n, far.eye.xyz - in.world_pos) < 0.0) { n = -n; }
    return far_lit(in.color.rgb, n, in.world_pos, in.clip.xy);
}

@fragment
fn fs_far_model(in: FarModelOut) -> @location(0) vec4<f32> {
    let dx = dpdx(in.world_pos);
    let dy = dpdy(in.world_pos);
    var out = vec4<f32>(0.0);
    if (far_model_kept(in)) {
        out = vec4<f32>(far_model_shade(in, dx, dy).color, 1.0);
    } else {
        discard;
    }
    return out;
}

@fragment
fn fs_far_model_g(in: FarModelOut) -> GOut {
    let dx = dpdx(in.world_pos);
    let dy = dpdy(in.world_pos);
    var o: GOut;
    if (far_model_kept(in)) {
        let s = far_model_shade(in, dx, dy);
        o.color = vec4<f32>(s.color, 1.0);
        o.gbuf = vec4<f32>(oct_encode(s.normal), 1.0, 0.0);
        o.albedo = vec4<f32>(s.albedo, 1.0);
    } else {
        discard;
    }
    return o;
}
