// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llface.cpp, newview/llface.h, llprimitive/lltextureanim.cpp,
//   llprimitive/lltextureanim.h, newview/llviewertextureanim.cpp,
//   newview/llviewertextureanim.h, newview/llvovolume.cpp,
//   newview/llvovolume.h, newview/pipeline.cpp,
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class1/deferred/shadowAlphaMaskF.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl,
//   newview/app_settings/shaders/class1/deferred/textureUtilV.glsl
//     Copyright (C) 2007-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// What the ray-traced passes share (rt_shadows.rs): the scene's tables as
// a ray's hit reads them, the placement of a vertex as the vertex shaders
// place it (object.wgsl `placed_model`: palette times inverse bind, blended
// over four joints; a worn prim placed by its anchor; `live_delta` its
// live morphs), and the surface under a hit (its record, normal, texture
// coordinates and base colour). Prepended to each ray-traced shader.
//
// Group 1 is the scene, group 2 the renderer's bindless textures.
//
// `SHADOW_CULL`, put before this file (rt_shadows.rs `source`): the ray
// flag of the shadow rays' culling (rt_shadows.rs `Cull`), by default the
// faces met from their front, so that a one-sided face casts only from its
// side turned to the light (#3895). The instances' flags (rt_shadows.rs
// `facing`) keep a face drawn on both sides and a mirrored one right.

const FLAG_FULLBRIGHT: u32 = 1u;
const FLAG_ALPHA_MASK: u32 = 2u;
const FLAG_ALPHA_BLEND: u32 = 4u;
const FLAG_PBR: u32 = 8u;
const FLAG_PLANAR: u32 = 32u;
const FLAG_TERRAIN: u32 = 64u;
const FLAG_LEGACY_MAT: u32 = 256u;
const FLAG_TEX_ANIM: u32 = 1024u;
const FLAG_SKINNED: u32 = 128u;
const FLAG_ANCHORED: u32 = 4096u;
const FLAG_LIP_SYNC: u32 = 8192u;
const FLAG_DOUBLE_SIDED: u32 = 2048u;
// (gpu_cull.rs `pass`: the low bits of `CullFace::bits`)
const PASS_BITS: u32 = 7u;
const PASS_OPAQUE_2S: u32 = 2u;
const PASS_MASK_2S: u32 = 4u;
const SKELETON_ANCHOR: u32 = 208u;
const LIVE_MORPH_WEIGHTS: u32 = 256u;
const AVATAR_SOFT_DEFORM: u32 = 277u;
const AVATAR_SOFT_MARK: f32 = -3.0;
const AVATAR_HAIR_PHYSICS: u32 = 290u;
const AVATAR_HAIR_MARK: f32 = -4.0;
const PALETTE_STRIDE: u32 = 375u;
// vec4s of a draw record (types::DrawRecord) and where its parts start
const RECORD_VEC4S: u32 = 20u;
const RECORD_BASE_COLOR: u32 = 4u;
const RECORD_EMISSIVE: u32 = 5u;
const RECORD_UV_ST: u32 = 6u;
const RECORD_PARAMS: u32 = 7u;
const RECORD_TEX: u32 = 8u;
const RECORD_FLAGS: u32 = 9u;
// (`spec_uv`, `legacy` and `spec_color`)
const RECORD_SPEC_UV: u32 = 11u;
const RECORD_LEGACY: u32 = 12u;
const RECORD_SPEC_COLOR: u32 = 13u;
const RECORD_ANIM: u32 = 14u;
const RECORD_ANIM_XF: u32 = 15u;
const RECORD_HAIR: u32 = 19u;
// u32 words of an arena vertex and of a skin vertex (types.rs)
const VERTEX_WORDS: u32 = 6u;
const SKIN_WORDS: u32 = 3u;

struct SkinBind {
    inverse_bind: mat4x4<f32>,
    joint: vec4<u32>,
};

// gpu_cull::CullFace: a record's geometry in the arena, its first fields
// (`cull_face`)
struct CullFace {
    index_count: u32,
    first_index: u32,
    base_vertex: i32,
    object: u32,
    bits: u32,
};

// The faces are read as words, `CULL_FACE_WORDS` a face (rt_shadows.rs
// `source`: the Rust struct's size), so that fields added after these
// (the culling's own) leave the rays' reading right. A WGSL copy of the
// whole struct read the faces at the wrong stride once the culling's grew:
// each hit took another face's triangle, its normal and its texture
// coordinates, and the alpha-masked leaves cast shadows in shards.
fn cull_face(record: u32) -> CullFace {
    let at = record * CULL_FACE_WORDS;
    return CullFace(
        cull_faces[at],
        cull_faces[at + 1u],
        bitcast<i32>(cull_faces[at + 2u]),
        cull_faces[at + 3u],
        cull_faces[at + 4u],
    );
}

@group(1) @binding(0) var<storage, read> records: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> palettes: array<mat4x4<f32>>;
@group(1) @binding(2) var<storage, read> skin_binds: array<SkinBind>;
@group(1) @binding(3) var<storage, read> vertices: array<u32>;
@group(1) @binding(4) var<storage, read> skin: array<u32>;
@group(1) @binding(5) var<storage, read> indices: array<u32>;
@group(1) @binding(6) var<storage, read> cull_faces: array<u32>;
// The records of the posed top level's faces: an instance's custom index
// is where its skeleton's start, its geometries are its faces in order.
@group(1) @binding(7) var<storage, read> posed_records: array<u32>;
// The tables of the scene's merged cells (rt_shadows.rs `Cell`,
// `cell_table`; `hit_of` below): the small still faces of a cell share one
// level, in world space.
@group(1) @binding(8) var<storage, read> merged_records: array<u32>;
// The texture animations' clock, the shading's (renderer.rs `anim_now`
// zw, object.wgsl `tex_anim_st`'s `clock`): milliseconds, then the bits of
// their fraction (rt_shadows.rs `write_texture_clock`). Then, as floats'
// bits, how much further off its surface a ray starts where a skeleton's
// level is late (0 to 1), and from how far from the eye (m; rt_shadows.rs
// `ray_late`, rt_view.wgsl `ray_origin`).
@group(1) @binding(9) var<storage, read> tex_clock: vec4<u32>;
// The bit of the scene's custom index that says a merged cell.
const MERGED: u32 = 0x800000u;
// The instances' cull masks (rt_shadows.rs): the opaque
// and alpha-masked faces, which stop a ray, and the blended ones, which
// only the shadow rays meet, to colour what passes (`glass_tint`).
const SOLID: u32 = 1u;
const GLASS: u32 = 2u;
// (The blended faces an avatar wears: the rays to the sun and to the
// projectors, which stop at them: `strand_stops`.)
const STRANDS: u32 = 4u;

@group(2) @binding(0) var tex_pages: binding_array<texture_2d_array<f32>>;
@group(2) @binding(1) var tex_sampler: sampler;
struct TextureLocations {
    page_count: u32,
    values: array<u32>,
}
@group(2) @binding(2) var<storage, read> tex_loc: TextureLocations;

fn record_vec(record: u32, part: u32) -> vec4<u32> {
    return records[record * RECORD_VEC4S + part];
}

fn record_vecf(record: u32, part: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(record_vec(record, part));
}

fn record_model(record: u32) -> mat4x4<f32> {
    let base = record * RECORD_VEC4S;
    return mat4x4<f32>(
        bitcast<vec4<f32>>(records[base]),
        bitcast<vec4<f32>>(records[base + 1u]),
        bitcast<vec4<f32>>(records[base + 2u]),
        bitcast<vec4<f32>>(records[base + 3u]),
    );
}

fn index_at(i: u32) -> u32 {
    let word = indices[i >> 1u];
    return select(word & 0xffffu, word >> 16u, (i & 1u) == 1u);
}

fn vertex_pos(v: u32) -> vec3<f32> {
    let w = v * VERTEX_WORDS;
    return vec3<f32>(bitcast<f32>(vertices[w]), bitcast<f32>(vertices[w + 1u]), bitcast<f32>(vertices[w + 2u]));
}

fn vertex_normal(v: u32) -> vec3<f32> {
    return unpack4x8snorm(vertices[v * VERTEX_WORDS + 3u]).xyz;
}

fn vertex_uv(v: u32) -> vec2<f32> {
    let w = v * VERTEX_WORDS;
    return vec2<f32>(bitcast<f32>(vertices[w + 4u]), bitcast<f32>(vertices[w + 5u]));
}

fn joint_matrix(flags: vec4<u32>, j: u32) -> mat4x4<f32> {
    let b = skin_binds[flags.z + j];
    return palettes[flags.y + b.joint.x] * b.inverse_bind;
}

