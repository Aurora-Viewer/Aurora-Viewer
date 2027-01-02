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
const AVATAR_FINGER_CONTACTS: u32 = 375u;
const PALETTE_STRIDE: u32 = 383u;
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

fn finger_word(base: u32, column: u32, use_prev: bool) -> vec4<f32> {
    let at = base + column / 4u;
    return palettes[at][column % 4u];
}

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
    let counts = vec2<f32>(frame[1].w, frame[2].w);
    let has_fingers = any(counts > vec2<f32>(0.0));
    if (m1[3].w == 0.0 && m1[3].y == 0.0 && !has_fingers) {
        return follow;
    }
    let p_skel = skinned + follow;
    let lobes = cheek_weights(frame, p_skel, factors.y) * m1[3].w;
    let motion = follow + cheek_displacement(frame, lobes);
    if (m1[3].y == 0.0 && !has_fingers) {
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
    if (has_fingers) {
        total += finger_offset(flags.y, counts, p_skel, comp, false);
    }
    let len = length(total);
    if (len <= 1e-6 || max_d_region <= 1e-6) {
        return motion;
    }
    return motion + total * min(1.0, (max_d_region + firm_room) / len);
}

fn rt_hair_joint_group(h_base: u32, j: u32) -> u32 {
    if (j >= 192u) {
        return 9u;
    }
    let word_idx = j / 6u;
    let lane = j - word_idx * 6u;
    let m = palettes[h_base + 11u + (word_idx >> 4u)];
    let col = (word_idx >> 2u) & 3u;
    let row = word_idx & 3u;
    let v = m[col];
    let word_f = select(select(v.x, v.y, row == 1u), select(v.z, v.w, row == 3u), row >= 2u);
    return (u32(word_f) >> (lane * 4u)) & 15u;
}

// Constant across a connected card. Welded hair also gets a continuous
// response field in head-rest space, so a UV or material seam cannot split it.
fn rt_hair_card_response(ident: vec4<u32>, vertex: u32, rel: vec3<f32>) -> vec4<f32> {
    let spatial = 0.50 + 0.35 * sin(41.0 * rel.y + 17.0 * rel.x) + 0.15 * sin(37.0 * rel.x - 9.0 * rel.y);
    if (ident.y == 0u || vertex < ident.z) {
        return vec4<f32>(spatial, 0.0, 0.0, 0.0);
    }
    let i = vertex - ident.z;
    let block = ident.y - 1u + i / 48u;
    let word = (i % 48u) / 3u;
    let packed = u32(skin_binds[block].inverse_bind[word / 4u][word % 4u]);
    let response = f32((packed >> (8u * (i % 3u))) & 255u) / 255.0;
    let anchors = skin_binds[block].joint.x;
    if (ident.x == 1u && anchors != 0u) {
        let idx = anchors + i / 16u;
        let row = (i / 4u) % 4u;
        let code = u32(skin_binds[idx].inverse_bind[row][i % 4u]);
        if (code != 0u) {
            let high = skin_binds[idx].joint[row] >> ((i % 4u) * 8u);
            let delta = (vec2<f32>(f32(code & 1023u), f32((code >> 10u) & 1023u)) - vec2<f32>(512.0)) / 4000.0;
            let width = (code >> 20u) | ((high & 255u) << 4u);
            return vec4<f32>(response, delta, f32(width));
        }
    }
    return vec4<f32>(mix(response, spatial, 0.15), 0.0, 0.0, 0.0);
}

// Signed blend from the center guide to one independently colliding side.
fn rt_hair_contact_weight(lane: vec4<f32>, rel: vec3<f32>, u: f32, length_m: f32) -> f32 {
    let along = clamp(u / length_m, 0.0, 1.0);
    let reach = smoothstep(0.16, 0.62, along);
    let side = dot(lane.xyz, rel) / max(lane.w * (0.70 + 0.30 * along * along), 1e-4);
    return sign(side) * smoothstep(0.0, 1.0, abs(side)) * reach;
}

fn rt_hair_cap_push(p: vec3<f32>, a: vec3<f32>, ra: f32, b: vec3<f32>, rb: f32) -> vec3<f32> {
    if (ra <= 1e-4 && rb <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let ab = b - a;
    let ab2 = dot(ab, ab);
    let t = select(0.0, clamp(dot(p - a, ab) / ab2, 0.0, 1.0), ab2 > 1e-8);
    let q = a + ab * t;
    let r = mix(ra, rb, t);
    let diff = p - q;
    let d = length(diff);
    let pen = rt_soft_ramp(r - d, 0.006);
    if (pen > 1e-5) {
        let center_fade = smoothstep(0.06 * r, 0.62 * r, d);
        return (diff / max(d, 1e-4)) * (pen * center_fade);
    }
    return vec3<f32>(0.0);
}

fn rt_hair_smootherstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / max(e1 - e0, 1e-5), 0.0, 1.0);
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

// A surface can compress the bundle without projecting every layer onto one plane.
fn rt_hair_support_clearance(rest_gap: f32, load: f32, thickness: f32) -> f32 {
    return load * clamp(0.24 * (rest_gap + 0.065), 0.002, thickness);
}

// Blend from a common escape direction deep inside the body to the
// local contact normal near the surface or the outside of the shoulder.
fn hair_core_weight(anchor: f32, offset: f32, transverse: f32, radius: f32, depth: f32) -> f32 {
    return smoothstep(0.15, 0.58, abs(anchor))
        * (1.0 - smoothstep(0.30, 0.95, sign(anchor) * offset / radius))
        * (1.0 - smoothstep(0.38, 0.95, transverse / radius))
        * smoothstep(0.0, 0.014, depth);
}