// Where the vertex shaders put vertex `v` of `record` (object.wgsl
// `placed_model`).
fn placed_matrix(record: u32, v: u32) -> mat4x4<f32> {
    let flags = record_vec(record, RECORD_FLAGS);
    if ((flags.x & FLAG_SKINNED) != 0u) {
        let s = v * SKIN_WORDS;
        let jw = skin[s];
        let joints = vec4<u32>(jw & 0xffu, (jw >> 8u) & 0xffu, (jw >> 16u) & 0xffu, jw >> 24u);
        let weights = vec4<f32>(
            f32(skin[s + 1u] & 0xffffu),
            f32(skin[s + 1u] >> 16u),
            f32(skin[s + 2u] & 0xffffu),
            f32(skin[s + 2u] >> 16u),
        ) / 65535.0;
        let ws = max(weights.x + weights.y + weights.z + weights.w, 1e-4);
        var sm = joint_matrix(flags, joints.x) * weights.x;
        if (weights.y > 0.0) { sm += joint_matrix(flags, joints.y) * weights.y; }
        if (weights.z > 0.0) { sm += joint_matrix(flags, joints.z) * weights.z; }
        if (weights.w > 0.0) { sm += joint_matrix(flags, joints.w) * weights.w; }
        sm = sm * (1.0 / ws);
        if ((flags.x & FLAG_ANCHORED) != 0u) {
            return palettes[flags.y + SKELETON_ANCHOR] * sm;
        }
        return record_model(record) * sm;
    }
    if ((flags.x & FLAG_ANCHORED) != 0u) {
        return palettes[flags.y] * record_model(record);
    }
    return record_model(record);
}

// How far its live morphs move vertex `v` of `record` before it is placed
// (object.wgsl `lip_delta`'s position: the system avatar's lip sync, body
// physics, facial expressions and hand poses, from the sparse bank of the
// palette buffer and the skeleton's weights). A part at rest costs one read.
fn palette_vector(i: u32) -> vec4<f32> { return palettes[i >> 2u][i & 3u]; }

fn live_weight(flags: vec4<u32>, k: u32) -> f32 {
    return palettes[flags.y + LIVE_MORPH_WEIGHTS + (k >> 4u)][(k >> 2u) & 3u][k & 3u];
}

fn live_delta(record: u32, v: u32) -> vec3<f32> {
    let flags = record_vec(record, RECORD_FLAGS);
    var delta = vec3<f32>(0.0);
    if ((flags.x & FLAG_LIP_SYNC) == 0u) {
        return delta;
    }
    let anim = record_vec(record, RECORD_ANIM);
    if (v >= anim.x && v - anim.x < anim.z && live_weight(flags, anim.w) != 0.0) {
        let head = palette_vector(anim.y + v - anim.x);
        let first = u32(head.x);
        // (a bound on the bank's own data: no part has more live morphs)
        let count = min(u32(head.y), 64u);
        for (var i = 0u; i < count; i++) {
            let entry = palette_vector(first + 2u * i);
            let w = live_weight(flags, u32(entry.w));
            if (w != 0.0) {
                delta += entry.xyz * w;
            }
        }
    }
    return delta;
}

// Whether the view draws a face of `record` from both sides: its pass, or
// its glTF material (rt_shadows.rs `sides_of`).
fn two_sided(record: u32) -> bool {
    let drawn = cull_face(record).bits & PASS_BITS;
    return drawn == PASS_OPAQUE_2S || drawn == PASS_MASK_2S || (record_vec(record, RECORD_FLAGS).x & FLAG_DOUBLE_SIDED) != 0u;
}

// Whether the face of `record` is fullbright: drawn in its own colour,
// whatever light falls on it.
fn is_fullbright(record: u32) -> bool {
    return (record_vec(record, RECORD_FLAGS).x & FLAG_FULLBRIGHT) != 0u;
}

fn rt_soft_ramp(u: f32, eps: f32) -> f32 {
    if (u <= -eps) { return 0.0; }
    if (u < eps) {
        let t = u + eps;
        return (t * t) / (4.0 * eps);
    }
    return u;
}

fn rt_soft_max(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return max(a, b) + h * h * k * 0.25;
}

fn rt_soft_rim(s: f32) -> f32 {
    if (s <= 0.0 || s >= 4.0) { return 0.0; }
    return s * s * exp(2.0 * (1.0 - s)) * (1.0 - smoothstep(2.6, 4.0, s));
}

fn rt_soft_dome(q: f32, inv_r: f32) -> f32 {
    if (inv_r <= 0.0 || q >= 1.0) { return 0.0; }
    return 1.0 - smoothstep(0.15, 1.0, q);
}

fn rt_trunk_joint_allowed(m3: mat4x4<f32>, j: u32) -> bool {
    if (j >= 208u) { return false; }
    let bucket = j / 24u;
    let lane = bucket & 3u;
    var v = m3[0];
    if (bucket >= 8u) {
        v = m3[2];
    } else if (bucket >= 4u) {
        v = m3[1];
    }
    let word_f = select(select(v.x, v.y, lane == 1u), select(v.z, v.w, lane == 3u), lane >= 2u);
    return ((u32(word_f) >> (j % 24u)) & 1u) != 0u;
}

// Trunk and proximal-thigh eligibility are separate. Only the cheek field
// may cross the pelvis/leg weight transition at the gluteal fold.
fn soft_skin_factors(bind_base: u32, mask: mat4x4<f32>, joints: vec4<u32>, weights: vec4<f32>) -> vec2<f32> {
    var eligible = vec2<f32>(0.0);
    let ws = max(dot(weights, vec4<f32>(1.0)), 1e-4);
    for (var i = 0u; i < 4u; i++) {
        if (weights[i] > 0.0) {
            let joint = skin_binds[bind_base + joints[i]].joint.x;
            let trunk = rt_trunk_joint_allowed(mask, joint);
            let hip = any(mask[3] == vec4<f32>(f32(joint)));
            eligible += weights[i] * vec2<f32>(select(0.0, 1.0, trunk), select(0.0, 1.0, trunk || hip));
        }
    }
    return smoothstep(vec2<f32>(0.35), vec2<f32>(0.85), eligible / ws);
}

// Pelvis-local lobes follow the posed hips, including in a seated pose.
// A smooth midline blend joins the two spring offsets without a mesh seam.
fn cheek_weights(frame: mat4x4<f32>, pos: vec3<f32>, skin: f32) -> vec2<f32> {
    let d = (pos - frame[2].xyz) / max(frame[0].w, 1e-4);
    let y = dot(d, frame[0].xyz);
    let z = dot(d, frame[1].xyz);
    let x = dot(d, cross(frame[0].xyz, frame[1].xyz));
    let lobe = vec3<f32>(1.55 * x, 1.26 * (sqrt(y*y + 0.025*0.025) - 0.34), 1.16 * z);
    let weight = skin * (1.0 - smoothstep(0.32, 1.0, length(lobe))) * (1.0 - smoothstep(0.24, 0.56, x));
    let left = smoothstep(-0.24, 0.24, y);
    return weight * vec2<f32>(left, 1.0 - left);
}

fn cheek_displacement(frame: mat4x4<f32>, lobes: vec2<f32>) -> vec3<f32> {
    let yz = frame[3].xy * lobes.x + frame[3].zw * lobes.y;
    return frame[0].xyz * yz.x + frame[1].xyz * yz.y;
}

// For a loaded broad surface, reduce variation in depth across the contact
// patch. Spread displaced tissue in the tangent plane with a rounded shoulder.
fn breast_press_offset(delta: vec3<f32>, normal: vec3<f32>, gap: f32, width: f32,
                       limit: f32, load: f32, rim: f32) -> vec3<f32> {
    let tangent = (delta - normal * dot(delta, normal)) / width;
    let edge = tangent * exp(0.5 * (1.0 - dot(tangent, tangent)));
    let band = exp(-pow(max(gap, 0.0) / 0.065, 2.0));
    let flatten = 0.70 * rt_soft_ramp(-gap, 0.016) + min(0.34 * load, 0.54 * limit) * band;
    let knee = 0.36 * limit;
    let lift = min(flatten, limit) + knee * tanh(max(flatten - limit, 0.0) / max(knee, 1e-5));
    let spread = min(0.60 * limit, 0.18 * load + 1.15 * rim) * band;
    return normal * lift + edge * spread;
}

fn avatar_soft_offset_rt(flags: vec4<u32>, joints: vec4<u32>, weights: vec4<f32>, skinned: vec3<f32>) -> vec3<f32> {
    let idx = flags.y + AVATAR_SOFT_DEFORM;
    let m0 = palettes[idx];
    if (m0[3][3] != AVATAR_SOFT_MARK) {
        return vec3<f32>(0.0);
    }
    let m3 = palettes[idx + 3u];
    let factors = soft_skin_factors(flags.z, m3, joints, weights);
    if (factors.y <= 1e-4) { return vec3<f32>(0.0); }
    let m1 = palettes[idx + 1u];
    let m2 = palettes[idx + 2u];
    // Measure contact gaps on the moving skin. A pressed patch should
    // follow the collider through the rebound.
    let chest = chest_motion_offset(palettes[idx + CHEST_MOTION_SLOT], m0, m1[0].xyz, m2, skinned, factors.x);
    let frame = palettes[idx + 10u];
    let follow = chest + lower_motion_offset(palettes[idx + LOWER_MOTION_SLOT], m0, m1, m2[1].xyz, frame, skinned, factors);
    if (m1[3].w == 0.0 && m1[3].y == 0.0) {
        return follow;
    }
    let p_skel = skinned + follow;
    let lobes = cheek_weights(frame, p_skel, factors.y) * m1[3].w;
    let motion = follow + cheek_displacement(frame, lobes);
    if (m1[3].y == 0.0) {
        return motion;
    }

    let w0 = rt_soft_dome(length(p_skel - m0[0].xyz) * m0[0].w, m0[0].w);
    let w1 = rt_soft_dome(length(p_skel - m0[1].xyz) * m0[1].w, m0[1].w);
    let w2 = rt_soft_dome(length(p_skel - m0[2].xyz) * m0[2].w, m0[2].w);
    let w3 = rt_soft_dome(length(p_skel - m0[3].xyz) * m1[3].x, m1[3].x);

    let g_chest = smoothstep(SOFT_CHEST_START, SOFT_CHEST_START + 0.080, dot(p_skel - m1[0].xyz, m2[0].xyz));
    let g_torso = smoothstep(SOFT_TORSO_START, SOFT_TORSO_START + 0.080, dot(p_skel - m1[1].xyz, m2[1].xyz));
    let g_butt = smoothstep(m2[2].w, m2[2].w + 0.090, dot(p_skel - m1[2].xyz, m2[2].xyz));

    let part_gain = vec4<f32>(1.0) - m3[2].yyzw;
    var comp = vec4<f32>(w0 * g_chest, w1 * g_chest, w2 * g_torso, w3 * g_butt) * (m1[3].z * factors.x) * part_gain;
    comp.w = max(comp.w, (lobes.x + lobes.y) * m1[3].z * part_gain.w * select(0.0, 1.0, m1[3].x > 0.0));

    if (max(max(comp.x, comp.y), max(comp.z, comp.w)) <= 1e-4) {
        return motion;
    }
    let max_d_region = max(
        max(comp.x * m1[0].w, comp.y * m1[0].w),
        max(comp.z * m1[1].w, comp.w * m1[2].w),
    );
    let count = min(u32(m1[3].y), 6u);
    var total = vec3<f32>(0.0);
    var support = 0.0;
    var firm_room = 0.0;
    for (var k = 0u; k < count; k++) {
        let mc = palettes[idx + 4u + k];
        let masked = clamp(comp * mc[2], vec4<f32>(0.0), vec4<f32>(1.0));
        let om = vec4<f32>(1.0) - masked;
        let c = 1.0 - om.x * om.y * om.z * om.w;
        if (c <= 1e-4) { continue; }
        let bulge_amp = mc[3].x;
        let inv_rim = min(mc[3].y, 24.0);
        let eps = 0.018;
        let mass = max(dot(masked, vec4<f32>(1.0)), 1e-6);
        let slider = dot(masked, m2[3]) / mass;
        let surface_gain = 0.42 * slider / (0.65 + 0.45 * slider);
        let load = mc[3].w * slider;
        let limit = dot(masked, vec4<f32>(m1[0].w, m1[0].w, m1[1].w, m1[2].w)) / mass;
        let body_out = normalize(
            (m2[0].xyz * (masked.x + masked.y) + m2[1].xyz * masked.z + m2[2].xyz * masked.w) / mass
            + vec3<f32>(1e-6, 0.0, 0.0)
        );
        var raw_offset = vec3<f32>(0.0);
        var w_k = 0.0;
        var surface_n = vec3<f32>(0.0);
        var surface_gap = 0.0;
        var firm = mc[3].z * min(slider, 1.0);
        if (mc[1].w < 1.5) {
            let p0 = mc[0].xyz;
            let patch_r = mc[0].w;
            let n_c = mc[1].xyz;
            let rel = p_skel - p0;
            let z_n = dot(rel, n_c);
            let depth_w = smoothstep(-0.26, -0.13, z_n);
            let tan_v = rel - n_c * z_n;
            let r_tan2 = dot(tan_v, tan_v);
            let r_tan = sqrt(r_tan2);
            let r_over = max(r_tan - patch_r, 0.0);
            let patch_w = exp(-(r_over * r_over) / (0.068 * 0.068));
            if (patch_w <= 1e-3) { continue; }
            let gap = max(z_n, 0.0) / 0.072;
            let carried = load * exp(-gap * gap);
            let direct = surface_gain * min(rt_soft_ramp(-z_n, max(eps, 0.032)), 0.055);
            let pressure = rt_soft_max(carried, direct, 0.010) * depth_w * patch_w;
            let pen = limit * tanh(pressure / max(limit, 1e-5));
            let t_smooth = tan_v * inverseSqrt(r_tan2 + 0.038 * 0.038);
            let push_p = normalize(n_c * 0.78 - body_out * 0.28);
            let spread = 0.09 * pen;
            var rim = vec3<f32>(0.0);
            if (z_n > 0.0 && bulge_amp > 0.0) {
                let env = rt_soft_rim(z_n * inv_rim) * patch_w;
                rim = (t_smooth * 0.55 + body_out * 0.25) * (bulge_amp * env);
            }
            w_k = c * patch_w * smoothstep(-0.28, -0.15, z_n) * (1.0 - smoothstep(0.030, 0.18, z_n));
            raw_offset = push_p * pen + t_smooth * spread + rim;
            if (masked.x + masked.y > 0.0) {
                raw_offset -= n_c * min(dot(raw_offset, n_c), 0.0);
            }
            surface_n = n_c;
            surface_gap = z_n;
        } else {
            let seg_a = mc[0].xyz;
            let r_col = mc[0].w;
            let breast_sphere = mc[1].w == 3.0;
            let seg_b = select(mc[1].xyz, seg_a, breast_sphere);
            let ab = seg_b - seg_a;
            let ab_len2 = dot(ab, ab);
            let t_seg = select(0.0, clamp(dot(p_skel - seg_a, ab) / max(ab_len2, 1e-8), 0.0, 1.0), ab_len2 > 1e-8);
            let c_pt = seg_a + ab * t_seg;
            let diff = p_skel - c_pt;
            let dist = length(diff);
            let signed_d = dist - r_col;

            // A grazing external sphere loads the tissue along its contact normal.
            // The ordinary anterior contact and limb dimple retain their axes.
            var out_axis = body_out;
            if (breast_sphere) {
                let surface_out = -mc[1].xyz;
                out_axis = normalize(mix(surface_out, body_out, smoothstep(0.10, 0.85, dot(surface_out, body_out))));
            }
            let z_b = dot(diff, out_axis);
            let tan_v = diff - out_axis * z_b;
            let r_tan2 = dot(tan_v, tan_v);

            let fine = 1.0 - smoothstep(0.010, 0.032, r_col);
            let core_r = clamp(0.45 * r_col + 0.024, 0.026, 0.055);
            let t_smooth = tan_v * inverseSqrt(r_tan2 + core_r * core_r);
            let broad_dir = normalize(-out_axis * 0.82 + t_smooth * 0.42);
            let fine_dir = normalize(-out_axis + t_smooth * 0.15);
            let push_dir = normalize(mix(broad_dir, fine_dir, fine));

            let broad_eps = max(eps, 0.032);
            let depth_w_broad = smoothstep(-0.28, -0.16, signed_d);
            let gap_broad = max(signed_d, 0.0) / 0.072;
            let carried_broad = load * exp(-gap_broad * gap_broad);
            let direct_broad = surface_gain * min(rt_soft_ramp(-signed_d, broad_eps), 0.055);
            let press_broad = rt_soft_max(carried_broad, direct_broad, 0.010) * depth_w_broad;

            let dimple_sigma = clamp(1.80 * r_col + 0.016, 0.028, 0.050);
            let bell_r = exp(-r_tan2 / (dimple_sigma * dimple_sigma));
            let z_pen = rt_soft_ramp(z_b + r_col, 0.028);
            let z_gate_fine = smoothstep(-r_col - 0.065, -r_col - 0.005, z_b)
                * (1.0 - smoothstep(0.028, 0.095, z_b));
            let fine_gain = 0.36 * slider / (0.65 + 0.45 * slider);
            let press_fine = min(rt_soft_max(load * 0.92, fine_gain * z_pen, 0.008), 0.022)
                * bell_r * z_gate_fine;

            let pressure = mix(press_broad, press_fine, fine);
            let fine_cap = clamp(0.80 * r_col + 0.008, 0.014, 0.035);
            let local_limit = mix(limit, min(limit, fine_cap), fine);
            let pen = local_limit * tanh(pressure / max(local_limit, 1e-5));

            var rim = vec3<f32>(0.0);
            let r_over_col = max(sqrt(r_tan2) - r_col, 0.0);
            let rim_dist = mix(signed_d, r_over_col, fine);
            if (rim_dist > 0.0 && bulge_amp > 0.0) {
                let z_rim_gate = mix(1.0, 1.0 - smoothstep(0.028, 0.085, abs(z_b)), fine);
                let env = rt_soft_rim(rim_dist * min(inv_rim, 18.0)) * z_rim_gate;
                let rim_dir = normalize(0.70 * out_axis + 0.45 * t_smooth);
                rim = rim_dir * (bulge_amp * env);
            }
            let cov_hi = clamp(3.2 * r_col + 0.065, 0.085, 0.18);
            let cov_lo = 0.20 * cov_hi;
            let cov_d = mix(signed_d, r_over_col, fine);
            w_k = c * smoothstep(-0.28, -0.16, signed_d) * (1.0 - smoothstep(cov_lo, cov_hi, cov_d));
            raw_offset = push_dir * pen + rim;
            if (breast_sphere) {
                let radial = diff / max(dist, 1e-5);
                raw_offset -= radial * min(dot(raw_offset, radial), 0.0) * smoothstep(0.30 * r_col, 0.75 * r_col, dist);
            }
            if (firm > 0.0) {
                surface_n = diff / max(dist, 1e-5);
                surface_gap = signed_d;
                // At the center of a sphere its radial direction is undefined.
                firm *= smoothstep(0.25 * r_col, 0.75 * r_col, dist);
            }
        }
        if (firm > 0.0) {
            let breast = select(m0[1], m0[0], mc[2].x > mc[2].y);
            let width = clamp(0.42 / max(breast.w, 1e-4), 0.055, 0.10);
            let cushion = breast_press_offset(p_skel - breast.xyz, surface_n, surface_gap, width, limit, load, bulge_amp);
            raw_offset = mix(raw_offset, cushion, firm);
            firm_room = max(firm_room, 0.36 * limit * firm * w_k);
        }
        total += raw_offset * w_k;
        support += w_k;
    }
    total /= rt_soft_max(support, 1.0, 0.25);
    let len = length(total);
    if (len <= 1e-6 || max_d_region <= 1e-6) {
        return motion;
    }
    return motion + total * min(1.0, (max_d_region + firm_room) / len);
}