fn rt_hair_torso_cap_push(
    p: vec3<f32>,
    a: vec3<f32>,
    ra: f32,
    b: vec3<f32>,
    rb: f32,
    chest_fwd: vec3<f32>,
    escape_dir: vec3<f32>,
    anti_tunnel: f32,
    front_lock: f32,
    back_lock: f32,
    before: vec3<f32>,
    rest_pose: vec4<f32>,
) -> vec3<f32> {
    if (ra <= 1e-4 && rb <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let ab = b - a;
    let ab2 = dot(ab, ab);
    let t = select(0.0, clamp(dot(p - a, ab) / ab2, 0.0, 1.0), ab2 > 1e-8);
    let q = a + ab * t;
    let r = mix(ra, rb, t);
    let diff = p - q;
    let d = length(diff);
    let n_rad = diff / max(d, 1e-4);
    // Leave room for hair between the underside of the body and its support.
    let load = rest_pose.w * smoothstep(-0.25, 0.45, dot(n_rad, rest_pose.xyz));
    let clearance = rt_hair_support_clearance(length(before - q) - r, load, 0.011);
    let pen = rt_soft_ramp(r + clearance - d, 0.008);
    if (pen <= 1e-5) {
        return vec3<f32>(0.0);
    }
    let center_fade = smoothstep(0.06 * r, 0.62 * r, d);
    let eff_fade = center_fade + (1.0 - center_fade) * (0.85 * max(front_lock, back_lock));
    let push = pen * eff_fade;
    let fwd_n = dot(n_rad, chest_fwd);
    var direction: vec3<f32>;
    if (front_lock > 1e-4 && fwd_n < 0.0) {
        let biased = n_rad + chest_fwd * (-fwd_n * 1.80 * front_lock);
        direction = select(chest_fwd, normalize(biased), dot(biased, biased) > 1e-6);
    } else if (back_lock > 1e-4 && fwd_n > 0.0) {
        let biased = n_rad - chest_fwd * (fwd_n * 1.65 * back_lock) + escape_dir * (0.45 * back_lock * fwd_n);
        direction = select(-chest_fwd, normalize(biased), dot(biased, biased) > 1e-6);
    } else {
        let tilt = anti_tunnel * rt_hair_smootherstep(-0.10, 0.65, fwd_n);
        let slide = escape_dir - n_rad * dot(escape_dir, n_rad);
        direction = n_rad + slide * (0.72 * tilt);
    }
    let anchor = front_lock - back_lock;
    let dx = dot(diff, chest_fwd);
    let transverse2 = max(d * d - dx * dx, 0.0);
    let core = hair_core_weight(anchor, dx, sqrt(transverse2), max(r, 1e-4), r + clearance - d);
    let sag = 0.5 * transverse2 / max(r, 0.04);
    let signed_depth = r + clearance - sag - sign(anchor) * dx;
    return mix(direction * push, chest_fwd * (sign(anchor) * max(signed_depth, 0.0)), core);
}

struct HairMapSpline {
    weight: vec4<f32>,
    slope: vec4<f32>,
};

fn hair_body_map_spline(t: f32) -> HairMapSpline {
    let v = 1.0 - t;
    let t2 = t * t;
    let v2 = v * v;
    let weight = vec4<f32>(v2 * v, 4.0 - 6.0 * t2 + 3.0 * t2 * t, 4.0 - 6.0 * v2 + 3.0 * v2 * v, t2 * t) / 6.0;
    let slope = 0.5 * vec4<f32>(-v2, -4.0 * t + 3.0 * t2, 4.0 * v - 3.0 * v2, t2);
    return HairMapSpline(weight, slope);
}

// Four adjacent azimuth samples span two or three packed words.
fn hair_body_map_row(bind_idx: u32, first: u32) -> vec4<f32> {
    let values = skin_binds[bind_idx].inverse_bind;
    let a = first >> 1u;
    let b = (a + 1u) & 15u;
    let odd = (first & 1u) != 0u;
    let c = select(b, (a + 2u) & 15u, odd);
    let wa = u32(values[a >> 2u][a & 3u]);
    let wb = u32(values[b >> 2u][b & 3u]);
    let wc = u32(values[c >> 2u][c & 3u]);
    let even_r = vec4<u32>(wa & 4095u, wa >> 12u, wb & 4095u, wb >> 12u);
    let odd_r = vec4<u32>(wa >> 12u, wb & 4095u, wb >> 12u, wc & 4095u);
    return vec4<f32>(select(even_r, odd_r, odd)) * 0.00015;
}

// Continuous contact radius and normals from the worn-body surface map.
// The guide solver uses the same basis in BodySurfaceMap::push.
fn rt_hair_body_map_push(
    map_base: u32,
    m25: mat4x4<f32>,
    m26: mat4x4<f32>,
    m27: mat4x4<f32>,
    p: vec3<f32>,
    before: vec3<f32>,
    chest_fwd: vec3<f32>,
    escape_dir: vec3<f32>,
    anti_tunnel: f32,
    front_lock: f32,
    back_lock: f32,
    rest_pose: vec4<f32>,
) -> vec3<f32> {
    let p0 = m25[0].xyz;
    let p1 = m25[1].xyz;
    let p2 = m25[2].xyz;
    let p3 = m25[3].xyz;
    let p4 = vec3<f32>(m26[0].w, m26[1].w, m26[2].w);
    let u1 = m25[1].w;
    let u2 = m25[2].w;
    let u3 = m25[3].w;
    let max_r_body = m26[3].w;

    let ab0 = p1 - p0;
    let ab0_2 = max(dot(ab0, ab0), 1e-8);
    let tr0 = dot(p - p0, ab0) / ab0_2;
    let t0 = clamp(tr0, 0.0, 1.0);
    let c0 = p0 + ab0 * t0;
    let d0 = length(p - c0);
    let s_bot = tr0 * sqrt(ab0_2);

    let ab1 = p2 - p1;
    let ab1_2 = max(dot(ab1, ab1), 1e-8);
    let t1 = clamp(dot(p - p1, ab1) / ab1_2, 0.0, 1.0);
    let c1 = p1 + ab1 * t1;
    let d1 = length(p - c1);

    let ab2 = p3 - p2;
    let ab2_2 = max(dot(ab2, ab2), 1e-8);
    let t2 = clamp(dot(p - p2, ab2) / ab2_2, 0.0, 1.0);
    let c2 = p2 + ab2 * t2;
    let d2 = length(p - c2);

    let ab3 = p4 - p3;
    let ab3_2 = max(dot(ab3, ab3), 1e-8);
    let tr3 = dot(p - p3, ab3) / ab3_2;
    let t3 = clamp(tr3, 0.0, 1.0);
    let c3 = p3 + ab3 * t3;
    let d3 = length(p - c3);
    let s_top = (tr3 - 1.0) * sqrt(ab3_2);

    let d_min = min(min(d0, d1), min(d2, d3));
    if (d_min > max_r_body + 0.09) {
        return vec3<f32>(0.0);
    }
    let w0 = exp(-(d0 - d_min) / 0.022);
    let w1 = exp(-(d1 - d_min) / 0.022);
    let w2 = exp(-(d2 - d_min) / 0.022);
    let w3 = exp(-(d3 - d_min) / 0.022);
    let inv_w = 1.0 / max(w0 + w1 + w2 + w3, 1e-6);

    let end_bot = (w0 * inv_w) * max(-s_bot, 0.0);
    let end_top = (w3 * inv_w) * max(s_top, 0.0);
    if (end_top > 0.032 || end_bot > 0.048) {
        return vec3<f32>(0.0);
    }
    let end_w = (1.0 - smoothstep(0.0, 0.028, end_top)) * (1.0 - smoothstep(0.0, 0.045, end_bot));
    if (end_w <= 1e-4) {
        return vec3<f32>(0.0);
    }

    let origin = (c0 * w0 + c1 * w1 + c2 * w2 + c3 * w3) * inv_w;
    let u = clamp(((u1 * t0) * w0 + mix(u1, u2, t1) * w1 + mix(u2, u3, t2) * w2 + mix(u3, 1.0, t3) * w3) * inv_w, 0.0, 1.0);
    let fwd_acc = (mix(m26[0].xyz, m26[1].xyz, t0) * w0
        + mix(m26[1].xyz, m26[2].xyz, t1) * w1
        + mix(m26[2].xyz, m26[3].xyz, t2) * w2
        + m26[3].xyz * w3) * inv_w;
    let left_acc = (mix(m27[0].xyz, m27[1].xyz, t0) * w0
        + mix(m27[1].xyz, m27[2].xyz, t1) * w1
        + mix(m27[2].xyz, m27[3].xyz, t2) * w2
        + m27[3].xyz * w3) * inv_w;
    let fwd = select(vec3<f32>(1.0, 0.0, 0.0), normalize(fwd_acc), dot(fwd_acc, fwd_acc) > 1e-6);
    let left_o = left_acc - fwd * dot(left_acc, fwd);
    let left = select(vec3<f32>(0.0, 1.0, 0.0), normalize(left_o), dot(left_o, left_o) > 1e-6);
    let up = cross(fwd, left);

    let fz = clamp(u * 31.0, 0.0, 31.0);
    let iz0 = min(u32(floor(fz)), 30u);
    let slices = vec4<u32>(max(iz0, 1u) - 1u, iz0, iz0 + 1u, min(iz0 + 2u, 31u)) + vec4<u32>(map_base);
    let height = hair_body_map_spline(clamp(fz - f32(iz0), 0.0, 1.0));
    let j0 = bitcast<vec4<f32>>(skin_binds[slices.x].joint);
    let j1 = bitcast<vec4<f32>>(skin_binds[slices.y].joint);
    let j2 = bitcast<vec4<f32>>(skin_binds[slices.z].joint);
    let j3 = bitcast<vec4<f32>>(skin_binds[slices.w].joint);
    let cx = dot(vec4<f32>(j0.x, j1.x, j2.x, j3.x), height.weight);
    let cy = dot(vec4<f32>(j0.y, j1.y, j2.y, j3.y), height.weight);
    let r_max_local = dot(vec4<f32>(j0.z, j1.z, j2.z, j3.z), height.weight);

    let center_p = origin + fwd * cx + left * cy;
    let rel = p - center_p;
    let dx = dot(rel, fwd);
    let dy = dot(rel, left);
    let r_cur = length(vec2<f32>(dx, dy));
    let skin_margin = 0.002;
    if (r_cur > r_max_local + skin_margin + 0.024) {
        return vec3<f32>(0.0);
    }

    let theta = atan2(dy, select(dx, 1.0, r_cur < 1e-7));
    let tf = (theta + 3.14159265359) * 5.09295817894 - 0.5;
    let tf_floor = floor(tf);
    let first = u32((i32(tf_floor) + 31) & 31);
    let angle = hair_body_map_spline(tf - tf_floor);
    let rows = transpose(mat4x4<f32>(
        hair_body_map_row(slices.x, first),
        hair_body_map_row(slices.y, first),
        hair_body_map_row(slices.z, first),
        hair_body_map_row(slices.w, first),
    ));
    let radii = rows * angle.weight;
    let r_surf = dot(radii, height.weight);
    if (r_surf <= 1e-4) {
        return vec3<f32>(0.0);
    }

    let fl = front_lock * (1.0 - smoothstep(u3 - 0.05, u3 + 0.02, u));
    let fallback_er = select(chest_fwd, -chest_fwd, back_lock > fl);
    let e_r = select(fallback_er, (fwd * dx + left * dy) / max(r_cur, 1e-4), r_cur > 1e-4);
    let e_t_raw = cross(up, e_r);
    let e_t = select(left, normalize(e_t_raw), dot(e_t_raw, e_t_raw) > 1e-6);
    let dr_dtheta = dot(rows * angle.slope, height.weight) * 5.09295817894;
    let slope_t = clamp(dr_dtheta / max(r_surf, 0.04), -0.85, 0.85);
    // The guide already travels along the 3D slope. Correct individual
    // rows within a cross-section so opposite slopes cannot stack them.
    let n_raw = e_r - e_t * slope_t;
    let n_surf = select(e_r, normalize(n_raw), dot(n_raw, n_raw) > 1e-6);

    let load = rest_pose.w * smoothstep(-0.25, 0.45, dot(n_surf, rest_pose.xyz));
    let rest_gap = dot(before - center_p, e_r) - r_surf;
    let clearance = skin_margin + rt_hair_support_clearance(rest_gap, load, 0.011);
    let depth = r_surf + clearance - r_cur;
    let rear_recovery = back_lock * smoothstep(0.15, 0.35, back_lock) * max(dx, 0.0);
    let front_recovery = fl * smoothstep(0.15, 0.35, fl) * max(-dx, 0.0);
    let recovery = 1.35 * max(rear_recovery, front_recovery);
    let pen_rad = depth + smoothstep(0.0, 0.018, depth) * max(recovery - depth, 0.0);
    let pen_perp = pen_rad * max(dot(n_surf, e_r), 0.45);
    let pen = rt_soft_ramp(pen_perp, 0.003) * end_w;
    if (pen <= 1e-5) {
        return vec3<f32>(0.0);
    }

    // Deep intrusions recover along the measured front or back, so nearby
    // vertices do not fan out around the singularity at the spine.
    let anchor = front_lock - back_lock;
    let side = sign(anchor);
    let core = hair_core_weight(anchor, dx, abs(dy), r_surf, depth);
    var plane_push = vec3<f32>(0.0);
    if (core > 0.0) {
        let packed = vec4<u32>(vec4<f32>(j0.w, j1.w, j2.w, j3.w));
        let shift = select(0u, 12u, anchor > 0.0);
        let axial = (packed >> vec4<u32>(shift)) & vec4<u32>(4095u);
        let radius = dot(vec4<f32>(axial), height.weight) * 0.00015;
        let sag = 0.5 * dy * dy / max(r_max_local, 0.04);
        let signed_depth = radius + clearance - sag - side * dx;
        plane_push = fwd * (side * max(signed_depth, 0.0) * end_w);
    }
    let center_fade = smoothstep(0.05 * r_surf, 0.45 * r_surf, r_cur);
    let eff_fade = center_fade + (1.0 - center_fade) * (0.85 * max(fl, back_lock));
    let push_mag = pen * eff_fade;
    let fwd_n = dot(n_surf, chest_fwd);
    var direction: vec3<f32>;
    if (fl > 1e-4 && fwd_n < 0.0) {
        let biased = n_surf + chest_fwd * (-fwd_n * 1.80 * fl);
        direction = select(chest_fwd, normalize(biased), dot(biased, biased) > 1e-6);
    } else if (back_lock > 1e-4 && fwd_n > 0.0) {
        let biased = n_surf - chest_fwd * (fwd_n * 1.65 * back_lock) + escape_dir * (0.45 * back_lock * fwd_n);
        direction = select(-chest_fwd, normalize(biased), dot(biased, biased) > 1e-6);
    } else {
        let tilt = anti_tunnel * rt_hair_smootherstep(-0.10, 0.65, fwd_n);
        let slide = escape_dir - n_surf * dot(escape_dir, n_surf);
        direction = n_surf + slide * (0.72 * tilt);
    }
    return mix(direction * push_mag, plane_push, core);
}

// Once a lock is in front of the chest, resolve it smoothly over the fitted anterior
// chest wall and separate left/right breast domes with zero feather holes or equator cliffs.
fn hair_chest_front_lock(
    before: vec3<f32>, rest: vec3<f32>, head_front: f32, forward: vec3<f32>, origin: vec3<f32>, enabled: f32,
) -> f32 {
    let depth = dot(before - origin, forward);
    let rest_depth = dot(rest - origin, forward);
    let front_rest = max(rest_depth, -0.05 + 0.105 * clamp(head_front, 0.0, 1.0));
    let front_anchor = smoothstep(0.012, 0.053, front_rest);
    let recovery = 0.080 * smoothstep(0.025, 0.095, front_rest);
    return enabled * front_anchor * smoothstep(-0.065, -0.015, depth + recovery);
}

fn hair_chest_side(
    point: vec3<f32>, before: vec3<f32>, rest: vec3<f32>, head_front: f32,
    forward: vec3<f32>, origin: vec3<f32>, enabled: f32,
) -> f32 {
    let depth = max(dot(point - origin, forward), dot(before - origin, forward));
    let rest_depth = dot(rest - origin, forward);
    let front_rest = max(rest_depth, -0.06 + 0.115 * clamp(head_front, 0.0, 1.0));
    let front_anchor = smoothstep(0.012, 0.053, front_rest);
    let recovery = 0.085 * smoothstep(0.020, 0.095, front_rest);
    let front_gate = front_anchor * smoothstep(-0.075, -0.025, depth + recovery);
    let stray_front = smoothstep(0.105, 0.155, depth);
    return enabled * max(front_gate, stray_front);
}

// The inner edges of the hair measured in head-rest space.
// Two sides and two heights per word. Zero means no mesh samples.
fn hair_layer_row(profile: vec3<u32>, row: u32, side: f32) -> vec2<f32> {
    let pair = profile[row / 2u] >> (12u * (row & 1u));
    let q = vec2<f32>(f32(pair & 63u), f32((pair >> 6u) & 63u));
    let w = vec2<f32>(1.0 - side, side) * min(q, vec2<f32>(1.0));
    return vec2<f32>(dot(q, w), w.x + w.y);
}

fn hair_layer_sample(rows: mat4x4<f32>, rel: vec3<f32>, hs: f32) -> vec2<f32> {
    let profile = vec3<u32>(vec3<f32>(rows[0].w, rows[1].w, rows[2].w));
    let v = clamp(-10.0 * rel.z / hs - 1.5, 0.0, 5.0);
    let i = min(u32(v), 4u);
    let side = smoothstep(-0.05 * hs, 0.05 * hs, rel.y);
    let hit = mix(hair_layer_row(profile, i, side), hair_layer_row(profile, i + 1u, side), v - f32(i));
    return vec2<f32>(0.004 * hit.x / max(hit.y, 1e-5), hit.y);
}

fn hair_layer_depth(radii: mat4x4<f32>, rel: vec3<f32>, hs: f32, long_w: f32) -> f32 {
    let sample = hair_layer_sample(radii, rel, hs);
    // Keep the stack open where a long lock first crosses the collar.
    // Waiting for the tip's full reach weight flattens several sheets
    // against the same strap. Fade back to the lighter tip clearance.
    let drop = -rel.z / hs;
    let collar = smoothstep(0.0, 0.12, long_w) * smoothstep(0.065, 0.19, drop) * (1.0 - smoothstep(0.20, 0.345, drop));
    let depth = max(rel.x / hs - sample.x - 0.002 + collar * 0.006, 0.0);
    let ratio = depth / (0.048 + 0.012 * collar);
    return sample.y * hs * mix(0.56 * long_w, 0.74, collar) * depth * inverseSqrt(1.0 + ratio * ratio);
}

// Project the inside of the whole lock onto the back. A width measured
// separately on each flat card would put every card at that same depth.
// Keep the original order under compression, tapering to the individual
// card where samples run out or the hair passes around the shoulder.
fn hair_back_depth(centers: mat4x4<f32>, rel: vec3<f32>, hs: f32, rear: f32, card_depth: f32) -> f32 {
    let sample = hair_layer_sample(centers, rel, hs);
    // A hard zero gives every sheet inside the measured percentile the
    // same depth. Round the knee over one cell of the live surface (1 cm).
    let raw = -rel.x / hs - sample.x;
    let d = 0.5 * (raw + sqrt(raw * raw + 0.0001));
    let ratio = d / 0.068;
    let stack = hs * 0.72 * d * inverseSqrt(1.0 + ratio * ratio);
    let weight = sample.y * rear * smoothstep(0.06 * hs, 0.20 * hs, -rel.z);
    return mix(card_depth, stack, weight);
}

// Local wearer only. Each packed sample holds two 12-bit ray hits
// from the current skinned torso triangles (hair_live.rs).
fn hair_live_read(base: u32, index: u32, shift: u32) -> vec2<f32> {
    let block = base + index / 16u;
    let word = (index / 4u) % 4u;
    let packed = skin_binds[block].inverse_bind[word][index % 4u];
    let q = (u32(packed) >> shift) & 4095u;
    let fade = (skin_binds[block].joint[word] >> ((index % 4u) * 8u + shift / 3u)) & 15u;
    let coverage = select(1.0 - f32(fade) / 15.0, 0.0, q == 0u);
    return vec2<f32>(f32(q) * coverage, coverage);
}

fn hair_live_depth(slot: u32, point: vec3<f32>, forward: vec3<f32>, left: vec3<f32>, front: bool, lock: f32) -> vec2<f32> {
    if (slot == 0u || slot + 191u > arrayLength(&skin_binds) || lock <= 0.25) {
        return vec2<f32>(0.0);
    }
    let yz = vec2<f32>(dot(point, left), dot(point, cross(forward, left)));
    let uv = yz * 100.0 + vec2<f32>(23.5, 37.0);
    let border = min(uv, vec2<f32>(47.0, 63.0) - uv);
    if (min(border.x, border.y) <= 0.0) { return vec2<f32>(0.0); }
    let i = u32(uv.y) * 48u + u32(uv.x);
    let t = fract(uv);
    let w = vec4<f32>(1.0 - t.x, t.x, 1.0 - t.x, t.x) * vec4<f32>(1.0 - t.y, 1.0 - t.y, t.y, t.y);
    let shift = select(0u, 12u, front);
    let base = slot - 1u;
    let hit = w.x * hair_live_read(base, i, shift) + w.y * hair_live_read(base, i + 1u, shift)
            + w.z * hair_live_read(base, i + 48u, shift) + w.w * hair_live_read(base, i + 49u, shift);
    let depth = 0.00015 * hit.x / max(hit.y, 1e-5);
    let coverage = smoothstep(0.0, 1.0, hit.y) * smoothstep(0.0, 4.0, min(border.x, border.y));
    let weight = coverage * smoothstep(0.25, 0.9, lock) * smoothstep(0.15, 0.55, depth / (abs(yz.x) + 0.001));
    return vec2<f32>(depth, weight);
}

// The 32 x 48 collar follows the posed triangles from neck to shoulder.
// The projection is diagonal so a flat shoulder has a finite slope.
// Keep the unpack and normal in sync with scene/hair_collar.rs.
fn hair_collar_read(base: u32, index: u32) -> vec4<f32> {
    let bits = u32(skin_binds[base + (index >> 4u)].inverse_bind[(index >> 2u) & 3u][index & 3u]);
    if (bits == 0u) { return vec4<f32>(0.0); }
    return vec4<f32>((f32(bits & 4095u) - 1024.0) / 6400.0, (f32((bits >> 12u) & 63u) - 32.0) / 16.0,
                     (f32(bits >> 18u) - 32.0) / 16.0, 1.0);
}

fn hair_collar_contact(base: u32, relative: vec3<f32>, scale: f32, forward: vec3<f32>, left: vec3<f32>) -> vec4<f32> {
    let up = cross(forward, left);
    let h = dot(relative, up) / scale;
    if (base + 96u > arrayLength(&skin_binds) || h <= -0.153 || h >= 0.15) {
        return vec4<f32>(0.0);
    }
    let p = vec2<f32>(dot(relative, forward), dot(relative, left)) / scale;
    let r = length(p);
    let row = (h - r) / 0.008 + 36.0;
    if (row < 1.0 || row >= 46.0 || r <= 0.016 || r >= 0.220) { return vec4<f32>(0.0); }
    let col = atan2(p.y, p.x) * 5.09295818 + 32.0;
    let ix = u32(col);
    let i = u32(row) * 32u + (ix & 31u);
    let j = u32(row) * 32u + ((ix + 1u) & 31u);
    let a = mix(hair_collar_read(base, i), hair_collar_read(base, j), fract(col));
    let b = mix(hair_collar_read(base, i + 32u), hair_collar_read(base, j + 32u), fract(col));
    let raw = mix(a, b, fract(row));
    let weight = smoothstep(0.10, 0.90, raw.w) * smoothstep(0.016, 0.045, r) * (1.0 - smoothstep(0.16, 0.220, r))
        * smoothstep(-0.153, -0.090, h) * (1.0 - smoothstep(0.085, 0.15, h));
    if (weight <= 0.0) { return vec4<f32>(0.0); }
    let hit = raw.xyz / raw.w;
    let radial = (forward * p.x + left * p.y) / r;
    let n = radial * (1.0 + hit.y) - cross(up, radial) * hit.z + up * (1.0 - hit.y);
    let len = max(length(n), 1e-5);
    let amount = min(rt_soft_ramp((hit.x - r - h) * scale / len + 0.002, 0.003), 0.11 * scale);
    return vec4<f32>(n * (amount / len), weight);
}

// A low lock can overshoot the spine even if its head-space rest point
// clears the neck. Redirect inward travel down the back before adjacent
// vertices can resolve against opposite sides of the body. Fade at the
// sides so a lock that rounds a shoulder can still swing to the front.
fn hair_back_slide(
    point: vec3<f32>, axis_point: vec3<f32>, coherence: f32, neck: vec3<f32>, chest: vec3<f32>, hip: vec3<f32>,
    forward: vec3<f32>, left: vec3<f32>, width: f32, hs: f32,
    head_turn: f32, long_w: f32, weight: f32, tether: vec4<f32>,
) -> vec3<f32> {
    let up = cross(forward, left);
    let down = dot(neck - point, up);
    let axis = hip - chest;
    let depth = max(length(axis), 0.10 * hs);
    let along = axis / depth;
    let lower = dot(point - chest, along);
    let turn = smoothstep(-0.06 * hs, 0.12 * hs, lower);
    let axis_n = mix(forward, cross(along, left), turn);
    let normal = select(forward, normalize(axis_n), dot(axis_n, axis_n) > 1e-6);
    let origin = chest + along * clamp(lower, 0.0, depth);
    // The lock shares a route across its width, with room for loose edges
    // to separate. Each vertex still keeps its own final clearance.
    let lateral = dot(mix(point, axis_point, coherence) - origin, left);
    let span = abs(lateral) / max(width, 0.10 * hs);
    // Release the end by its length as it curls beyond the hips.
    let reach = tether.w - dot(tether.xyz - chest, up);
    let overhang = max(lower, min(reach, lower + 0.085 * hs)) - depth;
    let guard = max(head_turn, long_w) * (1.0 - smoothstep(0.01 * hs, 0.30 * hs, overhang));
    let w = weight * guard * smoothstep(-0.095 * hs, 0.015 * hs, down) * (1.0 - smoothstep(0.78, 1.94, span));
    let shift = rt_soft_ramp(dot(point - origin, normal) + 0.070 * hs, 0.020 * hs);
    if (w * shift > 0.0) {
        let drop = rt_soft_ramp(down, 0.018 * hs);
        let slide = length(vec2<f32>(drop, shift)) - drop;
        return point - (normal * shift + cross(normal, left) * slide) * w;
    }
    return point;
}

fn hair_live_push(hit: vec2<f32>, point: vec3<f32>, normal: vec3<f32>, fallback: vec3<f32>, gain: f32) -> vec3<f32> {
    if (hit.y <= 0.0) { return fallback; }
    let travel = min(rt_soft_ramp(hit.x + 0.002 - dot(point, normal), 0.003), 0.24) * gain;
    let tangent = fallback - normal * dot(fallback, normal);
    let slide = tangent * min(1.0, 0.24 * travel / max(length(tangent), 1e-5));
    return mix(fallback, normal * travel + slide, hit.y);
}

fn hair_chest_push(
    point: vec3<f32>, forward: vec3<f32>, centers: mat4x4<f32>, radii: mat4x4<f32>,
    side: f32, weight: f32,
) -> vec3<f32> {
    if (side <= 1e-4 || weight <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let left = centers[3].xyz;
    let up = cross(forward, left);
    var best = 0.0;
    var tangent = vec3<f32>(0.0);
    var tangent_weight = 0.0;
    // Limit deep front recovery at the back of the torso as a whole.
    let behind = max(-dot(point - radii[3].xyz, forward) - max(radii[0].x, 0.10), 0.0);
    for (var i = 0u; i < 3u; i++) {
        let r = radii[i].xyz;
        if (min(r.x, min(r.y, r.z)) <= 1e-4) {
            continue;
        }
        let delta = point - centers[i].xyz;
        let dx = dot(delta, forward);
        let y = dot(delta, left) / r.y;
        let z = dot(delta, up) / r.z;
        // Finite-slope continuation of the actual ellipse. Its tangent
        // stays outside the rim and fades continuously onto the rib cage.
        // Match ChestSurface::contact_push and preserve the inner valley.
        let t = length(vec2<f32>(y, z));
        let k = 1.25 * min(r.y, r.z);
        let span = length(vec2<f32>(r.x, k));
        let height = select(r.x * sqrt(max(1.0 - t * t, 0.0)), span - k * t, t * span > k);
        let hit = rt_soft_ramp(height + 0.002 - dx - behind, 0.006);
        best = rt_hair_soft_max0(best, hit, 0.007);
        let slope = left * (y / max(height / r.x, 0.55));
        let w = hit * hit;
        tangent += (slope / max(1.0, length(slope))) * w;
        tangent_weight += w;
    }
    if (best <= 1e-5) {
        return vec3<f32>(0.0);
    }
    let glide = tangent * (min(0.075 * best, 0.0025) / max(tangent_weight, 1e-7));
    return (forward * min(best, 0.28) + glide) * (side * weight);
}

fn rt_hair_front_cap_push(
    p: vec3<f32>, a: vec3<f32>, ra: f32, b: vec3<f32>, rb: f32,
    forward: vec3<f32>, before: vec3<f32>, allow_front: f32,
) -> vec3<f32> {
    let radial = rt_hair_cap_push(p, a, ra, b, rb);
    if (rb <= 1e-4) {
        return radial;
    }
    let front_weight = smoothstep(0.015, 0.060, dot(before - a, forward)) * allow_front;
    if (front_weight <= 1e-4) {
        return radial;
    }
    let delta = p - b;
    let depth = dot(delta, forward);
    let side = length(delta - forward * depth) / rb;
    let patch_weight = 1.0 - smoothstep(0.68, 0.95, side);
    let surface = rb * sqrt(max(1.0 - side * side, 0.0));
    let outward = min(rt_soft_ramp(surface - depth, 0.007), 0.095);
    return mix(radial, forward * outward, patch_weight * front_weight);
}


fn rt_hair_soft_max0(a: f32, b: f32, k: f32) -> f32 {
    let m = max(a, b);
    let mn = min(a, b);
    if (mn <= 1e-6) {
        return m;
    }
    let h = max(k - (m - mn), 0.0) / k;
    let fade = smoothstep(0.0, k, mn);
    return m + h * h * k * 0.25 * fade;
}

fn rt_hair_soft_min(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return max(min(a, b) - h * h * k * 0.25, 0.0);
}

fn rt_hair_hermite(p0: vec3<f32>, p1: vec3<f32>, m0: vec3<f32>, m1: vec3<f32>, t: f32) -> vec3<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return (2.0 * t3 - 3.0 * t2 + 1.0) * p0
        + (t3 - 2.0 * t2 + t) * m0
        + (-2.0 * t3 + 3.0 * t2) * p1
        + (t3 - t2) * m1;
}

fn rt_hair_eval_spline(s_disp: mat4x4<f32>, u: f32) -> vec3<f32> {
    let d0 = max(s_disp[0].w, 1e-4);
    let d1 = max(s_disp[1].w, d0 + 1e-4);
    let d2 = max(s_disp[2].w, d1 + 1e-4);
    let d3 = max(s_disp[3].w, d2 + 1e-4);
    let v0 = s_disp[0].xyz;
    let v1 = s_disp[1].xyz;
    let v2 = s_disp[2].xyz;
    let v3 = s_disp[3].xyz;
    let w0 = d0;
    let w1 = d1 - d0;
    let w2 = d2 - d1;
    let w3 = d3 - d2;
    let s0 = v0 / w0;
    let s1 = (v1 - v0) / w1;
    let s2 = (v2 - v1) / w2;
    let s3 = (v3 - v2) / w3;
    let g0 = vec3<f32>(0.0);
    let g1 = 0.5 * (s0 + s1);
    let g2 = 0.5 * (s1 + s2);
    let g3 = 0.5 * (s2 + s3);
    let g4 = s3;
    if (u <= d0) {
        let t = clamp(u / w0, 0.0, 1.0);
        return rt_hair_hermite(vec3<f32>(0.0), v0, g0 * w0, g1 * w0, t);
    } else if (u <= d1) {
        let t = clamp((u - d0) / w1, 0.0, 1.0);
        return rt_hair_hermite(v0, v1, g1 * w1, g2 * w1, t);
    } else if (u <= d2) {
        let t = clamp((u - d1) / w2, 0.0, 1.0);
        return rt_hair_hermite(v1, v2, g2 * w2, g3 * w2, t);
    } else if (u <= d3) {
        let t = clamp((u - d2) / w3, 0.0, 1.0);
        return rt_hair_hermite(v2, v3, g3 * w3, g4 * w3, t);
    }
    let extra = clamp((u - d3) / max(w3, 0.04), 0.0, 0.75);
    return v3 + (v3 - v2) * extra;
}

fn rt_hair_obs_push(p: vec3<f32>, pt: vec3<f32>, sr: f32, n: vec3<f32>, ext: f32, before: vec3<f32>, rest_pose: vec4<f32>) -> vec3<f32> {
    if (ext <= 1e-4) {
        return vec3<f32>(0.0);
    }
    if (sr > 1e-4) {
        let c = pt - n * sr;
        let diff = p - c;
        let d = length(diff);
        let outward = diff / max(d, 1e-4);
        let load = rest_pose.w * smoothstep(0.55, 0.90, dot(outward, rest_pose.xyz));
        let clearance = rt_hair_support_clearance(length(before - c) - sr, load, 0.017);
        let pen = rt_soft_ramp(sr + 0.003 + clearance - d, 0.006);
        if (pen > 1e-5) {
            return (diff / max(d, 1e-4)) * pen;
        }
        return vec3<f32>(0.0);
    }
    let delta = p - pt;
    let sd = dot(delta, n);
    let load = rest_pose.w * smoothstep(0.55, 0.90, dot(n, rest_pose.xyz));
    let back = mix(-0.045, -0.090, load);
    if (sd > back) {
        let tang = delta - n * sd;
        let lim = ext + 0.05;
        if (ext >= 90.0 || dot(tang, tang) <= lim * lim) {
            let depth_w = smoothstep(back, back + 0.017, sd);
            let edge_w = select(1.0 - smoothstep(lim - 0.020, lim, length(tang)), 1.0, ext >= 90.0);
            let clearance = rt_hair_support_clearance(dot(before - pt, n), load, 0.017);
            let pen = min(rt_soft_ramp(0.003 + clearance - sd, 0.006), 0.055) * depth_w * edge_w;
            if (pen > 1e-5) {
                return n * pen;
            }
        }
    }
    return vec3<f32>(0.0);
}

fn rt_hair_rodrigues(v: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let ang = length(r);
    if (ang <= 1e-5) {
        return v;
    }
    let k = r / ang;
    let c = cos(ang);
    let s = sin(ang);
    return v * c + cross(k, v) * s + k * (dot(k, v) * (1.0 - c));
}

// Solve excess reach in the tangent plane. Moving directly toward the
// guide root here would undo the contact that kept the hair out of the body.
fn hair_slide(point: vec3<f32>, normal: vec3<f32>, tether: vec4<f32>, axis: vec3<f32>, long_w: f32) -> vec3<f32> {
    let v = point - tether.xyz;
    let reach = 1.035 * tether.w;
    let excess = dot(v, v) - reach * reach;
    if (long_w <= 0.0 || tether.w <= 0.05 || excess <= 0.0) {
        return point;
    }
    // Prefer travel down the guide over shrinking the card across its width.
    let radial = v - normal * dot(v, normal);
    let along = axis - normal * dot(axis, normal);
    let tangent = mix(radial, along * dot(along, radial), 0.80);
    let factor = 0.5 * excess / max(dot(tangent, radial), 0.10 * reach * reach);
    return point - tangent * (min(factor, 0.15) * long_w * rt_hair_smootherstep(0.05, 0.15, tether.w));
}

fn rt_hair_deform_skel(ident: vec4<u32>, vertex: u32, skel_base: u32, p_orig: vec3<f32>, p_head_rest: vec3<f32>) -> vec3<f32> {
    let h_base = skel_base + AVATAR_HAIR_PHYSICS;
    let h0 = palettes[h_base];
    let h_posed = palettes[h_base + 1u];
    let skull_c = h0[0].xyz;
    let skull_r = max(vec3<f32>(h0[0].w, h0[1].x, h0[1].y), vec3<f32>(0.05));
    let hs = clamp(skull_r.x / 0.118, 0.65, 1.65);
    let rel = p_head_rest - skull_c;
    let rz_t = rt_hair_smootherstep(-0.055 * hs, 0.065 * hs, rel.z);
    let rz = mix(skull_r.z * 0.56, skull_r.z, rz_t);
    let r_eff = vec3<f32>(skull_r.x, skull_r.y, rz);
    let r_avg = (r_eff.x + r_eff.y + r_eff.z) * 0.33333334;
    let d_scalp = max(length(rel / r_eff) - 1.0, 0.0) * r_avg;
    let front_t = rt_hair_smootherstep(-0.065 * hs, 0.055 * hs, rel.x);
    let z_line = mix(-0.032, 0.026, front_t) * hs;
    let d_drop = max(z_line - p_head_rest.z, 0.0);
    let base_away = rt_hair_soft_max0(d_scalp, d_drop, 0.032 * hs);
    let front_side = rt_hair_smootherstep(-0.005 * hs, 0.060 * hs, rel.x + 0.50 * abs(rel.y));
    let detached = rt_hair_smootherstep(0.006 * hs, 0.031 * hs, d_scalp);
    let fall = max(0.060 * hs - rel.z, 0.0);
    let fringe = min(1.35 * fall + d_scalp, 0.22 * hs);
    let s_away = base_away + front_side * detached * max(fringe - base_away, 0.0);
    let rel_start = h0[1].z;
    let rel_end = h0[1].w;
    let strength = h0[2].x;
    let release_w = rt_hair_smootherstep(rel_start * 0.6, rel_start + 0.062, s_away) * strength;
    let flex_w = rt_hair_smootherstep(rel_start, rel_end, s_away) * strength;

    let p_head_rigid = (h_posed * vec4<f32>(p_head_rest, 1.0)).xyz;
    var p_skel = mix(p_orig, p_head_rigid, release_w);
    let hair_rest = p_skel;
    // Share the guide and the shoulder route across a hanging strip.
    // Retain the original point for its width, curls and surface clearance.
    let card = rt_hair_card_response(ident, vertex, rel);
    let follow = smoothstep(0.025 * hs, 0.135 * hs, s_away);
    let guide_delta = vec3<f32>(card.yz * (0.96 * follow), 0.0);
    let guide_rel = rel + guide_delta;
    // Keep face-length fringe loose for hand contact. Use guide length
    // to tighten longer locks without changing reach partway down a lock.
    let rear_guide = 1.0 - rt_hair_smootherstep(-0.065 * hs, 0.0, guide_rel.x);
    var long_w = 0.0;
    var tether = vec4<f32>(0.0);
    var hair_axis = vec3<f32>(0.0);

    if (flex_w > 1e-4) {
        let dir_h = normalize(vec3<f32>(guide_rel.xy, min(rel.z, -0.02)) + vec3<f32>(0.0, 0.0, -1e-4));
        let response = card.x;
        let u_away = max(s_away - rel_start * 0.40, 0.0);
        var disp_acc = vec3<f32>(0.0);
        var root_acc = vec3<f32>(0.0);
        var spine_acc = vec3<f32>(0.0);
        var bend_acc = vec3<f32>(0.0);
        var zone_acc = vec3<f32>(0.0);
        var independent_acc = 0.0;
        var length_acc = 0.0;
        var twist_acc = 0.0;
        var w_acc = 0.0;
        for (var si = 0u; si < 6u; si++) {
            let s_disp = palettes[h_base + 13u + 2u * si];
            let s_meta = palettes[h_base + 14u + 2u * si];
            let act = s_meta[3].w;
            if (act <= 1e-4) {
                continue;
            }
            let cos_a = max(dot(dir_h, s_meta[0].xyz), 0.0);
            let w_s = act * pow(cos_a + 0.08, s_meta[0].w);
            let root_h = s_meta[1].xyz;
            let total_len = max(s_meta[1].w, 0.08);
            length_acc += w_s * total_len;
            let u = rt_hair_soft_min(length(p_head_rest + guide_delta - root_h), u_away * 1.55, 0.050);
            var curve = s_disp + palettes[h_base + 34u + si] * response;
            let lane = palettes[h_base + 61u + si / 4u][si % 4u];
            if (lane.w > 0.0) {
                let cross = rt_hair_contact_weight(lane, p_head_rest + guide_delta - root_h, u, total_len);
                let side = select(0u, 1u, cross > 0.0);
                curve += palettes[h_base + 43u + 2u * si + side] * abs(cross);
                independent_acc += abs(cross) * w_s;
            }
            disp_acc += rt_hair_eval_spline(curve, u) * w_s;
            root_acc += root_h * w_s;
            let tip_s = (h_posed * vec4<f32>(root_h + vec3<f32>(0.0, 0.0, -total_len), 1.0)).xyz + s_disp[3].xyz;
            let root_s = (h_posed * vec4<f32>(root_h, 1.0)).xyz;
            let sp_v = tip_s - root_s;
            let sp_dir = select(vec3<f32>(0.0, 0.0, -1.0), normalize(sp_v), dot(sp_v, sp_v) > 1e-6);
            spine_acc += sp_dir * w_s;
            let u_norm = clamp(u / total_len, 0.0, 1.0);
            let bend_rot = mix(s_meta[2].xyz * min(2.0 * u_norm, 1.0), s_meta[3].xyz, clamp(2.0 * u_norm - 1.0, 0.0, 1.0));
            bend_acc += bend_rot * w_s;
            zone_acc += s_meta[0].xyz * w_s;
            twist_acc += (s_meta[2].w * u_norm) * w_s;
            w_acc += w_s;
        }
        if (w_acc > 1e-4) {
            let inv_w = 1.0 / w_acc;
            let disp = (disp_acc * inv_w) * flex_w;
            let root_posed = (h_posed * vec4<f32>(root_acc * inv_w, 1.0)).xyz;
            let v_rest = p_skel - root_posed;
            let r_rest = length(v_rest);
            let p_moved = p_skel + disp;
            let v_new = p_moved - root_posed;
            let r_new = length(v_new);
            let arc_w = flex_w * (1.0 - clamp(independent_acc * inv_w, 0.0, 1.0))
                * rt_hair_smootherstep(0.05, 0.14, r_rest)
                * (1.0 - smoothstep(0.96, 1.01, r_new / max(r_rest, 1e-4)));
            // A guide can fold close to its root. Bound the gain of length
            // recovery there so tiny angular differences cannot stretch a card.
            let shortfall = max(r_rest - r_new, 0.0);
            let restore = 0.70 * arc_w * shortfall / max(r_new + 0.80 * shortfall, 1e-4);
            p_skel = root_posed + v_new * (1.0 + restore);

            let cross_ramp = rt_hair_smootherstep(0.05, 0.15, r_rest);
            let bend_rad = (bend_acc * inv_w) * (flex_w * cross_ramp);
            if (dot(bend_rad, bend_rad) > 1e-6) {
                let t_h_raw = vec3<f32>(-zone_acc.y, zone_acc.x, 0.0);
                let t_h = select(vec3<f32>(0.0, 1.0, 0.0), normalize(t_h_raw), dot(t_h_raw, t_h_raw) > 1e-6);
                let t_w_raw = (h_posed * vec4<f32>(t_h, 0.0)).xyz;
                let t_w = select(vec3<f32>(0.0, 1.0, 0.0), normalize(t_w_raw), dot(t_w_raw, t_w_raw) > 1e-6);
                let cross_off = clamp(dot(v_rest, t_w), -0.075, 0.075);
                if (abs(cross_off) > 1e-4) {
                    let r_scaled = t_w * cross_off;
                    p_skel += rt_hair_rodrigues(r_scaled, bend_rad) - r_scaled;
                }
            }

            let twist_rad = (twist_acc * inv_w) * (flex_w * cross_ramp);
            if (abs(twist_rad) > 1e-4 && dot(spine_acc, spine_acc) > 1e-6) {
                let spine_axis = normalize(spine_acc);
                let v_cur = p_skel - root_posed;
                let along = dot(v_cur, spine_axis);
                let r_lat = v_cur - spine_axis * along;
                let lat_len = length(r_lat);
                if (lat_len > 1e-4) {
                    let lat_scale = min(1.0, 0.115 / lat_len);
                    let r_rot = rt_hair_rodrigues(r_lat, spine_axis * (twist_rad * lat_scale));
                    p_skel = root_posed + spine_axis * along + r_rot;
                }
            }
            // Include ribbon alignment in the reach constraint. The small
            // allowance leaves ordinary bending and short fringe alone.
            let reach_w = mix(smoothstep(0.32 * hs, 0.43 * hs, length_acc * inv_w), 1.0, rear_guide);
            long_w = reach_w * rt_hair_smootherstep(0.065 * hs, 0.28 * hs, -rel.z);
            tether = vec4<f32>(root_posed, r_rest);
            hair_axis = spine_acc * inv_w;
            let v = p_skel - root_posed;
            let len = length(v);
            let excess = rt_soft_ramp(len - mix(1.18, 1.035, reach_w) * r_rest, max(0.015 * r_rest, 1e-4));
            p_skel -= v * (excess * mix(0.65 * flex_w, 1.0, reach_w) * cross_ramp / max(len, 1e-4));
        }
    }

    let push_w = rt_hair_smootherstep(rel_start + 0.006, rel_end * 0.78, s_away) * strength;
    let col_w = rt_hair_smootherstep(rel_start + 0.006, rel_end * 0.68, s_away) * smoothstep(0.0, 0.12, strength);
    if (col_w > 1e-4) {
        let support = palettes[h_base + 62u];
        let rest_pose = support[2];
        let body_map_1 = u32(max(support[3].w, 0.0) + 0.5);
        let use_body_map = body_map_1 > 0u && (body_map_1 + 31u) <= arrayLength(&skin_binds);
        let m25 = palettes[h_base + 25u];
        let m26 = palettes[h_base + 26u];
        let m27 = palettes[h_base + 27u];
        let m32 = palettes[h_base + 32u];
        let m33 = palettes[h_base + 33u];
        let prone_w = length(m33[1].xyz);
        let chest_fwd = select(vec3<f32>(1.0, 0.0, 0.0), support[3].xyz, dot(support[3].xyz, support[3].xyz) > 0.5);
        let front_centers = palettes[h_base + 63u];
        let front_radii = palettes[h_base + 64u];
        let rear_rest = 1.0 - rt_hair_smootherstep(-0.025 * hs, 0.025 * hs, guide_rel.x);
        let head_front = rt_hair_smootherstep(0.003 * hs, 0.045 * hs, guide_rel.x);
        let has_front = front_centers[3].w > 0.5;
        let fallback_chest_origin = select(m25[3].xyz, m25[2].xyz, use_body_map);
        let chest_origin = select(fallback_chest_origin, front_radii[3].xyz, has_front);
        if (has_front && rear_guide > 0.0) {
            let lean = max(prone_w, -dot(h_posed[2].xyz, chest_fwd));
            let rest_depth = dot(hair_rest - chest_origin, chest_fwd);
            let head_turn = smoothstep(-0.12 * hs, -0.05 * hs, rest_depth) * smoothstep(0.04, 0.32, lean);
            let neck = select(m25[0].xyz, m25[3].xyz, use_body_map);
            var hip = m25[0].xyz;
            if (!use_body_map) {
                // Release at the far surface of the cap, not its centre.
                let capsule = palettes[h_base + 31u];
                let axis = capsule[1].xyz - capsule[0].xyz;
                hip = capsule[1].xyz + axis * (capsule[1].w / max(length(axis), 1e-4));
            }
            let weight = col_w * smoothstep(0.0, 0.65, rear_guide) * smoothstep(0.050 * hs, 0.135 * hs, -rel.z);
            let axis_point = tether.xyz + hair_axis * tether.w;
            // An outer strip can already be clear of the shoulder.
            let loose = 0.60 * (1.0 - smoothstep(0.15 * hs, 0.30 * hs, abs(rel.y)));
            let coherence = select(loose, 1.0, h0[3].z > 0.5);
            p_skel = hair_back_slide(p_skel, axis_point, coherence, neck, chest_origin, hip,
                chest_fwd, front_centers[3].xyz, front_radii[0].y, hs, head_turn, long_w, weight, tether);
        }
        let p_before_col = p_skel;
        let front_rest_raw = select(
            hair_rest,
            p_orig,
            dot(p_orig - chest_origin, chest_fwd) > dot(hair_rest - chest_origin, chest_fwd),
        );
        let front_rest = mix(front_rest_raw, chest_origin - chest_fwd * 0.15, rear_rest);
        let front_guard = hair_chest_front_lock(p_before_col, front_rest, head_front, chest_fwd, chest_origin, front_centers[3].w);
        let front_lock = select(front_guard, head_front, use_body_map && !has_front);
        let front_side_pre = hair_chest_side(p_before_col, p_before_col, front_rest, head_front, chest_fwd, chest_origin, front_centers[3].w);
        let sh_diff = m26[1].xyz - m26[3].xyz;
        let chest_left_cap = select(
            vec3<f32>(0.0, 1.0, 0.0),
            normalize(sh_diff),
            m26[1].w > 1e-4 && m26[3].w > 1e-4 && dot(sh_diff, sh_diff) > 1e-4,
        );
        let chest_left_raw = select(chest_left_cap, m27[2].xyz, use_body_map);
        let chest_left_orth = chest_left_raw - chest_fwd * dot(chest_left_raw, chest_fwd);
        let chest_left = select(vec3<f32>(0.0, 1.0, 0.0), normalize(chest_left_orth), dot(chest_left_orth, chest_left_orth) > 1e-4);
        let lat_w = select(clamp(rel.y / (0.045 * hs), -1.0, 1.0), clamp(h0[2].w, -1.0, 1.0), h0[3].z > 0.5);
        let esc_raw = chest_left * (0.82 * lat_w) - chest_fwd * (0.58 + 0.42 * (1.0 - abs(lat_w)));
        let escape_dir = select(-chest_fwd, normalize(esc_raw), dot(esc_raw, esc_raw) > 1e-6);
        let torso_front = dot(p_before_col - chest_origin, chest_fwd);
        var rear_hold = 0.0;
        var back_lock = rear_rest * (1.0 - smoothstep(0.065, 0.125, torso_front));
        let rear_pose = 1.0 - smoothstep(0.015, 0.085, torso_front);
        let anti_tunnel = prone_w * rear_rest * rear_pose;
        // Reduce movement through the midline while the lock is over the
        // torso. The fitted surface still handles final clearance and glide.
        if (has_front) {
            let chest_rel = p_before_col - chest_origin;
            let half_width = max(front_radii[0].y, 0.08);
            let along = dot(chest_rel, cross(chest_fwd, chest_left)) / max(front_radii[0].z, 0.12);
            let over = 1.0 - smoothstep(0.44, 1.36, abs(dot(chest_rel, chest_left)) / half_width);
            // Only the upper back follows the chest normal. Below it, the
            // spine guide has already put rear locks on the correct side.
            let chest_only = 1.0 - rear_guide * smoothstep(0.35, 1.0, -along);
            let vertical = smoothstep(-2.6, -1.4, along) * (1.0 - smoothstep(0.80, 1.40, along)) * chest_only;
            // A deep inward swing can put neighboring rows on opposite
            // sides of the spine. Use the starting side over the torso,
            // fading this guard out around the shoulders and sides.
            rear_hold = rear_guide * smoothstep(0.0, 0.050, dot(chest_origin - hair_rest, chest_fwd)) * over * vertical;
            back_lock = mix(back_lock, rear_rest, rear_hold);
            // A hard inward swing can take the uncorrected position
            // past the front lock's recovery range. Keep the original
            // side over the torso, releasing it around the shoulders.
            let held_front = head_front * smoothstep(0.015, 0.075, dot(hair_rest - chest_origin, chest_fwd));
            let side = max(front_lock, held_front) - back_lock;
            let block = smoothstep(0.40, 0.90, abs(side)) * over * vertical * col_w * long_w;
            let into = rt_soft_ramp(0.045 - sign(side) * torso_front, 0.045);
            let rest = select(hair_rest, front_rest_raw, side > 0.0);
            let inward = sign(side) * dot(rest - p_before_col, chest_fwd);
            p_skel += chest_fwd * (sign(side) * block * min(into, max(inward, 0.0)));
        }
        let cap_scale = max(push_w, col_w);
        let ci_start = select(0u, 3u, use_body_map);
        let live_slot = u32(max(front_radii[3].w, 0.0) + 0.5);
        // Query contact at the inside of a compressed card. Its outside
        // edge then keeps part of the authored width even when edge-on.
        let layers = u32(card.w);
        var rear_pad = 0.0;
        if (back_lock > 0.0) {
            rear_pad = hair_back_depth(front_centers, rel, hs, rear_guide, f32(layers & 63u) * 0.00025) * follow * back_lock;
        }
        var front_pad = f32(layers >> 6u) * (0.00025 * follow);
        if (has_front && head_front > 0.0) {
            front_pad = max(front_pad, hair_layer_depth(front_radii, rel, hs, long_w) * head_front);
        }
        var collar = vec4<f32>(0.0);
        let collar_start = p_skel;
        if (use_body_map) {
            let scale = clamp(distance(m25[3].xyz, m25[2].xyz) / 0.251, 0.65, 1.65);
            // Both slots are one-based. The shoulder section follows 32
            // cached radial rows or 192 live front/back blocks.
            let base = select(body_map_1 + 31u, live_slot + 191u, live_slot != 0u);
            collar = hair_collar_contact(base, p_skel - m25[3].xyz, scale, chest_fwd, chest_left);
        }
        var live_back = vec2<f32>(0.0);
        var live_front = 0.0;
        if (use_body_map && live_slot != 0u && head_front > 0.0 && front_side_pre > 0.25) {
            live_front = head_front * hair_live_depth(live_slot, p_skel - chest_origin, chest_fwd, chest_left, true, front_side_pre).y;
        }
        if (live_slot != 0u && back_lock > 0.25) {
            live_back = hair_live_depth(live_slot, p_skel - chest_origin, chest_fwd, chest_left, false, back_lock);
        }
        for (var iter = 0u; iter < 3u; iter++) {
            var push = vec3<f32>(0.0);
            var max_pen = 0.0;
            let torso_point = p_skel + chest_fwd * rear_pad;
            if (use_body_map) {
                var bm = rt_hair_body_map_push(
                    body_map_1 - 1u, m25, m26, m27, torso_point, p_before_col,
                    chest_fwd, escape_dir, anti_tunnel, front_lock, back_lock, rest_pose,
                );
                if (live_back.y > 0.0) {
                    bm = hair_live_push(live_back, torso_point - chest_origin, -chest_fwd, bm, 1.0);
                }
                // The chest is resolved along its forward axis below.
                // Do not first spread the same strip radially around the
                // spine. Match its normal clearance along that axis.
                // Only the live surface below should resolve the front
                // where covered. A wider cached torso would leave a gap
                // that a later, one-sided correction can never close.
                bm *= 1.0 - live_front;
                let axial = dot(bm, chest_fwd);
                let amount = axial / max(length(bm), 1e-5);
                bm = mix(bm, chest_fwd * (axial / max(amount * amount, 0.45)),
                         0.58 * front_side_pre * smoothstep(0.15, 1.0, amount));
                // Hand the radial and axial contacts to the same measured
                // surface. Spend the penetration only once across the passes.
                let spent = dot(p_skel - collar_start, collar.xyz) / max(dot(collar.xyz, collar.xyz), 1e-10);
                bm = mix(bm, collar.xyz * clamp(1.0 - spent, 0.0, 1.0), collar.w);
                push += bm;
                max_pen = max(max_pen, length(bm));
            }
            for (var ci = ci_start; ci < 7u; ci++) {
                let m = palettes[h_base + 25u + ci];
                var c0: vec3<f32>;
                if (ci <= 2u || ci == 6u) {
                    let fl0 = select(front_lock, 0.0, ci == 0u);
                    c0 = rt_hair_torso_cap_push(torso_point, m[0].xyz, m[0].w, m[1].xyz, m[1].w, chest_fwd, escape_dir, anti_tunnel, fl0, back_lock, p_before_col, rest_pose);
                } else if (ci == 3u) {
                    c0 = rt_hair_front_cap_push(p_skel, m[0].xyz, m[0].w, m[1].xyz, m[1].w, chest_fwd, p_before_col, 1.0 - back_lock) * (1.0 - front_side_pre);
                } else {
                    c0 = rt_hair_cap_push(p_skel, m[0].xyz, m[0].w, m[1].xyz, m[1].w);
                }
                push += c0;
                max_pen = max(max_pen, length(c0));
                var c1: vec3<f32>;
                if (ci <= 2u) {
                    c1 = rt_hair_torso_cap_push(torso_point, m[2].xyz, m[2].w, m[3].xyz, m[3].w, chest_fwd, escape_dir, anti_tunnel, front_lock, back_lock, p_before_col, rest_pose);
                } else if (ci == 3u) {
                    c1 = rt_hair_front_cap_push(p_skel, m[2].xyz, m[2].w, m[3].xyz, m[3].w, chest_fwd, p_before_col, 1.0 - back_lock) * (1.0 - front_side_pre);
                } else {
                    c1 = rt_hair_cap_push(p_skel, m[2].xyz, m[2].w, m[3].xyz, m[3].w);
                }
                push += c1;
                max_pen = max(max_pen, length(c1));
            }
            let o0 = rt_hair_obs_push(p_skel, m32[0].xyz, m32[0].w, m32[1].xyz, m32[1].w, p_before_col, rest_pose);
            push += o0;
            max_pen = max(max_pen, length(o0));
            let o1 = rt_hair_obs_push(p_skel, m32[2].xyz, m32[2].w, m32[3].xyz, m32[3].w, p_before_col, rest_pose);
            push += o1;
            max_pen = max(max_pen, length(o1));
            let o2 = rt_hair_obs_push(p_skel, m33[2].xyz, m33[2].w, m33[3].xyz, m33[3].w, p_before_col, rest_pose);
            push += o2;
            max_pen = max(max_pen, length(o2));
            if (m33[1].w > 0.5) {
                let fn_v = m33[0].xyz;
                let rest_gap = dot(p_before_col, fn_v) - m33[0].w;
                let clearance = rt_hair_support_clearance(rest_gap, rest_pose.w, 0.017);
                let fp = fn_v * rt_soft_ramp(m33[0].w + clearance - dot(p_skel, fn_v), 0.006);
                push += fp;
                max_pen = max(max_pen, length(fp));
            }
            let sum_len = length(push);
            if (sum_len <= 1e-5) {
                break;
            }
            let target_len = min(sum_len, max_pen * 1.15);
            let step_p = push * ((target_len / sum_len) * 0.85);
            let slen = length(step_p);
            let smax = 0.16 * cap_scale;
            if (slen > smax && slen > 1e-6) {
                p_skel += step_p * (smax / slen);
            } else {
                p_skel += step_p;
            }
            p_skel = hair_slide(p_skel, push / sum_len, tether, hair_axis, long_w);
        }
        let total_p = p_skel - p_before_col;
        let tlen = length(total_p);
        let tmax = 0.24 * cap_scale;
        if (tlen > tmax && tlen > 1e-6) {
            p_skel = p_before_col + total_p * (tmax / tlen);
        }
        // Do not let the pre-contact point pull a corrected back row through the chest again.
        let before_front = mix(p_before_col, p_skel, rear_hold);
        let front_side = hair_chest_side(p_skel, before_front, front_rest, head_front, chest_fwd, chest_origin, front_centers[3].w);
        var correction = hair_chest_push(p_skel - chest_fwd * front_pad, chest_fwd, front_centers, front_radii, front_side, col_w);
        if (live_slot != 0u && front_side > 0.25) {
            let hit = hair_live_depth(live_slot, p_skel - chest_origin, chest_fwd, chest_left, true, front_side);
            correction = hair_live_push(hit, p_skel - chest_origin - chest_fwd * front_pad, chest_fwd, correction, front_side * col_w);
        }
        correction *= 1.0 - collar.w;
        p_skel += correction;
        if (dot(correction, correction) > 1e-8) {
            // Most of the length constraint was already paid at the
            // guide and torso. Ease the remaining slide across the rim.
            let slid = hair_slide(p_skel, chest_fwd, tether, hair_axis, long_w * 0.38);
            let travel = slid - p_skel;
            if (dot(travel, travel) > 1e-8) {
                var residual = hair_chest_push(slid - chest_fwd * front_pad, chest_fwd, front_centers, front_radii, front_side, col_w);
                if (live_slot != 0u && front_side > 0.25) {
                    let hit = hair_live_depth(live_slot, slid - chest_origin, chest_fwd, chest_left, true, front_side);
                    residual = hair_live_push(hit, slid - chest_origin - chest_fwd * front_pad, chest_fwd, residual, front_side * col_w);
                }
                p_skel = slid + chest_fwd * clamp(dot(residual, chest_fwd) * (1.0 - collar.w) - 0.0015, 0.0, 1.30 * length(travel));
            }
        }
    }
    return p_skel;
}

fn placed_world_pos(record: u32, v: u32) -> vec4<f32> {
    let flags = record_vec(record, RECORD_FLAGS);
    let ident = record_vec(record, RECORD_HAIR);
    let p = attached_world_pos(record, v, flags, ident);
    return p;
}

fn attached_world_pos(record: u32, v: u32, flags: vec4<u32>, ident: vec4<u32>) -> vec4<f32> {
    let vp = vec4<f32>(vertex_pos(v) + live_delta(record, v), 1.0);
    if (ident.x != 0u && (flags.x & FLAG_ANCHORED) != 0u) {
        let skel_base = select(flags.y - flags.y % PALETTE_STRIDE, flags.y, ident.x == 1u);
        let h_base = skel_base + AVATAR_HAIR_PHYSICS;
        let header = palettes[h_base][3];
        let simulated = header.w == AVATAR_HAIR_MARK;
        if (simulated || (ident.x == 1u && header.y > 0.0)) {
            let h_inv = palettes[h_base + 2u];
            if (ident.x == 1u && (flags.x & FLAG_SKINNED) != 0u) {
                let s = v * SKIN_WORDS;
                let jw = skin[s];
                let joints = vec4<u32>(jw & 0xffu, (jw >> 8u) & 0xffu, (jw >> 16u) & 0xffu, jw >> 24u);
                let weights = vec4<f32>(
                    f32(skin[s + 1u] & 0xffffu),
                    f32(skin[s + 1u] >> 16u),
                    f32(skin[s + 2u] & 0xffffu),
                    f32(skin[s + 2u] >> 16u),
                ) / 65535.0;
                var p_orig = vec3<f32>(0.0);
                var p_head_rest = vec3<f32>(0.0);
                var ws = 0.0;
                for (var i = 0u; i < 4u; i++) {
                    let wi = weights[i];
                    if (wi > 0.0) {
                        let b = skin_binds[flags.z + joints[i]];
                        // Match eval_hair_skel's saved BUTT pose and original pelvis group.
                        let pose_joint = select(b.joint.x, u32(header.y), b.joint.x == u32(header.x));
                        let jm = palettes[skel_base + pose_joint] * b.inverse_bind;
                        let qi = (jm * vp).xyz;
                        p_orig += qi * wi;
                        ws += wi;
                        if (!simulated) { continue; }
                        let grp = rt_hair_joint_group(h_base, b.joint.x);
                        var ph_i: vec3<f32>;
                        if (grp == 0u || grp > 8u) {
                            ph_i = (h_inv * vec4<f32>(qi, 1.0)).xyz;
                        } else {
                            ph_i = (palettes[h_base + 2u + grp] * vec4<f32>(qi, 1.0)).xyz;
                        }
                        p_head_rest += ph_i * wi;
                    }
                }
                let inv_w = 1.0 / max(ws, 1e-4);
                if (!simulated) {
                    return palettes[skel_base + SKELETON_ANCHOR] * vec4<f32>(p_orig * inv_w, 1.0);
                }
                let p_skel = rt_hair_deform_skel(ident, v, skel_base, p_orig * inv_w, p_head_rest * inv_w);
                return palettes[skel_base + SKELETON_ANCHOR] * vec4<f32>(p_skel, 1.0);
            } else if (ident.x == 2u) {
                let p_world = (placed_matrix(record, v) * vp).xyz;
                let anchor = palettes[skel_base + SKELETON_ANCHOR];
                let d = p_world - anchor[3].xyz;
                let a0 = anchor[0].xyz;
                let a1 = anchor[1].xyz;
                let a2 = anchor[2].xyz;
                let p_orig = vec3<f32>(
                    dot(d, a0) / max(dot(a0, a0), 1e-6),
                    dot(d, a1) / max(dot(a1, a1), 1e-6),
                    dot(d, a2) / max(dot(a2, a2), 1e-6),
                );
                let p_head_rest = (h_inv * vec4<f32>(p_orig, 1.0)).xyz;
                let p_skel = rt_hair_deform_skel(ident, v, skel_base, p_orig, p_head_rest);
                return anchor * vec4<f32>(p_skel, 1.0);
            }
        }
    }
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
// (m: a skeleton built again, rt_shadows.rs `Skeleton::pace`), then how far
// its level stands from the pose it is drawn in (`caster_late`), then the
// body it is part of (`caster_body`).
const MOTION_WORDS: u32 = 15u;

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

// How far the posed top level's instance `custom` stands from the pose it
// is drawn in (m, rt_shadows.rs `Skeleton::late`): 0 for a level in its
// pose, as nearly all are. A frame with no time to pose every avatar of a
// crowd leaves some waiting (rt_shadows.rs `choose_rebuilds`): each is
// drawn in the pose it has now and traced in the one its level was built
// in, frames ago.
fn caster_late(custom: u32) -> f32 {
    return bitcast<f32>(posed_records[custom - 2u]);
}

// How far from a shadow ray's start a late level lets it by
// (`late_lets_by`): `LATE_REACH` times as far as its pose went (a ray that
// leaves the skin at 60 degrees meets a level that stands that far from it
// twice as far along), and `LATE_MARGIN` (m) for what the measure of a
// pose leaves out.
const LATE_REACH: f32 = 2.0;
const LATE_MARGIN: f32 = 0.02;

// How far under where a pixel's rays start its own body is looked for
// (m, rt_sun_ray.wgsl `sun_ray`, rt_lights.wgsl `lamp_trace`): as far as
// the other side of the old pose of a body whose skin went into it, a
// chest's depth or a skirt's width away.
const LATE_UNDER: f32 = 1.0;

// Whether the face of the posed level's instance `custom` that a shadow
// ray meets `t` from the pixel it starts on (m) is one that a pixel of
// that instance's own body lets by: a face of a late level, no further
// from the start than its pose went since.
//
// The skin of an avatar left waiting is drawn where it is now, and its
// level stands where it was: through the skin in places, by centimetres
// for a dancer left a second. A ray that starts on that skin under its old
// level leaves through it, and one that starts behind it goes through it
// whole: dark patches over a face, a chest, an arm, which changed at every
// frame (2026-12-31, grid report: a club of some 420 skeletons under
// lamps, 76 of them waiting at a frame for up to 23 frames; gone with the
// lamps' shadows off). A centimetre's lift of the ray's start hid an old
// pose that near and no more (rt_view.wgsl `LIFT_LATE`).
//
// What the skin went by, its old level stands within of it, its far side
// and its near one: every face of it that a ray from that skin meets is
// within this reach. A face met further is another part of the old pose
// (the arm before the chest), and stops the ray as ever: its shadow falls
// where its level casts it, frames late, which nothing shows. By the
// distance alone, whichever face a traversal finds first: the same ray
// comes to the same end in any order, on any driver.
//
// Only on the body the level is part of (`late_passes`): the avatar and
// all it wears. On the floor, a wall, another avatar, the old pose's
// shadow is a shadow a moment late and nothing else: let by there, the
// avatars left waiting lost their shadows on the ground about them and
// got them back at their next build (the demo's dancers on the grass,
// every level built one frame in six). A pixel is of that body where the
// nearest face of the posed level under it is (`LATE_UNDER`): its level
// of now, or the old pose its skin stands over or went into. A part that
// left its old pose whole, with nothing of its body behind it, is not
// known for its own, and keeps the old pose's shadow where it meets it.
//
// `AURORA_RT_AB`'s `late` takes it out (no level then says it is late:
// rt_shadows.rs `ab_late_off`).
fn late_lets_by(custom: u32, t: f32) -> bool {
    let late = caster_late(custom);
    return late > 0.0 && t < LATE_MARGIN + LATE_REACH * late;
}

// The body whose old pose the ray being traced lets by (`late_passes`,
// `caster_body`): 0, none, but while the posed level is traced again for
// a pixel of that body (rt_sun_ray.wgsl `sun_ray`, rt_lights.wgsl
// `lamp_trace`).
var<private> late_own: u32;

// `late_lets_by` for a candidate of a traversal, on its own body.
fn late_passes(custom: u32, t: f32) -> bool {
    return late_own != 0u && caster_body(custom) == late_own && late_lets_by(custom, t);
}

// Whether a candidate that `late_passes` does not let by is a face its
// level holds opaque (`flags`: its record's), asked about only because the
// level is traced again with every face a candidate: it stops the ray as
// it did the first time, when no rule of the candidates was put to it (a
// layer lying on the pixel's surface, rt_view.wgsl `lies_on`). `asked`:
// the ray's own traversal makes every face a candidate already (a curved
// pixel's), and nothing changes.
fn late_stops(flags: u32, asked: bool) -> bool {
    return late_own != 0u && !asked && (flags & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) == 0u;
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