fn placed_world_pos(record: u32, v: u32) -> vec4<f32> {
    let flags = record_vec(record, RECORD_FLAGS);
    let ident = record_vec(record, RECORD_HAIR);
    let p = attached_world_pos(record, v, flags, ident);
    return p;
}

fn attached_world_pos(record: u32, v: u32, flags: vec4<u32>, ident: vec4<u32>) -> vec4<f32> {
    let vp = vec4<f32>(vertex_pos(v) + live_delta(record, v), 1.0);
    if (ident.w != 1u && (flags.x & (FLAG_SKINNED | FLAG_ANCHORED)) == (FLAG_SKINNED | FLAG_ANCHORED)
        && palettes[flags.y + AVATAR_SOFT_DEFORM][3][3] == AVATAR_SOFT_MARK) {
        let s = v * SKIN_WORDS;
        let jw = skin[s];
        let joints = vec4<u32>(jw & 0xffu, (jw >> 8u) & 0xffu, (jw >> 16u) & 0xffu, jw >> 24u);
        let weights = vec4<f32>(
            f32(skin[s + 1u] & 0xffffu),
            f32(skin[s + 1u] >> 16u),
            f32(skin[s + 2u] & 0xffffu),
            f32(skin[s + 2u] >> 16u),
        ) / 65535.0;
        let ws = max(weights.x + weights.y + weights.z + weights.w, 1e-4);
        var sm = joint_matrix(flags, joints.x) * weights.x;
        if (weights.y > 0.0) { sm += joint_matrix(flags, joints.y) * weights.y; }
        if (weights.z > 0.0) { sm += joint_matrix(flags, joints.z) * weights.z; }
        if (weights.w > 0.0) { sm += joint_matrix(flags, joints.w) * weights.w; }
        sm = sm * (1.0 / ws);
        let p_skel = sm * vp;
        let d_skel = avatar_soft_offset_rt(flags, joints, weights, p_skel.xyz);
        return palettes[flags.y + SKELETON_ANCHOR] * (p_skel + vec4<f32>(d_skel * p_skel.w, 0.0));
    }
    return placed_matrix(record, v) * vp;
}

// The surface under a hit.
struct Surface {
    record: u32,
    // world normal, facing the ray's origin
    normal: vec3<f32>,
    uv: vec2<f32>,
    // the ray met it from behind: its normal was turned to face the origin
    back: bool,
};

// A normal `n` of a mesh as its matrix `m` places it: by the matrix's
// cofactors, as the view's vertices take theirs (object.wgsl `cofactor`).
// The matrix itself leans the normal of a face scaled unevenly along its
// longer sides: a hit on a flattened dome or a stretched mesh was shaded,
// and sorted front from back, by a normal the picture does not have.
fn placed_normal(m: mat4x4<f32>, n: vec3<f32>) -> vec3<f32> {
    let a = m[0].xyz;
    let b = m[1].xyz;
    let c = m[2].xyz;
    return cross(b, c) * n.x + cross(c, a) * n.y + cross(a, b) * n.z;
}

// The surface of triangle `primitive` of `record` at `bary` (the hit's
// barycentrics, of its second and third vertices), seen along `dir`.
fn surface_at(record: u32, primitive: u32, bary: vec2<f32>, dir: vec3<f32>) -> Surface {
    let face = cull_face(record);
    let first = face.first_index + primitive * 3u;
    let base = u32(max(face.base_vertex, 0));
    let v0 = base + index_at(first);
    let v1 = base + index_at(first + 1u);
    let v2 = base + index_at(first + 2u);
    let w = vec3<f32>(1.0 - bary.x - bary.y, bary.x, bary.y);
    let m = placed_matrix(record, v0);
    let local_n = vertex_normal(v0) * w.x + vertex_normal(v1) * w.y + vertex_normal(v2) * w.z;
    // (`AURORA_RT_AB`'s `normal` taken out: by the matrix, as before; the
    // third low bit of the clock's last word, rt_shadows.rs `encode`)
    let world_n = select(placed_normal(m, local_n), (m * vec4<f32>(local_n, 0.0)).xyz, (tex_clock.w & 4u) != 0u);
    // (the cofactors of a small mesh are small: no constant stands in for
    // a normal of no length)
    let length2 = dot(world_n, world_n);
    var n = select(vec3<f32>(0.0, 0.0, 1.0), world_n * inverseSqrt(length2), length2 > 0.0);
    var s: Surface;
    s.back = dot(n, dir) > 0.0;
    if (s.back) {
        n = -n;
    }
    s.record = record;
    s.normal = n;
    s.uv = uv_of(record, v0, v1, v2, w);
    return s;
}

// The texture coordinates at barycentric weights `w` of a triangle of
// `record`: `surface_at`'s, and `uv_at`'s for the alpha test, the same
// expression for both so that the alpha test decides as the shading reads.
// A planar-mapped face takes them from its position (object.wgsl
// `face_st`; a HUD's zoom aside, no HUD is traced).
fn uv_of(record: u32, v0: u32, v1: u32, v2: u32, w: vec3<f32>) -> vec2<f32> {
    if ((record_vec(record, RECORD_FLAGS).x & FLAG_PLANAR) != 0u) {
        let local_p = vertex_pos(v0) * w.x + vertex_pos(v1) * w.y + vertex_pos(v2) * w.z;
        let local_n = vertex_normal(v0) * w.x + vertex_normal(v1) * w.y + vertex_normal(v2) * w.z;
        return planar_st(local_p, local_n, record_model(record));
    }
    return vertex_uv(v0) * w.x + vertex_uv(v1) * w.y + vertex_uv(v2) * w.z;
}

// `surface_at`'s texture coordinates alone: the alpha test of a candidate
// hit (`stops`) needs no normal, and every traced ray near the avatars
// tests many (their hair, their clothes' cut-outs).
fn uv_at(record: u32, primitive: u32, bary: vec2<f32>) -> vec2<f32> {
    let face = cull_face(record);
    let first = face.first_index + primitive * 3u;
    let base = u32(max(face.base_vertex, 0));
    let w = vec3<f32>(1.0 - bary.x - bary.y, bary.x, bary.y);
    return uv_of(record, base + index_at(first), base + index_at(first + 1u), base + index_at(first + 2u), w);
}

// The words before the records of each instance of the posed top level
// (rt_shadows.rs `MOTION_WORDS`): three rows that give, from a point of it
// now (x, y, z, 1), how far that point came since last frame as its level
// was placed (m), then how far its pose moves its points a frame, lately
// (m: a skeleton built again, rt_shadows.rs `Skeleton::pace`), then the
// body it is part of (`caster_body`).
const MOTION_WORDS: u32 = 14u;

// How far the point `at` of the posed top level's instance `custom` moved
// since last frame (m): 0 for one that stands (a pose that holds, a face
// that waits among the moving ones for the next still set). What its
// shadow does on a surface that stands still: a traced pass keeps the
// history of such a shadow for as long as it takes to cross its own
// softness (rt_sun_ray.wgsl `shadow_haste`).
fn caster_shift(custom: u32, at: vec3<f32>) -> f32 {
    let base = custom - MOTION_WORDS;
    let p = vec4<f32>(at, 1.0);
    let came = vec3<f32>(dot(motion_row(base), p), dot(motion_row(base + 4u), p), dot(motion_row(base + 8u), p));
    return length(came) + bitcast<f32>(posed_records[base + 12u]);
}

// The body the posed top level's instance `custom` is part of
// (rt_shadows.rs `body_of`): an avatar's or an animated object's skeleton,
// one with a rigged face traced, with all it wears, rigged or not; or an
// object that moves, alone. 0 for a placed face, part of none.
fn caster_body(custom: u32) -> u32 {
    return posed_records[custom - 1u];
}

fn motion_row(w: u32) -> vec4<f32> {
    return vec4<f32>(
        bitcast<f32>(posed_records[w]),
        bitcast<f32>(posed_records[w + 1u]),
        bitcast<f32>(posed_records[w + 2u]),
        bitcast<f32>(posed_records[w + 3u]),
    );
}

// The face of a hit, and the hit's triangle in that face.
struct Hit {
    record: u32,
    primitive: u32,
};

// The face of triangle `primitive` of an instance's geometry `geometry`. A
// placed face's instance carries its record. A posed skeleton's carries
// where its faces' records start (after its motion, `MOTION_WORDS`), its
// geometries being its faces in order.
// A merged cell's carries where its table starts in `merged_records`: the
// number of its opaque faces and of its alpha-masked ones, then for each
// face, in that order, its first triangle in its geometry and its record
// (rt_shadows.rs `cell_table`). The cell's geometries are its opaque faces
// together, then its masked ones (one alone when it has one kind): the
// face is the last that starts at or before the triangle. A cell part has
// 4,096 faces at most (`PART_FACES`): twelve steps. The masked geometry's
// triangles are the ones the rays test one by one (never committed by the
// traversal), so the table ends with the face of each of them, among the
// masked ones, two a word: one read instead of the steps.
fn hit_of(posed: bool, custom: u32, geometry: u32, primitive: u32) -> Hit {
    if (posed) {
        return Hit(posed_records[custom + geometry], primitive);
    }
    if ((custom & MERGED) == 0u) {
        return Hit(custom, primitive);
    }
    let head = custom & (MERGED - 1u);
    let opaque = merged_records[head];
    let masked = geometry == 1u || opaque == 0u;
    let base = head + 2u + select(0u, 2u * opaque, masked);
    if (masked) {
        let triangles = base + 2u * merged_records[head + 1u];
        let face = (merged_records[triangles + primitive / 2u] >> (16u * (primitive & 1u))) & 0xFFFFu;
        let at = base + 2u * face;
        return Hit(merged_records[at + 1u], primitive - merged_records[at]);
    }
    var lo = 0u;
    var hi = opaque;
    for (var step = 0u; step < 16u && hi > lo + 1u; step++) {
        let mid = (lo + hi) / 2u;
        if (merged_records[base + 2u * mid] <= primitive) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let at = base + 2u * lo;
    return Hit(merged_records[at + 1u], primitive - merged_records[at]);
}

fn texture_page_index(loc: u32) -> u32 {
    let page = loc >> 16u;
    let last_bound_page = max(tex_loc.page_count, 1u) - 1u;
    return select(page, 0u, page > last_bound_page);
}

fn sample_tex_level(idx: u32, uv: vec2<f32>, lod: f32) -> vec4<f32> {
    let loc = tex_loc.values[idx];
    return textureSampleLevel(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, lod);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// A PBR map's coordinates (object.wgsl `pbr_uv`): `so` its scale and
// offset, `rot` its rotation.
fn pbr_uv(uv: vec2<f32>, so: vec4<f32>, rot: f32) -> vec2<f32> {
    let c = cos(rot);
    let sn = sin(rot);
    let v = vec2<f32>(uv.x, 1.0 - uv.y) * so.xy;
    return vec2<f32>(c * v.x + sn * v.y, -sn * v.x + c * v.y) + so.zw;
}

// Scene::rebuild_faces marks a glTF object drawn with just its base
// colour by a negative legacy.w. Keep FLAG_PBR for its texture transform,
// linear tint and shadow alpha, but light it as a plain diffuse surface.
// Terrain sets the same marker on the parent record.
fn hit_uses_pbr(record: u32, flags: u32) -> bool {
    return (flags & FLAG_PBR) != 0u && record_vecf(record, RECORD_LEGACY).w >= 0.0;
}

// A PBR face's packed map at `uv`, as object.wgsl `eval_material_base`
// reads it: x its red (the occlusion), y and z its green and blue times the
// material's factors (the roughness and the metal). A material that keeps
// its roughness and its metal in the map has factors of 1: by them alone it
// is a rough metal whatever the map says. A face without the map reads the
// white texture. The terrain's record keeps its layers where a face keeps
// its maps: its factors alone.
fn pbr_packed(record: u32, uv: vec2<f32>, lod: f32) -> vec3<f32> {
    let factors = record_vecf(record, RECORD_PARAMS);
    var map = vec3<f32>(1.0);
    if ((record_vec(record, RECORD_FLAGS).x & FLAG_TERRAIN) == 0u) {
        let at = pbr_uv(uv, record_vecf(record, RECORD_SPEC_UV), record_vecf(record, RECORD_LEGACY).y);
        map = sample_tex_level(record_vec(record, RECORD_TEX).z, at, lod).rgb;
    }
    return vec3<f32>(map.r, clamp(factors.z * map.g, 0.03, 1.0), clamp(factors.y * map.b, 0.0, 1.0));
}

// What a legacy material mirrors, by its factors without its maps
// (object.wgsl `legacy_light`'s glossy environment and its environment,
// applyGlossEnv and applyLegacyEnv): xyz the share of what it mirrors that
// it sends back, w what its environment leaves of its own lit colour `lit`,
// which it dims as it covers it. `grazing`: 1 less the cosine between its
// normal and where it is seen from. A face with neither mirrors nothing, as
// it is drawn.
fn legacy_mirror(record: u32, grazing: f32, lit: vec3<f32>) -> vec4<f32> {
    let legacy = record_vecf(record, RECORD_LEGACY);
    let env = clamp(legacy.w, 0.0, 1.0);
    var mirror = vec3<f32>(0.0);
    if (legacy.z > 0.0) {
        let f = clamp(grazing, 0.3, 1.0);
        mirror = record_vecf(record, RECORD_SPEC_COLOR).rgb * (0.25 * f * f * legacy.z) * (vec3<f32>(1.0) - lit);
    }
    if (env > 0.0) {
        let f = min(grazing * grazing + env, 1.0);
        mirror = mirror * (1.0 - env) + vec3<f32>(env * env * f * 0.5);
    }
    return vec4<f32>(mirror, 1.0 - env);
}

// The diffuse map's coordinates (object.wgsl `diffuse_uv`: the texture
// animation at the shading's time, then `te_uv`, `ll_uv` / `pbr_uv`), from
// the face's own (`surface_at`: planar mapping is in them).
fn diffuse_uv(record: u32, uv: vec2<f32>) -> vec2<f32> {
    let so = record_vecf(record, RECORD_UV_ST);
    let rot = record_vecf(record, RECORD_PARAMS).x;
    let flags = record_vec(record, RECORD_FLAGS).x;
    var st = uv;
    if ((flags & FLAG_TEX_ANIM) != 0u) {
        // (an animated legacy face's animation holds its texture entry's
        // transform)
        let a = tex_anim_st(uv, anim_record(record), tex_clock.xy);
        if ((flags & FLAG_PBR) == 0u) {
            return vec2<f32>(a.x, 1.0 - a.y);
        }
        st = a;
    }
    let c = cos(rot);
    let sn = sin(rot);
    if ((flags & FLAG_PBR) != 0u) {
        return pbr_uv(st, so, rot);
    }
    var s = st.x - 0.5;
    var t = st.y - 0.5;
    let tmp = s;
    s = s * c + t * sn;
    t = -tmp * sn + t * c;
    return vec2<f32>(s * so.x + so.z + 0.5, 1.0 - (t * so.y + so.w + 0.5));
}

// The texture animation and the planar mapping of a face, as the shading
// draws them: object.wgsl's functions, taken here as they are
// (rt_shadows.rs `rt_texture_coordinates_are_the_shadings`), on the parts
// of a draw record they read, under the shading's name. The rays read a
// face's texture where the eye sees it: the sea's animated foam cast the
// shadow of its unmoved texture, where no foam was shown (2026-11-22, grid
// report of beta7).
struct DrawRecord {
    flags: vec4<u32>,
    anim: vec4<u32>,
    anim_xf: vec4<f32>,
};

fn anim_record(record: u32) -> DrawRecord {
    return DrawRecord(record_vec(record, RECORD_FLAGS), record_vec(record, RECORD_ANIM), record_vecf(record, RECORD_ANIM_XF));
}

fn planar_st(pos: vec3<f32>, normal: vec3<f32>, model: mat4x4<f32>) -> vec2<f32> {
    let n = normalize(normal);
    var b = vec3<f32>(1.0, 0.0, 0.0);
    if (abs(n.x) >= 0.5) {
        b = vec3<f32>(0.0, select(1.0, -1.0, n.x < 0.0), 0.0);
    } else if (n.y > 0.0) {
        b = vec3<f32>(-1.0, 0.0, 0.0);
    }
    let t = cross(b, n);
    let scale = vec3<f32>(length(model[0].xyz), length(model[1].xyz), length(model[2].xyz));
    let p = pos * scale;
    return vec2<f32>(1.0 + (dot(b, p) * 2.0 - 0.5), -(dot(t, p) * 2.0 - 0.5));
}

fn ll_xform(st: vec2<f32>, sto: vec4<f32>, rot: f32) -> vec2<f32> {
    var s = st.x - 0.5;
    var t = st.y - 0.5;
    let ca = cos(rot);
    let sa = sin(rot);
    let tmp = s;
    s = s * ca + t * sa;
    t = -tmp * sa + t * ca;
    s = s * sto.x + sto.z + 0.5;
    t = t * sto.y + sto.w + 0.5;
    return vec2<f32>(s, t);
}

const TA_LOOP: u32 = 2u;
const TA_REVERSE: u32 = 4u;
const TA_PING_PONG: u32 = 8u;
const TA_SMOOTH: u32 = 16u;
const TA_ROTATE: u32 = 32u;
const TA_SCALE: u32 = 64u;

struct TexAnimDef {
    mode: u32,
    size_x: f32,
    size_y: f32,
    start: f32,
    rate: f32,
    num: f32,
    full: f32,
};

fn tex_anim_def(rec: DrawRecord) -> TexAnimDef {
    var d: TexAnimDef;
    let packed = rec.flags.w;
    d.mode = packed & 0xffu;
    d.size_x = f32((packed >> 8u) & 0xffu);
    d.size_y = f32((packed >> 16u) & 0xffu);
    d.start = bitcast<f32>(rec.anim.y);
    let length = bitcast<f32>(rec.anim.z);
    d.rate = bitcast<f32>(rec.anim.w);
    d.num = select(max(d.size_x * d.size_y, 1.0), length, length != 0.0);
    d.full = d.num;
    if ((d.mode & TA_PING_PONG) != 0u) {
        if ((d.mode & TA_SMOOTH) != 0u) {
            d.full = 2.0 * d.num;
        } else if ((d.mode & TA_LOOP) != 0u) {
            d.full = max(2.0 * d.num - 2.0, 1.0);
        } else {
            d.full = max(2.0 * d.num - 1.0, 1.0);
        }
    }
    return d;
}

// LOOP wraps (C fmod), one-shot stops on the last frame.
fn tex_anim_wrap(d: TexAnimDef, raw: f32) -> f32 {
    if ((d.mode & TA_LOOP) != 0u) {
        return raw % d.full;
    }
    return min(d.full - 1.0, raw);
}

// Wrapped frame counter at the current time (tex_anim.rs clock_counter): a
// looping animation wraps the whole seconds before adding the sub-second
// part, so the motion stays smooth after hours.
fn tex_anim_counter(d: TexAnimDef, rec: DrawRecord, clock: vec2<u32>) -> f32 {
    if (d.rate == 0.0) {
        return tex_anim_wrap(d, bitcast<f32>(rec.anim.x));
    }
    let e_ms = bitcast<i32>(clock.x - rec.anim.x);
    let frac = bitcast<f32>(clock.y);
    if (e_ms >= 0) {
        let whole = f32(e_ms / 1000);
        let part = (f32(e_ms % 1000) + frac) * 0.001;
        if ((d.mode & TA_LOOP) != 0u) {
            let full = abs(d.full);
            let a = abs(d.rate);
            let m = ((a * whole) % full + a * part) % full;
            return select(m, -m, d.rate < 0.0);
        }
        return tex_anim_wrap(d, d.rate * whole + d.rate * part);
    }
    return tex_anim_wrap(d, d.rate * (f32(e_ms) + frac) * 0.001);
}

// Animated GL texture coordinates of a face (`st` before any transform).
fn tex_anim_st(st: vec2<f32>, rec: DrawRecord, clock: vec2<u32>) -> vec2<f32> {
    let d = tex_anim_def(rec);
    let smooth_mode = (d.mode & TA_SMOOTH) != 0u;
    var fc = tex_anim_counter(d, rec, clock);
    if (!smooth_mode) {
        fc = floor(fc + 0.01);
        fc = min(d.full - 1.0, fc);
    }
    if ((d.mode & TA_PING_PONG) != 0u && fc >= d.num) {
        fc = select((d.num - 1.99) - (fc - d.num), d.num - (fc - d.num), smooth_mode);
    }
    if ((d.mode & TA_REVERSE) != 0u) {
        fc = select((d.num - 0.99) - fc, d.num - fc, smooth_mode);
    }
    fc += d.start;
    if (!smooth_mode) {
        fc = floor(fc + 0.5);
    }
    let c = rec.anim_xf;
    var sto: vec4<f32>;
    var rot: f32;
    if ((d.mode & TA_ROTATE) != 0u) {
        rot = fc;
        sto = c;
    } else if ((d.mode & TA_SCALE) != 0u) {
        rot = c.z;
        sto = vec4<f32>(fc, fc, c.x, c.y);
    } else {
        rot = c.x;
        if (d.size_x > 0.0 && d.size_y > 0.0) {
            // c.yz = 1 / grid size
            let x_frame = fc % d.size_x;
            let y_frame = trunc(fc / d.size_x);
            sto = vec4<f32>(c.y, c.z, (-0.5 + 0.5 * c.y) + x_frame * c.y, (0.5 - 0.5 * c.z) - y_frame * c.z);
        } else {
            // no grid: offset only, the texture entry's repeats (c.yz)
            sto = vec4<f32>(c.y, c.z, fc, 0.0);
        }
    }
    return ll_xform(st, sto, rot);
}

// A mip past any texture's last: its 1×1, the texture's mean colour.
const MEAN_LOD: f32 = 16.0;

// The four layers' shares of a terrain at the composition `c` (0 to 3),
// as env.wgsl `terrain_weights` mixes them: mix(mix(d3, d2, R(c - 2)),
// mix(d1, d0, R(c)), R(c - 1)), its ramp R (the Legacy Viewer's
// alpha_gradient.tga, eased at both ends) taken as a straight line, which
// stays within 0.05 of it. The PBR terrain's ramp shifts by a noise along
// the ground, a ray's hit takes its mean.
fn terrain_shares(c: f32) -> vec4<f32> {
    let x = clamp(c, 0.0, 3.0);
    let a1 = clamp(1.0 - x, 0.0, 1.0);
    let a2 = clamp(3.0 - x, 0.0, 1.0);
    let af = clamp(2.0 - x, 0.0, 1.0);
    return vec4<f32>(af * a1, af * (1.0 - a1), (1.0 - af) * a2, (1.0 - af) * (1.0 - a2));
}

// The linear base colour of a terrain `record` where its composition is
// `c` (its vertices' first texture coordinate, world/terrain.rs
// `build_chunk`), for a ray's hit: the four layers' textures (the PBR
// terrain's base colour maps) taken at their mean colour, mixed by their
// shares, as env.wgsl `terrain_color` and `terrain_material` mix them on
// screen. The detail of the textures is left: the indirect light and the
// reflections it serves take a ground's colour over metres, and the hit
// has no place on the region for them. A paint map's shares are its mean
// too.
fn terrain_hit_color(record: u32, c: f32, pbr: bool) -> vec3<f32> {
    let layers = record_vec(record, RECORD_TEX);
    var w = terrain_shares(c);
    if (!pbr) {
        if (layers.x == 0u && layers.y == 0u) {
            // no detail textures: env.wgsl `terrain_color`'s flat palette
            let flat = vec3<f32>(0.62, 0.55, 0.40) * w.x + vec3<f32>(0.20, 0.32, 0.14) * w.y
                + vec3<f32>(0.30, 0.25, 0.18) * w.z + vec3<f32>(0.42, 0.42, 0.44) * w.w;
            return srgb_to_linear(flat) * 1.6;
        }
        let mixed = sample_tex_level(layers.x, vec2<f32>(0.5), MEAN_LOD).rgb * w.x
            + sample_tex_level(layers.y, vec2<f32>(0.5), MEAN_LOD).rgb * w.y
            + sample_tex_level(layers.z, vec2<f32>(0.5), MEAN_LOD).rgb * w.z
            + sample_tex_level(layers.w, vec2<f32>(0.5), MEAN_LOD).rgb * w.w;
        return srgb_to_linear(mixed);
    }
    let paint = record_vec(record, RECORD_FLAGS).z;
    if (paint != 0u) {
        // env.wgsl `terrain_mix_weights`: slots 2 to 4 in linear RGB, the
        // first the remainder
        var other = max(sample_tex_level(paint, vec2<f32>(0.5), MEAN_LOD).rgb, vec3<f32>(0.0));
        other /= max(1.0, dot(other, vec3<f32>(1.0)));
        w = vec4<f32>(max(0.0, 1.0 - dot(other, vec3<f32>(1.0))), other);
    } else {
        // (the material cutoff of `terrain_mix_weights`)
        w = max(w - vec4<f32>(0.1), vec4<f32>(0.0));
        w /= max(dot(w, vec4<f32>(1.0)), 1e-6);
    }
    var color = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        if (w[i] <= 0.0) {
            continue;
        }
        // a layer is a material's record (terrain_surface.rs `layer_record`)
        let layer = layers[i];
        let tex = sample_tex_level(record_vec(layer, RECORD_TEX).x, vec2<f32>(0.5), MEAN_LOD).rgb;
        color += srgb_to_linear(tex) * record_vecf(layer, RECORD_BASE_COLOR).rgb * w[i];
    }
    return color;
}

// The linear base colour and alpha of `record` at `uv`, from its texture's
// mip `lod` (object.wgsl `eval_material_base`); a terrain's, by
// `terrain_hit_color`, is opaque (its masked layers are not traced yet).
fn base_color(record: u32, uv: vec2<f32>, lod: f32) -> vec4<f32> {
    let flags = record_vec(record, RECORD_FLAGS).x;
    if ((flags & FLAG_TERRAIN) != 0u) {
        return vec4<f32>(terrain_hit_color(record, uv.x, (flags & FLAG_PBR) != 0u), 1.0);
    }
    let tint = record_vecf(record, RECORD_BASE_COLOR);
    let tex = sample_tex_level(record_vec(record, RECORD_TEX).x, diffuse_uv(record, uv), lod);
    if ((flags & FLAG_PBR) != 0u) {
        return vec4<f32>(srgb_to_linear(tex.rgb), tex.a) * tint;
    }
    return vec4<f32>(srgb_to_linear(tex.rgb * tint.rgb), tex.a * tint.a);
}

// Whether an alpha-masked face lets a ray through at `uv`: under its
// cutoff (object.wgsl `mask_color`).
fn masked_out(record: u32, uv: vec2<f32>) -> bool {
    let flags = record_vec(record, RECORD_FLAGS).x;
    if ((flags & FLAG_ALPHA_MASK) == 0u) {
        return false;
    }
    return base_color(record, uv, 0.0).a < record_vecf(record, RECORD_PARAMS).w;
}

// The light an emissive face gives off at `uv` (rgb, linear): its emissive
// colour times its emissive map at mip `lod`, as the view draws it
// (object.wgsl `eval_material`, the map's own transform from `vs_main`'s
// `uv_e`, after the face's texture animation). Many materials that do not glow are exported with a white
// emissive colour and a black map: by the colour alone, such a face lit
// what stands around it as a white lamp wherever the view did not show it
// (the ground under a wide deck turned white from beside, and not from
// under it, 2026-12-13). A face that sends nothing reads no map; one
// without a map reads the white texture, known without reading it. The
// terrain's record keeps its layers where a face keeps its maps: its colour
// alone. `plain`: the colour alone, as it was (the diagnosis
// `AURORA_RT_AB=glowmap`, rt_light.wgsl `HitLight.ground_color`).
fn emissive_color(record: u32, uv: vec2<f32>, lod: f32, plain: bool) -> vec3<f32> {
    let color = record_vecf(record, RECORD_EMISSIVE).rgb;
    if (all(color <= vec3<f32>(0.0))) {
        return vec3<f32>(0.0);
    }
    let map = record_vec(record, RECORD_TEX).w;
    let flags = record_vec(record, RECORD_FLAGS).x;
    if (plain || map == 0u || (flags & FLAG_TERRAIN) != 0u) {
        return color;
    }
    var at = diffuse_uv(record, uv);
    if ((flags & FLAG_PBR) != 0u) {
        var st = uv;
        if ((flags & FLAG_TEX_ANIM) != 0u) {
            st = tex_anim_st(uv, anim_record(record), tex_clock.xy);
        }
        at = pbr_uv(st, record_vecf(record, RECORD_SPEC_COLOR), record_vecf(record, RECORD_LEGACY).z);
    }
    return color * srgb_to_linear(sample_tex_level(map, at, lod).rgb);
}

// Whether a candidate hit stops the ray: an opaque face always (the
// traversal commits those itself), an alpha-masked one where its texture is
// over its cutoff. (Naga takes no ray query as a function's argument, so
// each trace runs its own loop around this.)
// `dir` is kept for the callers: the test reads no normal. (A face that is
// not alpha-masked stops it before its vertices are read; the texture
// coordinates are `surface_at`'s, so the same candidates stop.)
fn stops(c: RayIntersection, posed: bool, dir: vec3<f32>) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    if ((record_vec(h.record, RECORD_FLAGS).x & FLAG_ALPHA_MASK) == 0u) {
        return true;
    }
    return !masked_out(h.record, uv_at(h.record, h.primitive, c.barycentrics));
}

// How far from a pixel of the view its own rounded surface may still be
// met from behind: `OWN_FACES` times the longest side of the face met
// (`face_span`), and never further than `OWN_REACH` (m): `shadows`.
const OWN_REACH: f32 = 4.0;
const OWN_FACES: f32 = 2.0;

// Whether a candidate hit stops a shadow ray from a pixel of the view:
// `stops`, but for the pixel's own curved surface. `curved` says the
// pixel's flat triangle is turned from the light while its smooth normal
// still catches it, the band along a low-poly mesh's terminator: the ray
// then goes through the mesh as its triangles are, and each triangle of
// the band would be dark whole beside lit ones (the shadow terminator
// problem). What such a ray meets from behind by the smooth normals is
// that rounded surface itself, which the shading's own N·L already
// darkens: only what it meets from the front shadows it. (Such a ray is
// traced with RAY_FLAG_FORCE_NO_OPAQUE, so the opaque faces come here
// too.)
//
// Only as far as the faces beside the pixel's own, though (`own_rounding`).
// On a rounding of faces `s` wide, a pixel its smooth normal still lights
// lies in the half of its face nearer the light, and its ray dips under
// that face by less than half the angle to the next: it comes out through
// the next face within half of `s` (twice that with the light 60° along
// the rounding). `OWN_FACES` longest sides of the face it comes out
// through leave room for a mesh's uneven triangles, and a prim's large
// faces their large reach. Further than that the ray has crossed the mesh
// itself: the wall of a crease turned from the sun, the body between it
// and the sun, whose far side's normals catch the light all the same. With
// `OWN_REACH` alone those triangles came out sunlit, whole, in the body's
// own shade: pale shapes with saw-toothed outlines in the small of an
// avatar's back (2026-12-07, grid report), which the contact shadows had
// hidden by darkening such triangles whole until they stopped
// (contact_shadows.wgsl `turned_from_light`). In the demo (docs/TESTING.md,
// `AURORA_RT_AB`'s `own`) 2 sides take the pale triangle and a second pale
// spot, 3 leave the spot, 4 a part of the triangle.
fn shadows(c: RayIntersection, posed: bool, dir: vec3<f32>, curved: bool) -> bool {
    return shadows_but(c, posed, dir, curved, 0.0);
}

// `shadows`, but a face of object `own` never does: the prim a lamp shines
// from, on the last stretch of its rays (rt_lights.wgsl `lamp_trace`).
// `own` is the object's index plus one (`CullFace::object`, as a float:
// rt_shadows.rs `traced_lights`), 0 for none.
fn shadows_but(c: RayIntersection, posed: bool, dir: vec3<f32>, curved: bool, own: f32) -> bool {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return false;
    }
    return shadows_at(c, hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index), dir, curved, own);
}

// `shadows_but` for a triangle candidate whose face the caller already
// found (`h`, `hit_of`): finding it costs a merged cell's candidate several
// reads, and the sun's and the lamps' rays need it first to tell a pane of
// glass.
//
// A curved pixel's ray is traced without the other rays' culling
// (`SHADOW_CULL`), so it also meets the one-sided faces they pass: those
// turned from the light, which cast nothing (#3895). Such a face does not
// stop it either. Each one did: seen from inside, the wall of a sky dome
// is a hollow, and the ray of a facet turned from the sun leaves through
// that facet or the next ones round, met from their front. Every turned
// facet was dark whole, where the smooth normals fade the light out over
// several of them: a dark cap with a stepped edge (2026-12-12, grid
// report; the demo under `AURORA_DEMO_DOME=500`). Where its smooth normal
// is turned from the light as well, though, it is the way into something,
// and a rounding met behind it is no longer the pixel's own (`way`): the
// arm beside a crease, thin enough for its far side to pass for one, which
// the stop on the way in stood for. The sun's and the moon's rays alone,
// and `AURORA_RT_AB`'s `facet` takes it out (`facet_rule`).
//
// No way in stops the ray by itself. The shading darkens a pixel whose
// smooth normal is turned from the light, whatever its ray meets; and a
// face met near the pixel is not always its own: a sky dome is often two
// shells a few metres apart, and the ray of a pixel of one ended at the
// other's facet, which is turned where the pixel's is not. The dome kept a
// dark cap, hatched where the two shells cross (2026-12-13, grid report;
// the demo under `AURORA_DEMO_DOME=500,pbr`).
//
// Not even the pixel's own face, well turned from the light, to spare
// the rays of a body's dark side: the pixel's own shading is dark there
// whatever the mask says, but the mask is not read by that pixel alone. A
// blended layer lying on the surface takes it with its own normal
// (object.wgsl `contact_share`, as far off as a hundredth of its
// distance), and so would a normal map. With such a stop, the layer of
// clouds a few metres before a dome's backdrop, on facets of its own, lost
// the sun along the backdrop's facet edges: a straight seam in the clouds
// (tried on the grid, 2026-12-13, for a twentieth of the sun's trace in a
// crowd). The mask says what is cast on the pixel, and nothing of how it
// is turned.
//
// Written short, with one reading of the mask: the rays that do not take
// the rule pay for what stands here (a quarter more of the lights' second
// pass in a crowd for a longer version of the same, 2026-12-13).
fn shadows_at(c: RayIntersection, h: Hit, dir: vec3<f32>, curved: bool, own: f32) -> bool {
    if (own > 0.5 && f32(cull_face(h.record).object + 1u) == own) {
        return false;
    }
    let s = surface_at(h.record, h.primitive, c.barycentrics, dir);
    // what the face is to the ray: 0 stops it, 1 lets it by, 2 is a way
    // in and 3 a way out
    var kind = 0u;
    if (curved) {
        let left_out = cull_leaves_out(c.front_face);
        if (s.back && own_rounding(c.t, h.record, h.primitive)) {
            kind = select(3u, 1u, left_out || !facet_rule());
        } else if (left_out && facet_rule() && !two_sided(h.record)) {
            kind = select(2u, 1u, s.back);
        }
    }
    if (kind == 1u || masked_out(h.record, s.uv)) {
        return false;
    }
    if (kind == 0u) {
        stop_note(select(1u, 2u, c.front_face));
        return true;
    }
    if (kind == 3u) {
        way.y = max(way.y, c.t);
    } else {
        way.x = min(way.x, c.t);
    }
    stop_note(select(0u, 4u, way.x < way.y));
    return way.x < way.y;
}

// What stopped a ray, for `AURORA_RT_LIGHTS_DIAG=rays` (rt_shadows.rs
// `RAYS_NOTED`: 1 a face met from its back, 2 one met from its front, 4 a
// way out behind a way in, 5 a strand); nothing is kept without it.
var<private> ray_stop: u32;
fn stop_note(kind: u32) {}

// The pane of glass that dimmed a sun ray, for the same view (rt_view.wgsl
// `layer_passes`): which share of its shadow it cast and why, how far along
// the ray, which object's.
var<private> pane_seen: u32;
fn pane_note(t: f32, record: u32, height: f32, near: f32, along: f32, leaves: vec3<f32>) {}

// What the ray of a curved pixel towards the sun or the moon met so far
// (`shadows_at`): x the nearest way in, a one-sided face turned from the
// light that it enters something through (m), y the furthest way out, a
// face let through as the pixel's own rounding, z 1 for such a ray (0:
// not such a ray, and the rule is not taken). A way out behind a way in is
// a caster: the candidate that shows it stops the ray, whichever of the
// two comes second (a traversal is in no order). Over both levels of one
// ray, between `turned_ray_starts` and `turned_ray_ends` (rt_sun_ray.wgsl
// `sun_ray`). The lamps' rays keep the rule they had: a shell that large
// is lit from outside by the sun and the moon alone.
var<private> way: vec3<f32>;
fn turned_ray_starts() {
    way = vec3<f32>(1e30, -1.0, 1.0);
}

fn turned_ray_ends() {
    way.z = 0.0;
}

// Whether the shadow rays' culling (`SHADOW_CULL`) leaves out a one-sided
// face met from this side: from its front by default.
fn cull_leaves_out(front: bool) -> bool {
    return ((SHADOW_CULL & RAY_FLAG_CULL_FRONT_FACING) != 0u && front) || ((SHADOW_CULL & RAY_FLAG_CULL_BACK_FACING) != 0u && !front);
}

// (`AURORA_RT_AB`'s `facet` taken out: the second low bit of the clock's
// last word, rt_shadows.rs `encode`)
fn facet_rule() -> bool {
    return way.z > 0.0 && (tex_clock.w & 2u) == 0u;
}

// Whether triangle `primitive` of `record`, which a curved pixel's ray
// meets from behind `t` along it (m), is that pixel's own rounding
// (`shadows`): within `OWN_FACES` times its longest side, and `OWN_REACH`.
fn own_rounding(t: f32, record: u32, primitive: u32) -> bool {
    if (t >= OWN_REACH) {
        return false;
    }
    // (`AURORA_RT_AB`'s `own` taken out: every face within OWN_REACH, as
    // before; the low bit of the clock's last word, rt_shadows.rs `encode`)
    if ((tex_clock.w & 1u) != 0u) {
        return true;
    }
    return t < OWN_FACES * face_span(record, primitive);
}

// The longest side of triangle `primitive` of `record`, as placed (m; by
// its first vertex's placement, which a face's three share but for the
// little a skin bends within it).
fn face_span(record: u32, primitive: u32) -> f32 {
    let face = cull_face(record);
    let first = face.first_index + primitive * 3u;
    let base = u32(max(face.base_vertex, 0));
    let v0 = base + index_at(first);
    let a = vertex_pos(v0);
    let m = placed_matrix(record, v0);
    let ab = (m * vec4<f32>(vertex_pos(base + index_at(first + 1u)) - a, 0.0)).xyz;
    let ac = (m * vec4<f32>(vertex_pos(base + index_at(first + 2u)) - a, 0.0)).xyz;
    let bc = ac - ab;
    return sqrt(max(dot(ab, ab), max(dot(ac, ac), dot(bc, bc))));
}

// Whether triangle hit `h` is of a blended face an avatar wears (hair, a
// sheer top: the `STRANDS` instances).
fn is_strand(h: Hit) -> bool {
    return (record_vec(h.record, RECORD_FLAGS).x & (FLAG_SKINNED | FLAG_ANCHORED)) != 0u;
}

// Whether a strand stops a shadow ray: where its texture is over the
// Second Life viewer's cutoff for those faces, as `glass_casts`. The first
// dense strand ends the ray; weighed as glass, every strand on its way
// was, for twice the time of all the traced effects, and the motion of
// its shadow was not known (`caster_shift`). A strand that lies on the
// pixel's surface casts nothing on it, as the layers do (rt_view.wgsl
// `lies_on`, `lying` along the ray), but from closer, for hair hangs a few
// centimetres off what it shades: from a quarter of that, denser texels
// first, all from a half.
fn strand_stops(c: RayIntersection, h: Hit, lying: f32) -> bool {
    let off = smoothstep(0.25, 0.5, c.t / max(lying, 1e-4));
    if (off <= 0.0) {
        return false;
    }
    return base_color(h.record, uv_at(h.record, h.primitive, c.barycentrics), 0.0).a >= mix(1.0, ALPHA_BLEND_CUTOFF, off);
}

// What a pane of glass (a blended face, the `GLASS` instances) that a
// shadow ray meets lets through of the light: its colour as far as its
// alpha covers it, times what its alpha leaves, mix(1, rgb, a) * (1 - a),
// panes in a row multiplying. The rule PR #3821 (circuskid) gives the
// point lights' shadow maps, here for the rays. Only where the texel casts
// at all (`glass_casts`), as the shadow maps' blended faces. 1 for a
// candidate that is no triangle.
fn glass_passes(c: RayIntersection, posed: bool, dir: vec3<f32>) -> vec3<f32> {
    if (c.kind != RAY_QUERY_INTERSECTION_TRIANGLE) {
        return vec3<f32>(1.0);
    }
    let h = hit_of(posed, c.instance_custom_data, c.geometry_index, c.primitive_index);
    let s = surface_at(h.record, h.primitive, c.barycentrics, dir);
    return pane_leaves(h.record, s.uv);
}

// `glass_passes` for the pane of `record` met at `uv`.
fn pane_leaves(record: u32, uv: vec2<f32>) -> vec3<f32> {
    let b = base_color(record, uv, 0.0);
    if (!glass_casts(record, b.a)) {
        return vec3<f32>(1.0);
    }
    let a = clamp(b.a, 0.0, 1.0);
    return mix(vec3<f32>(1.0), clamp(b.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), a) * (1.0 - a);
}

// Whether a blended texel of `record`, of opacity `alpha` (its texture's
// times its colour's), casts a shadow: the test of the shadow maps'
// blended faces (object.wgsl `fs_shadow`, as LLPipeline::renderAlphaObjects
// draws them with shadowAlphaMaskF.glsl, indra/newview/pipeline.cpp,
// LGPL 2.1): a legacy face whose texture is under ALPHA_BLEND_CUTOFF
// (0.598) casts nothing, and no face under 0.05. A mostly transparent
// face, the sea's waves and foam, a veil, cast a shadow of their whole
// surface before (2026-11-22, grid report of beta6: a grid of dark squares
// on the sand under the waves). Over the cutoff the pane keeps its
// coloured light (#3821) where the maps dither it to half: what it lets
// through, (1 - a) times its tint, is a little less than their half from
// 0.6 to 0.88, and a little more than their none above.
fn glass_casts(record: u32, alpha: f32) -> bool {
    if (alpha < 0.05) {
        return false;
    }
    let flags = record_vec(record, RECORD_FLAGS).x;
    if ((flags & (FLAG_PBR | FLAG_SKINNED)) != 0u) {
        return true;
    }
    // the texture's own opacity, the colour's taken out of the texel's
    let tint = record_vecf(record, RECORD_BASE_COLOR).a;
    return alpha >= ALPHA_BLEND_CUTOFF * tint;
}

// LLPipeline's ALPHA_BLEND_CUTOFF (pipeline.cpp), object.wgsl `fs_shadow`'s.
const ALPHA_BLEND_CUTOFF: f32 = 0.598;

// A hash of `v` (PCG), for the passes' random numbers.
fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

// Two numbers in [0, 1) for pixel `p` on frame `frame`.
fn random2(p: vec2<u32>, frame: u32) -> vec2<f32> {
    let a = pcg(p.x + pcg(p.y + pcg(frame)));
    let b = pcg(a);
    return vec2<f32>(f32(a >> 8u), f32(b >> 8u)) / 16777216.0;
}
