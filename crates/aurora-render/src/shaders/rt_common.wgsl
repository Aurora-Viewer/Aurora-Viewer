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
const AVATAR_SNOW_MARK: f32 = -2.0;
const AVATAR_SOFT_TISSUE: u32 = 277u;
// vec4s of a draw record (types::DrawRecord) and where its parts start
const RECORD_VEC4S: u32 = 19u;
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
fn sft_rt_parent_basis(base: u32, parent_j: u32) -> mat3x3<f32> {
    let m = palettes[base + parent_j];
    return mat3x3<f32>(normalize(m[0].xyz), normalize(m[1].xyz), normalize(m[2].xyz));
}

// Soft-tissue vertex displacement for RT poses (mirrors object.wgsl).
fn sft_rt_anatomical_layers(
    has_classic: bool,
    dom_z: u32,
    dom_ez: u32,
    rad_dir: vec3<f32>,
    bias_dir: vec3<f32>,
    backing: f32,
    zr: f32,
    r_dist: f32,
) -> vec3<f32> {
    if (has_classic) {
        if (dom_z < 2u) {
            return vec3<f32>(zr * mix(0.32, 0.24, backing), zr * mix(0.62, 0.48, backing), mix(1.05, 1.35, backing));
        } else if (dom_z == 2u) {
            return vec3<f32>(zr * mix(0.28, 0.20, backing), zr * mix(0.58, 0.46, backing), 1.45);
        } else {
            return vec3<f32>(zr * 0.26, zr * mix(0.56, 0.48, backing), 1.30);
        }
    }
    let r_loc = clamp(r_dist, zr * 0.55, zr * 1.65);
    let b_dot = dot(rad_dir, bias_dir);
    if (dom_ez <= 1u) {
        let soft_t = smoothstep(-0.85, 0.85, b_dot);
        return vec3<f32>(r_loc * mix(0.11, 0.28, soft_t), r_loc * mix(0.30, 0.62, soft_t), mix(1.55, 1.15, soft_t));
    } else if (dom_ez == 2u || dom_ez == 3u) {
        return vec3<f32>(min(zr * 0.15, 0.014), min(zr * 0.30, 0.028), 1.65);
    } else if (dom_ez == 4u || dom_ez == 5u) {
        let soft_t = smoothstep(-0.75, 0.70, b_dot);
        return vec3<f32>(min(r_loc * mix(0.08, 0.18, soft_t), 0.010), min(r_loc * mix(0.20, 0.36, soft_t), 0.018), mix(1.75, 1.25, soft_t));
    } else {
        let shin_free = smoothstep(-0.08, 0.48, b_dot);
        return vec3<f32>(r_loc * 0.18 * shin_free, r_loc * 0.56 * shin_free, 1.35);
    }
}

fn sft_rt_compress_flesh(pen: f32, fat_d: f32, bone_d: f32, muscle_k: f32, indent_str: f32) -> vec2<f32> {
    if (bone_d <= 1e-4 || pen <= 0.0) {
        return vec2<f32>(0.0, 0.0);
    }
    let eff = pen * min(indent_str, 2.00);
    let p_exp = clamp(3.6 / max(muscle_k, 0.15), 1.4, 14.0);
    let ratio = eff / bone_d;
    let raw_push = select(bone_d, eff / pow(1.0 + pow(ratio, p_exp), 1.0 / p_exp), ratio < 6.0);
    let push = min(raw_push, bone_d);
    let bone_frac = clamp(push / max(bone_d, 1e-4), 0.0, 1.0);
    let spill = max(push - fat_d * 0.20, 0.0) * (0.20 + 0.26 * smoothstep(0.35, 0.95, bone_frac));
    return vec2<f32>(push, spill);
}

fn sft_rt_smooth_pos(x: f32, k: f32) -> f32 {
    if (k <= 1e-5) {
        return max(x, 0.0);
    }
    if (x <= -k) {
        return 0.0;
    }
    if (x >= k) {
        return x;
    }
    let t = (x + k) / (2.0 * k);
    return k * t * t;
}

fn sft_rt_vec4_comp(v: vec4<f32>, idx: u32) -> f32 {
    return select(select(v.x, v.y, idx == 1u), select(v.z, v.w, idx == 3u), idx >= 2u);
}

fn sft_rt_face_bit_set(m: mat4x4<f32>, sj: u32) -> bool {
    if (sj >= 288u) {
        return false;
    }
    let chunk = sj / 18u;
    let bit = sj - chunk * 18u;
    let col_i = chunk >> 2u;
    let col = select(select(m[0], m[1], col_i == 1u), select(m[2], m[3], col_i == 3u), col_i >= 2u);
    let word = u32(max(sft_rt_vec4_comp(col, chunk & 3u), 0.0) + 0.5);
    return ((word >> bit) & 1u) != 0u;
}

fn sft_rt_face_layers(fz: u32, zr: f32, ear_cant: f32) -> vec3<f32> {
    if (fz <= 1u) {
        return vec3<f32>(zr * 0.22, zr * 0.44, 1.35);
    } else if (fz == 2u) {
        return vec3<f32>(zr * 0.24, zr * 0.40, 1.40);
    } else if (fz == 3u) {
        return vec3<f32>(zr * 0.10, zr * 0.36, 1.95);
    } else {
        let flex_scale = clamp(ear_cant, 0.25, 2.1);
        return vec3<f32>(zr * 0.08 * flex_scale, zr * 0.55 * flex_scale, 1.65);
    }
}

fn sft_rt_apply_tilt(
    skin: mat4x4<f32>,
    p_skel: vec3<f32>,
    local_n: vec3<f32>,
    delta: vec3<f32>,
    tilt_acc: vec3<f32>,
    tilt_w: f32,
    max_w: f32,
) -> mat4x4<f32> {
    if (dot(delta, delta) < 1e-12 && tilt_w < 1e-4) {
        return skin;
    }
    if (tilt_w > 1e-4) {
        let n_lin = mat3x3<f32>(skin[0].xyz, skin[1].xyz, skin[2].xyz);
        let n_raw = n_lin * local_n;
        if (dot(n_raw, n_raw) > 1e-8 && dot(tilt_acc, tilt_acc) > 1e-8) {
            let n0 = normalize(n_raw);
            let n1 = normalize(mix(n0, normalize(tilt_acc), clamp(tilt_w, 0.0, max_w)));
            let c = clamp(dot(n0, n1), -1.0, 1.0);
            if (c < 0.99995 && c > -0.95) {
                let v = cross(n0, n1);
                let s2 = dot(v, v);
                if (s2 > 1e-10) {
                    let k = (1.0 - c) / s2;
                    let rot = mat3x3<f32>(
                        vec3<f32>(c + v.x * v.x * k, v.z + v.x * v.y * k, -v.y + v.x * v.z * k),
                        vec3<f32>(-v.z + v.y * v.x * k, c + v.y * v.y * k, v.x + v.y * v.z * k),
                        vec3<f32>(v.y + v.z * v.x * k, -v.x + v.z * v.y * k, c + v.z * v.z * k),
                    );
                    let t_out = p_skel + delta - rot * (p_skel - skin[3].xyz);
                    return mat4x4<f32>(
                        vec4<f32>(rot * skin[0].xyz, 0.0),
                        vec4<f32>(rot * skin[1].xyz, 0.0),
                        vec4<f32>(rot * skin[2].xyz, 0.0),
                        vec4<f32>(t_out, 1.0),
                    );
                }
            }
        }
    }
    var out_skin = skin;
    out_skin[3] = vec4<f32>(skin[3].xyz + delta, skin[3].w);
    return out_skin;
}

fn soft_tissue_skin_rt(
    flags: vec4<u32>,
    j: vec4<u32>,
    w: vec4<f32>,
    ws: f32,
    pos: vec3<f32>,
    norm: vec3<f32>,
    skin: mat4x4<f32>,
) -> mat4x4<f32> {
    let base = flags.y;
    let st_base = base + AVATAR_SOFT_TISSUE;
    if (st_base + 32u >= arrayLength(&palettes)) {
        return skin;
    }
    let head = palettes[st_base];
    if (head[3][3] != AVATAR_SNOW_MARK) {
        return skin;
    }

    let vol = vec4<u32>(
        u32(head[0].x + 0.5),
        u32(head[0].y + 0.5),
        u32(head[0].z + 0.5),
        u32(head[0].w + 0.5),
    );
    let chest_j = u32(max(head[3].x, 0.0) + 0.5);
    let pelvis_j = u32(max(head[3].y, 0.0) + 0.5);

    let extra_head = palettes[st_base + 10u];
    let extra_mask = u32(max(extra_head[3].w, 0.0) + 0.5);
    let eh0 = vec4<u32>(
        u32(max(extra_head[0].x, 0.0) + 0.5),
        u32(max(extra_head[0].y, 0.0) + 0.5),
        u32(max(extra_head[0].z, 0.0) + 0.5),
        u32(max(extra_head[0].w, 0.0) + 0.5),
    );
    let eh1 = vec4<u32>(
        u32(max(extra_head[1].x, 0.0) + 0.5),
        u32(max(extra_head[1].y, 0.0) + 0.5),
        u32(max(extra_head[1].z, 0.0) + 0.5),
        u32(max(extra_head[1].w, 0.0) + 0.5),
    );
    let eh2 = vec4<u32>(
        u32(max(extra_head[2].x, 0.0) + 0.5),
        u32(max(extra_head[2].y, 0.0) + 0.5),
        u32(max(extra_head[2].z, 0.0) + 0.5),
        u32(max(extra_head[2].w, 0.0) + 0.5),
    );
    let l_handle_j = u32(max(extra_head[3].x, 0.0) + 0.5);
    let r_handle_j = u32(max(extra_head[3].y, 0.0) + 0.5);
    let pelvis_vol_j = u32(max(extra_head[3].z, 0.0) + 0.5);

    let g0 = palettes[st_base + 30u];
    let groin_active = g0[3].z > 0.5;
    let groin_j = u32(max(g0[3].x, 0.0) + 0.5);
    let groin_att_j = u32(max(g0[3].y, 0.0) + 0.5);

    var zw = vec4<f32>(0.0);
    var ew = array<f32, 8>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    var groin_w = 0.0;
    var groin_pelvis_w = 0.0;
    let j_arr = array<u32, 4>(j.x, j.y, j.z, j.w);
    let w_arr = array<f32, 4>(w.x, w.y, w.z, w.w);
    for (var k = 0u; k < 4u; k++) {
        let wk = w_arr[k];
        if (wk <= 0.0) {
            continue;
        }
        let sj = skin_binds[flags.z + j_arr[k]].joint.x;
        if (sj == vol.x) { zw.x += wk; }
        else if (sj == vol.y) { zw.y += wk; }
        else if (sj == vol.z) { zw.z += wk; }
        else if (sj == vol.w) { zw.w += wk; }

        if (extra_mask != 0u) {
            if (sj == eh0.x || sj == eh0.y) { ew[0] += wk; }
            if (sj == eh0.z || sj == eh0.w) { ew[1] += wk; }
            if (sj == l_handle_j || sj == pelvis_j || sj == pelvis_vol_j) { ew[2] += wk; }
            if (sj == r_handle_j || sj == pelvis_j || sj == pelvis_vol_j) { ew[3] += wk; }
            if (sj == eh1.x || sj == eh1.y) { ew[4] += wk; }
            if (sj == eh1.z || sj == eh1.w) { ew[5] += wk; }
            if (sj == eh2.x || sj == eh2.y) { ew[6] += wk; }
            if (sj == eh2.z || sj == eh2.w) { ew[7] += wk; }
        }
        if (groin_active) {
            if (sj == groin_j || (groin_att_j < 65000u && sj == groin_att_j)) { groin_w += wk; }
            if (sj == pelvis_j || sj == pelvis_vol_j) { groin_pelvis_w += wk; }
        }
    }
    let inv_ws = 1.0 / max(ws, 1e-4);
    zw = zw * inv_ws;
    groin_w = groin_w * inv_ws;
    groin_pelvis_w = groin_pelvis_w * inv_ws;
    var ew_sum = 0.0;
    for (var ez = 0u; ez < 8u; ez++) {
        ew[ez] = ew[ez] * inv_ws;
        ew_sum += ew[ez];
    }
    let zw_sum = zw.x + zw.y + zw.z + zw.w;

    // Self-only mGroin (slots +30..+32).
    if (groin_active && groin_w > 1e-3) {
        let g1 = palettes[st_base + 31u];
        let g2 = palettes[st_base + 32u];
        let p_g = (skin * vec4<f32>(pos, 1.0)).xyz;
        let g_base = g0[0].xyz;
        let g_r = max(g0[0].w, 0.015);
        let g_len = max(g0[1].w, 0.045);
        let g_axis = normalize(g0[2].xyz + vec3<f32>(0.0, 0.0, -1e-5));
        let g_elev = clamp(g0[2].w, 0.0, 1.0);
        let g_pri = g1[0].xyz;
        let g_sec = g1[1].xyz;
        let g_indent = g1[1].w;
        let g_pfwd = normalize(g1[2].xyz + vec3<f32>(1e-5, 0.0, 0.0));
        let g_rim = g1[2].w;
        let g_pup = normalize(g1[3].xyz + vec3<f32>(0.0, 0.0, 1e-5));
        let g_modal = g1[3].w;
        let g_headroom = g2[0].x;
        let g_soft = max(g2[0].z, 0.2);
        let g_poiss = g2[0].w;
        let g_rip = g2[1].w;
        let g_mask = smoothstep(0.02, 0.25, groin_w);

        let rel_g = p_g - g_base;
        let s_raw = dot(rel_g, g_axis) / g_len;
        let s = clamp(s_raw, 0.0, 1.35);
        let rad_v = rel_g - g_axis * (s_raw * g_len);
        let rad_l = length(rad_v);
        let rad_dir = select(g_pfwd, rad_v / rad_l, rad_l > 1e-5);
        var g_delta = vec3<f32>(0.0);

        if (g_modal > 1e-4) {
            let pri_ax = dot(g_pri, g_axis);
            let pri_lat = g_pri - g_axis * pri_ax;
            let flex_curve = max(s * s - 0.45 * s, 0.0) * (0.48 - 0.16 * g_elev);
            g_delta += pri_lat * (flex_curve * g_modal * g_mask);
            let ax_strain = clamp(pri_ax / g_len, -0.35, 0.35);
            let bulge = -ax_strain * g_poiss * sin(clamp(s, 0.0, 1.0) * 3.14159) * g_r * 0.85;
            g_delta += (g_axis * (pri_ax * 0.18 * s) + rad_dir * bulge) * (g_modal * g_mask);
        }

        let base_c = g_base - g_pfwd * 0.008 - g_pup * 0.024;
        let base_d = length(p_g - base_c);
        let base_env = exp(-pow(base_d / max(g_r * 1.65, 0.032), 2.0)) * (1.0 - smoothstep(0.18, 0.60, s_raw));
        g_delta += g_sec * (base_env * 0.85 * g_mask);

        var g_tilt_acc = vec3<f32>(0.0);
        var g_tilt_w = 0.0;
        if (g_indent > 1e-4) {
            let g_cap_n = min(u32(max(head[1].x, 0.0) + 0.5), 8u);
            let g_pln_n = min(u32(max(head[1].y, 0.0) + 0.5), 4u);
            let p_cur = p_g + g_delta;
            for (var ci = 0u; ci < 8u; ci++) {
                if (ci >= g_cap_n) { break; }
                let cm = palettes[st_base + 4u + (ci >> 1u)];
                let c0 = (ci & 1u) * 2u;
                let raw_ra = cm[c0].w;
                if (raw_ra < 0.0) { continue; }
                let ca = cm[c0].xyz;
                let cb = cm[c0 + 1u].xyz;
                let ab = cb - ca;
                let tv = clamp(dot(p_cur - ca, ab) / max(dot(ab, ab), 1e-8), 0.0, 1.0);
                let cl = ca + ab * tv;
                let cap_r = mix(raw_ra, abs(cm[c0 + 1u].w), tv);
                let diff = p_cur - cl;
                let dist = length(diff);
                let eff_r = cap_r + 0.0035 * g_soft;
                if (dist < eff_r && dist > 1e-5) {
                    let n = diff / dist;
                    let pen = min((eff_r - dist) * g_indent * g_headroom, g_r * 0.85);
                    g_delta += n * (pen * 0.85 * g_mask);
                    let tang = rad_dir - n * dot(rad_dir, n);
                    let tl = length(tang);
                    if (tl > 1e-4) {
                        g_delta += (tang / tl) * (pen * g_poiss * 0.72 * g_rim * g_mask);
                    }
                    let tw = clamp((pen / g_r) * 0.55 * g_mask, 0.0, 0.55);
                    g_tilt_acc += (-n) * tw;
                    g_tilt_w += tw;
                }
            }
            let p_cur2 = p_g + g_delta;
            let g_bit = 1u << 18u;
            for (var pi = 0u; pi < 4u; pi++) {
                if (pi >= g_pln_n) { break; }
                let pm = palettes[st_base + select(3u, 19u, pi >= 2u)];
                let pcol = (pi & 1u) * 2u;
                let pt = pm[pcol].xyz;
                let disk_r = pm[pcol].w;
                let pn = pm[pcol + 1u].xyz;
                let p_zmask = u32(max(pm[pcol + 1u].w, 0.0) + 0.5);
                if ((p_zmask & g_bit) == 0u) { continue; }
                let rel_p = p_cur2 - pt;
                let sd = dot(rel_p, pn);
                let tang = rel_p - pn * sd;
                let tl = length(tang);
                if (tl < disk_r && sd < 0.003 * g_soft) {
                    let fade = 1.0 - smoothstep(disk_r * 0.65, disk_r, tl);
                    let pen = min((0.003 * g_soft - sd) * g_indent * g_headroom, g_r * 0.85);
                    g_delta += pn * (pen * 0.88 * fade * g_mask);
                    if (tl > 1e-4) {
                        g_delta += (tang / tl) * (pen * g_poiss * 0.68 * g_rim * fade * g_mask);
                    }
                    let tw = clamp((pen / g_r) * 0.50 * fade * g_mask, 0.0, 0.50);
                    g_tilt_acc += (-pn) * tw;
                    g_tilt_w += tw;
                }
            }
        }

        if (g_rip > 1e-4) {
            let wm = palettes[st_base + 8u];
            let p_gw = p_g + g_delta;
            for (var wi = 0u; wi < 2u; wi++) {
                let w0 = wm[wi * 2u];
                let w1 = wm[wi * 2u + 1u];
                let amp2 = dot(w1.xyz, w1.xyz);
                if (amp2 < 1e-10) { continue; }
                let amp = min(sqrt(amp2), 0.026);
                let wn = w1.xyz * inverseSqrt(amp2);
                let w_rad = clamp(w0.w, 0.018, 0.065);
                let rel_w = p_gw - w0.xyz;
                let u = length(rel_w) / w_rad;
                if (u < 2.6) {
                    let env = exp(-u * u * 1.05);
                    let arg = u * 4.6 - w1.w;
                    let osc = cos(arg);
                    g_delta += wn * (amp * env * osc * g_mask);
                    let rt = rel_w - wn * dot(rel_w, wn);
                    let rtl = length(rt);
                    if (rtl > 1e-4) {
                        let slope = clamp((amp * env * (-2.1 * u * osc - 4.6 * sin(arg)) / w_rad) * 1.3, -0.75, 0.75);
                        let tw = clamp(abs(slope) * 0.65 * g_mask, 0.0, 0.50);
                        g_tilt_acc += normalize((-wn) + (rt / rtl) * slope) * tw;
                        g_tilt_w += tw;
                    }
                }
            }
        }

        let max_gd = g_r * 1.65;
        let gd_l = length(g_delta);
        g_delta = select(g_delta, g_delta * (max_gd / gd_l), gd_l > max_gd);
        return sft_rt_apply_tilt(skin, p_g, norm, g_delta, g_tilt_acc, g_tilt_w, 0.55);
    }

    let groin_pelvis_fallback = groin_active && groin_pelvis_w > 0.25 && groin_w <= 1e-3;
    if (zw_sum < 1e-3 && ew_sum < 1e-3 && !groin_pelvis_fallback) {
        // Facial zones (slots +20..+29).
        let face_meta = palettes[st_base + 22u];
        let face_mask = u32(max(face_meta[1].w, 0.0) + 0.5);
        if (face_mask == 0u) {
            return skin;
        }
        let face_lock_m = palettes[st_base + 20u];
        let face_allow_m = palettes[st_base + 21u];
        let ear1_l_j = u32(max(face_meta[3].x, 0.0) + 0.5);
        let ear2_l_j = u32(max(face_meta[3].y, 0.0) + 0.5);
        let ear1_r_j = u32(max(face_meta[3].z, 0.0) + 0.5);
        let ear2_r_j = u32(max(face_meta[3].w, 0.0) + 0.5);

        var lock_w = 0.0;
        var allow_w = 0.0;
        var ear_l_w = 0.0;
        var ear_r_w = 0.0;
        for (var k = 0u; k < 4u; k++) {
            let wk = w_arr[k];
            if (wk <= 0.0) {
                continue;
            }
            let sj = skin_binds[flags.z + j_arr[k]].joint.x;
            if (sft_rt_face_bit_set(face_lock_m, sj)) { lock_w += wk; }
            if (sft_rt_face_bit_set(face_allow_m, sj)) { allow_w += wk; }
            if (sj == ear1_l_j || sj == ear2_l_j) { ear_l_w += wk; }
            if (sj == ear1_r_j || sj == ear2_r_j) { ear_r_w += wk; }
        }
        lock_w = lock_w * inv_ws;
        allow_w = allow_w * inv_ws;
        ear_l_w = ear_l_w * inv_ws;
        ear_r_w = ear_r_w * inv_ws;
        if (lock_w > 0.015 || allow_w < 1e-3) {
            return skin;
        }
        let lock_guard = 1.0 - smoothstep(0.0, 0.015, lock_w);
        let p_f = (skin * vec4<f32>(pos, 1.0)).xyz;
        let eye_l = face_meta[0].xyz;
        let eye_rad = max(face_meta[0].w, 0.020);
        let eye_r = face_meta[1].xyz;
        let skull_c = face_meta[2].xyz;
        let skull_r = max(face_meta[2].w, 0.062);
        let eye_guard = smoothstep(eye_rad, eye_rad + 0.016, min(length(p_f - eye_l), length(p_f - eye_r)));

        let f_frame = palettes[st_base + 23u];
        let head_fwd = f_frame[0].xyz;
        let head_up = f_frame[1].xyz;
        let lip_press = f_frame[1].w;
        let lip_mid = f_frame[2].xyz;
        let lip_puff = f_frame[2].w;
        let lip_up = f_frame[3].xyz;

        var f_delta = vec3<f32>(0.0);
        var dom_fz = 0u;
        var dom_f_mask = 0.0;
        var dom_f_r = 0.025;
        var dom_f_out = head_fwd;
        var dom_f_ear_cant = 1.0;
        var dom_f_scale = 1.0;
        let ear_any = ear_l_w + ear_r_w;

        for (var fz = 0u; fz < 2u; fz++) {
            if ((face_mask & (1u << fz)) == 0u || ear_any > 0.25 || eye_guard < 1e-3) { continue; }
            let fm = palettes[st_base + 24u + fz];
            let zc = fm[0].xyz;
            let zr = max(fm[0].w, 0.022);
            let d = length(p_f - zc);
            let u = d / (zr * 1.48);
            if (u < 1.0) {
                let w_c = (1.0 - smoothstep(0.22, 1.0, u)) * allow_w * lock_guard * eye_guard;
                f_delta += fm[2].xyz * w_c;
                let out_c = normalize(p_f - fm[1].xyz + vec3<f32>(1e-5, 0.0, 0.0));
                let squish = clamp(fm[2].w, 0.0, 2.4);
                if (squish > 1e-4) {
                    var spill_c = out_c - head_up * max(dot(out_c, head_up), 0.0);
                    if (dot(spill_c, spill_c) > 1e-6) {
                        f_delta += normalize(spill_c) * (squish * zr * 0.14 * w_c);
                    }
                }
                if (w_c > dom_f_mask) { dom_fz = fz; dom_f_mask = w_c; dom_f_r = zr; dom_f_out = out_c; dom_f_scale = clamp(fm[3].w, 0.35, 2.6); }
            }
        }

        var f_tilt = vec3<f32>(0.0);
        var f_tilt_w = 0.0;
        if ((face_mask & 4u) != 0u && ear_any <= 0.20 && eye_guard > 1e-3) {
            let fm = palettes[st_base + 26u];
            let pa = fm[0].xyz;
            let pb = fm[1].xyz;
            let zr = max(fm[0].w, 0.013);
            let ab = pb - pa;
            let t_s = clamp(dot(p_f - pa, ab) / max(dot(ab, ab), 1e-7), 0.0, 1.0);
            let d = length(p_f - (pa + ab * t_s));
            if (d < zr * 1.75) {
                let corner_w = smoothstep(0.0, 0.20, t_s) * smoothstep(1.0, 0.80, t_s);
                let w_l = (1.0 - smoothstep(0.35, 1.75, d / zr)) * (0.25 + 0.75 * corner_w) * allow_w * lock_guard * eye_guard;
                f_delta += fm[2].xyz * w_l;
                if (lip_press > 1e-4 && lip_puff > 1e-4) {
                    let sd_seal = dot(p_f - lip_mid, lip_up);
                    let lip_side = select(-1.0, 1.0, sd_seal >= 0.0);
                    let seal_band = exp(-(sd_seal / 0.011) * (sd_seal / 0.011));
                    let pw = lip_press * lip_puff * seal_band * corner_w * w_l;
                    f_delta += lip_up * (lip_side * 0.0040 * pw) + head_fwd * (0.0030 * pw);
                    let tw_l = clamp(pw * 0.45, 0.0, 0.42);
                    f_tilt += normalize(head_fwd + lip_up * (lip_side * 0.35)) * tw_l;
                    f_tilt_w += tw_l;
                }
                if (w_l > dom_f_mask) { dom_fz = 2u; dom_f_mask = w_l; dom_f_r = zr; dom_f_out = head_fwd; dom_f_scale = clamp(fm[3].w, 0.35, 2.6); }
            }
        }

        if ((face_mask & 8u) != 0u && ear_any <= 0.20 && eye_guard > 1e-3) {
            let fm = palettes[st_base + 27u];
            let pa = fm[0].xyz;
            let pb = fm[1].xyz;
            let zr = max(fm[0].w, 0.013);
            let ab = pb - pa;
            let t_n = clamp(dot(p_f - pa, ab) / max(dot(ab, ab), 1e-7), 0.0, 1.45);
            let bridge_free = smoothstep(0.10, 0.45, t_n);
            let d = length(p_f - (pa + ab * min(t_n, 1.15)));
            if (d < zr * 1.55 && bridge_free > 1e-3) {
                let w_n = (1.0 - smoothstep(0.28, 1.55, d / zr)) * bridge_free * allow_w * lock_guard * eye_guard;
                f_delta += fm[2].xyz * ((0.45 + 0.55 * min(t_n, 1.2)) * w_n);
                if (w_n > dom_f_mask) {
                    dom_fz = 3u;
                    dom_f_mask = w_n;
                    dom_f_r = zr;
                    dom_f_out = normalize(fm[3].xyz + vec3<f32>(1e-5, 0.0, 0.0));
                    dom_f_scale = clamp(fm[3].w, 0.35, 2.6);
                }
            }
        }

        for (var fz = 4u; fz < 6u; fz++) {
            if ((face_mask & (1u << fz)) == 0u) { continue; }
            let ew_ear = select(ear_r_w, ear_l_w, fz == 4u);
            if (ew_ear < 0.02) { continue; }
            let fm = palettes[st_base + 24u + fz];
            let root_e = fm[0].xyz;
            let ear_len = max(fm[0].w, 0.030);
            let ear_axis = fm[1].xyz;
            let ear_rad = max(fm[1].w, 0.020);
            let t_e = clamp(dot(p_f - root_e, ear_axis) / ear_len, 0.0, 2.8);
            let root_weld = smoothstep(0.06, 0.30, t_e);
            if (root_weld < 1e-3) { continue; }
            let cant = root_weld * min(0.55 + 0.45 * t_e * t_e, 2.35);
            let w_e = smoothstep(0.02, 0.28, ew_ear) * lock_guard * root_weld;
            f_delta += fm[2].xyz * (cant * smoothstep(0.02, 0.28, ew_ear) * lock_guard);
            if (w_e > dom_f_mask) {
                dom_fz = fz;
                dom_f_mask = w_e;
                dom_f_r = ear_rad;
                dom_f_out = normalize(fm[3].xyz + vec3<f32>(1e-5, 0.0, 0.0));
                dom_f_ear_cant = cant;
                dom_f_scale = clamp(fm[3].w, 0.35, 2.6);
            }
        }

        let f_cap_count = min(u32(max(head[1].x, 0.0) + 0.5), 8u);
        let f_plane_count = min(u32(max(head[1].y, 0.0) + 0.5), 4u);
        let f_indent_str = head[1].z;
        let f_poisson = head[2].x;
        let f_softness = head[2].y;
        let f_rim_scale = head[2].z;

        if (dom_f_mask > 1e-3 && f_indent_str > 1e-4) {
            let f_layer_boost = mix(1.0, dom_f_scale, 0.35);
            let layers_raw = sft_rt_face_layers(dom_fz, dom_f_r, dom_f_ear_cant);
            let layers = vec3<f32>(
                layers_raw.x * f_layer_boost,
                min(layers_raw.y * f_layer_boost, dom_f_r * 0.82),
                layers_raw.z,
            );
            let f_eff_indent = f_indent_str * dom_f_scale;
            let spill_g = (0.24 + 0.34 * f_poisson) * clamp(f_rim_scale, 0.0, 2.0) * f_layer_boost;
            let p_f_cur = p_f + f_delta;
            for (var k = 0u; k < 8u; k++) {
                if (k >= f_cap_count) { break; }
                let cm = palettes[st_base + 4u + (k >> 1u)];
                let c0 = (k & 1u) * 2u;
                let raw_ra = cm[c0].w;
                if (raw_ra < 0.0) { continue; }
                let a = cm[c0].xyz;
                let b = cm[c0 + 1u].xyz;
                let ab = b - a;
                let tv = clamp(dot(p_f_cur - a, ab) / max(dot(ab, ab), 1e-8), 0.0, 1.0);
                let cl = a + ab * tv;
                let cap_r = mix(raw_ra, abs(cm[c0 + 1u].w), tv);
                let diff = p_f_cur - cl;
                let dist = length(diff);
                let eff_r = cap_r + 0.0022 * f_softness;
                if (dist < eff_r && dist > 1e-5) {
                    let n = diff / dist;
                    let comp = sft_rt_compress_flesh(eff_r - dist, layers.x, layers.y, layers.z, f_eff_indent);
                    f_delta += n * (comp.x * dom_f_mask);
                    if (comp.y > 1e-5) {
                        var tang_f = dom_f_out - n * dot(dom_f_out, n);
                        if (dom_fz <= 1u) { tang_f -= head_up * max(dot(tang_f, head_up), 0.0); }
                        let tl = length(tang_f);
                        if (tl > 1e-4) {
                            f_delta += (tang_f / tl) * (min(comp.y, dom_f_r * 0.55) * spill_g * dom_f_mask);
                        }
                    }
                    let tw_f = clamp((comp.x / max(dom_f_r, 0.015)) * 0.85 * dom_f_mask, 0.0, 0.55);
                    f_tilt += (-n) * tw_f;
                    f_tilt_w += tw_f;
                }
            }
            if (f_plane_count > 0u) {
                let p_f2 = p_f + f_delta;
                let f_zone_bit = 1u << (12u + dom_fz);
                for (var pi = 0u; pi < 4u; pi++) {
                    if (pi >= f_plane_count) { break; }
                    let pm = palettes[st_base + select(3u, 19u, pi >= 2u)];
                    let pcol = (pi & 1u) * 2u;
                    let pt = pm[pcol].xyz;
                    let disk_r = pm[pcol].w;
                    let n = pm[pcol + 1u].xyz;
                    let p_zmask = u32(max(pm[pcol + 1u].w, 0.0) + 0.5);
                    if ((p_zmask & f_zone_bit) == 0u) { continue; }
                    let rel = p_f2 - pt;
                    let sd = dot(rel, n);
                    let tang = rel - n * sd;
                    let t_len = length(tang);
                    if (t_len < disk_r) {
                        let fade = 1.0 - smoothstep(disk_r * 0.65, disk_r, t_len);
                        let soft_m = 0.002 * f_softness;
                        if (sd < soft_m) {
                            let comp = sft_rt_compress_flesh(soft_m - sd, layers.x, layers.y, layers.z, f_eff_indent);
                            f_delta += n * (comp.x * fade * dom_f_mask);
                            if (comp.y > 1e-5 && t_len > 1e-4) {
                                var td = tang / t_len;
                                if (dom_fz <= 1u) { td -= head_up * max(dot(td, head_up), 0.0); }
                                if (dot(td, td) > 1e-6) {
                                    f_delta += normalize(td) * (min(comp.y, dom_f_r * 0.55) * spill_g * fade * dom_f_mask);
                                }
                            }
                            let tw_p = clamp((comp.x / max(dom_f_r, 0.015)) * 0.80 * fade * dom_f_mask, 0.0, 0.55);
                            f_tilt += (-n) * tw_p;
                            f_tilt_w += tw_p;
                        }
                    }
                }
            }
        }

        if (dom_f_mask > 1e-3 && dom_fz < 4u && eye_guard > 1e-3) {
            let wm = palettes[st_base + 8u];
            let p_fw = p_f + f_delta;
            for (var wi = 0u; wi < 2u; wi++) {
                let w0 = wm[wi * 2u];
                let w1 = wm[wi * 2u + 1u];
                let amp2 = dot(w1.xyz, w1.xyz);
                if (amp2 < 1e-10) { continue; }
                let amp = min(sqrt(amp2), 0.024);
                let wn = w1.xyz * inverseSqrt(amp2);
                let w_rad = clamp(w0.w, 0.014, 0.045);
                let u = length(p_fw - w0.xyz) / w_rad;
                if (u < 2.4) {
                    f_delta += wn * (amp * exp(-u * u * 1.15) * cos(u * 4.6 - w1.w) * dom_f_mask * eye_guard);
                }
            }
        }

        if (dom_fz >= 4u) {
            let from_skull = (p_f + f_delta) - skull_c;
            let ds = length(from_skull);
            if (ds < skull_r && ds > 1e-4) {
                f_delta += (from_skull / ds) * (skull_r - ds);
            }
        }

        return sft_rt_apply_tilt(skin, p_f, norm, f_delta, f_tilt, f_tilt_w, 0.45);
    }

    let cap_count = min(u32(max(head[1].x, 0.0) + 0.5), 8u);
    let plane_count = min(u32(max(head[1].y, 0.0) + 0.5), 4u);
    let indent_str = head[1].z;
    let modal_str = head[1].w;
    let poisson = head[2].x;
    var tilt_accum = vec3<f32>(0.0);
    var tilt_weight = 0.0;
    let softness = head[2].y;
    let rim_bulge_scale = head[2].z;
    let valid_mask = u32(max(head[2].w, 0.0) + 0.5);
    let free_push = head[3].z;

    let centers = palettes[st_base + 1u];
    let modes = palettes[st_base + 2u];
    let glute = palettes[st_base + 9u];
    let p_skel = (skin * vec4<f32>(pos, 1.0)).xyz;
    var delta = vec3<f32>(0.0);

    var dom_z = 0u;
    var dom_w = zw.x;
    if (zw.y > dom_w) { dom_z = 1u; dom_w = zw.y; }
    if (zw.z > dom_w) { dom_z = 2u; dom_w = zw.z; }
    if (zw.w > dom_w) { dom_z = 3u; dom_w = zw.w; }

    let chest_rot = sft_rt_parent_basis(base, chest_j);
    let pelvis_rot = sft_rt_parent_basis(base, pelvis_j);

    let glute_l_c = glute[0].xyz;
    let glute_r = max(glute[0].w, 0.045);
    let glute_r_c = glute[1].xyz;
    let glute_mid_half = max(glute[1].w, 0.025);
    let glute_diff = glute[2].xyz;
    let glute_active = glute[2].w > 0.5 && (valid_mask & 4u) != 0u;
    let glute_avg = glute[3].xyz;
    let glute_diff_mode = glute[3].w;

    let butt_w = smoothstep(0.01, 0.22, zw.z);
    var glute_t = 0.5;
    var glute_side = 0.0;
    var glute_tail_keep = 1.0;
    if (glute_active && butt_w > 1e-4) {
        let glute_mid = 0.5 * (glute_l_c + glute_r_c);
        let g_rel = transpose(pelvis_rot) * (p_skel - glute_mid);
        glute_t = smoothstep(-glute_mid_half, glute_mid_half, g_rel.y);
        glute_side = glute_t * 2.0 - 1.0;
        let tail_zone = smoothstep(0.035, 0.095, g_rel.z) * (1.0 - smoothstep(0.025, 0.075, abs(g_rel.y)));
        glute_tail_keep = 1.0 - 0.85 * tail_zone;
        let rear_mask = smoothstep(0.06, -0.02, g_rel.x);
        let cheek_mask = butt_w * glute_tail_keep * (0.35 + 0.65 * rear_mask);
        let sym_comp = max(0.0, butt_w - zw.z) * 0.92 * glute_tail_keep;
        let glute_d = glute_avg * sym_comp + glute_diff * (glute_side * cheek_mask);
        let max_gd = glute_r * 1.45;
        let gd_len = length(glute_d);
        delta += select(glute_d, glute_d * (max_gd / gd_len), gd_len > max_gd);
    }

    let ct_mat = palettes[st_base + 32u];
    let ct_ok = ct_mat[3].w > 0.5;
    let ct_flatness = select(2.00, clamp(ct_mat[2].x, 0.0, 5.0), ct_ok);
    let ct_compliance = select(3.00, clamp(ct_mat[2].y, 0.2, 8.0), ct_ok);
    let ct_bone_depth = select(2.00, clamp(ct_mat[2].z, 0.5, 5.0), ct_ok);
    let ct_lat_spread = select(0.90, clamp(ct_mat[2].w, 0.0, 5.0), ct_ok);
    let ct_joint_reach = select(1.00, clamp(ct_mat[3].x, 0.0, 2.0), ct_ok);
    let ct_collar_sup = select(1.00, clamp(ct_mat[3].y, 0.0, 2.0), ct_ok);

    var dom_ez = 0u;
    var dom_ez_mask = 0.0;
    var dom_ez_contact_mask = 0.0;
    var dom_ez_wave_mask = 0.0;
    var dom_ez_c = vec3<f32>(0.0);
    var dom_ez_r = 0.065;
    var dom_ez_pa = vec3<f32>(0.0);
    var dom_ez_pb = vec3<f32>(0.0);
    var dom_ez_back = vec3<f32>(0.0, 0.0, 1.0);
    var dom_ez_bias = vec3<f32>(-1.0, 0.0, 0.0);
    var dom_ez_rlen = 0.065;
    var dom_ez_t = 0.5;
    var dom_ez_cstr = 1.0;
    var dom_ez_is_limb = false;

    if (extra_mask != 0u && ew_sum >= 1e-3) {
        for (var ez = 0u; ez < 8u; ez++) {
            let we = ew[ez];
            if (we < 1e-3 || (extra_mask & (1u << ez)) == 0u) {
                continue;
            }
            let em = palettes[st_base + 11u + ez];
            let pa = em[0].xyz;
            let zr = max(em[0].w, 0.038);
            let pb = em[1].xyz;
            let side = em[1].w;
            let edisp = em[2].xyz;
            let squish = clamp(em[2].w, 0.0, 1.0);
            let bias_dir = em[3].xyz;
            let ez_cstr = select(1.0, clamp(em[3].w, 0.0, 2.0), ct_ok);

            var mask = 0.0;
            var w_mask = 0.0;
            var zc = pa;
            var rad_dir = bias_dir;
            var is_limb = true;
            var c_mask = 0.0;
            var t_seg_clamped = 0.5;
            var ed = vec3<f32>(0.0);

            if (ez == 2u || ez == 3u) {
                is_limb = false;
                let rel_p = p_skel - pa;
                let d_flank = length(rel_p);
                let pl = transpose(pelvis_rot) * rel_p;
                let lat_side = smoothstep(-0.025, 0.045, pl.y * side);
                let r_env = 1.0 - smoothstep(zr * 0.45, zr * 1.45, d_flank);
                let core_fade = 1.0 - 0.65 * clamp(zw.z + zw.w, 0.0, 1.0);
                let tail_guard = 1.0 - 0.90 * smoothstep(0.03, 0.09, pl.z) * smoothstep(-0.01, -0.06, pl.x);
                mask = smoothstep(0.05, 0.35, we) * lat_side * r_env * core_fade * tail_guard;
                c_mask = mask;
                w_mask = mask;
                rad_dir = select(bias_dir, normalize(rel_p), d_flank > 1e-4);
                if (mask > 1e-4) {
                    let c_rad = dot(edisp, rad_dir);
                    let d_tang = edisp - rad_dir * c_rad;
                    let rad_resp = select(c_rad * 0.42, c_rad * 0.85, c_rad < 0.0);
                    ed = (d_tang * 0.88 + rad_dir * rad_resp) * mask;
                }
            } else {
                let ab = pb - pa;
                let ab2 = max(dot(ab, ab), 1e-6);
                let ab_len = sqrt(ab2);
                let axis_u = ab / ab_len;
                let t_seg = dot(p_skel - pa, ab) / ab2;
                let jr_base = clamp(ct_joint_reach, 0.0, 1.0);
                let jr_over = max(ct_joint_reach - 1.0, 0.0);
                let t_pad = 0.16 * jr_over;
                if (t_seg <= 0.002 - t_pad || t_seg >= 0.998 + t_pad) {
                    continue;
                }
                t_seg_clamped = clamp(t_seg, 0.0, 1.0);

                var t_min = 0.08;
                var t_max = 0.90;
                var skew = 0.84;
                let c_lo0 = mix(0.14, 0.005, jr_base) - 0.15 * jr_over;
                let c_lo1 = mix(0.32, 0.06, jr_base) - 0.12 * jr_over;
                let c_hi0 = mix(0.68, 0.94, jr_base) + 0.12 * jr_over;
                let c_hi1 = mix(0.86, 0.995, jr_base) + 0.15 * jr_over;
                var c_t_env = smoothstep(c_lo0, c_lo1, t_seg) * (1.0 - smoothstep(c_hi0, c_hi1, t_seg));
                if (ez == 4u || ez == 5u) {
                    t_min = 0.14;
                    t_max = 0.88;
                    skew = 0.92;
                    let arm_pull = 1.0 - jr_over;
                    c_t_env = smoothstep(c_lo0 + 0.015 * arm_pull, c_lo1 + 0.03 * arm_pull, t_seg)
                        * (1.0 - smoothstep(c_hi0 - 0.02 * arm_pull, c_hi1 - 0.005 * arm_pull, t_seg));
                } else if (ez >= 6u) {
                    t_min = 0.10;
                    t_max = 0.83;
                    skew = 0.78;
                    let calf_pull = 1.0 - jr_over;
                    c_t_env = smoothstep(c_lo0, c_lo1, t_seg)
                        * (1.0 - smoothstep(c_hi0 - 0.06 * calf_pull, c_hi1 - 0.04 * calf_pull, t_seg));
                }
                let u_t = clamp((t_seg - t_min) / (t_max - t_min), 0.0, 1.0);
                let in_bell = u_t > 1e-4 && u_t < 0.9999;
                let w_bell = pow(max(u_t, 1e-4), skew);
                let s_bell = sin(3.14159265 * w_bell);
                let t_env = select(0.0, s_bell * s_bell, in_bell);
                let bell_deriv = select(0.0, sin(6.28318530 * w_bell), in_bell);
                if (t_env <= 1e-4 && c_t_env <= 1e-4) {
                    continue;
                }

                zc = pa + ab * t_seg_clamped;
                let rv = p_skel - zc;
                let rlen = length(rv);
                rad_dir = select(bias_dir, rv / rlen, rlen > 1e-4);
                let r_env = 1.0 - smoothstep(zr * 1.55, zr * 2.75, rlen);
                let depth_scale = clamp(rlen / zr, 0.55, 1.35);

                let b_dot = dot(rad_dir, bias_dir);
                var anat = 1.0;
                var c_anat = 1.0;
                var wave_anat = 1.0;
                if (ez <= 1u) {
                    anat = mix(0.42, 1.12, smoothstep(-0.85, 0.85, b_dot));
                    c_anat = 1.0;
                    wave_anat = mix(0.55, 1.10, smoothstep(-0.85, 0.75, b_dot));
                } else if (ez == 4u || ez == 5u) {
                    anat = mix(0.28, 1.05, smoothstep(-0.75, 0.70, b_dot));
                    c_anat = 1.0;
                    wave_anat = mix(0.42, 1.05, smoothstep(-0.75, 0.65, b_dot));
                } else {
                    anat = smoothstep(-0.10, 0.55, b_dot);
                    c_anat = smoothstep(-0.25, 0.25, b_dot);
                    wave_anat = smoothstep(-0.08, 0.45, b_dot);
                }

                let w_joint = smoothstep(0.05, 0.35, we);
                mask = w_joint * t_env * r_env * anat * depth_scale;
                c_mask = w_joint * c_t_env * r_env * c_anat;
                w_mask = w_joint * t_env * r_env * wave_anat;

                if (mask > 1e-4) {
                    let d_ax = dot(edisp, axis_u);
                    let ax_shift = axis_u * (d_ax * mask);
                    let pear_bulge = rad_dir * (-d_ax * bell_deriv * (0.28 + 0.35 * poisson) * mask);

                    let d_perp = edisp - axis_u * d_ax;
                    let dp_len = length(d_perp);
                    var trans_d = vec3<f32>(0.0);
                    if (dp_len > 1e-6) {
                        let c_rad = dot(d_perp, rad_dir);
                        let d_theta = d_perp - rad_dir * c_rad;
                        let cos_p = clamp(c_rad / dp_len, -1.0, 1.0);
                        let sin2_p = max(0.0, 1.0 - cos_p * cos_p);
                        let rad_in = max(c_rad * 0.92, -rlen * 0.38);
                        let rad_comp = select(c_rad * 0.20, rad_in, c_rad < 0.0);
                        let flank_bulge = dp_len * sin2_p * (0.28 + 0.42 * poisson);
                        trans_d = (rad_dir * (rad_comp + flank_bulge) + d_theta * 0.48) * mask;
                    }

                    ed = ax_shift + pear_bulge + trans_d;

                    if (squish > 1e-3) {
                        let perp_r = rad_dir - axis_u * dot(rad_dir, axis_u);
                        let pr_len = length(perp_r);
                        if (pr_len > 1e-4) {
                            let spread_dir = perp_r / pr_len;
                            let dp_n = select(vec3<f32>(0.0, 0.0, 1.0), d_perp / dp_len, dp_len > 1e-4);
                            let orth = max(0.0, 1.0 - abs(dot(spread_dir, dp_n)));
                            ed += spread_dir * (zr * 0.26 * squish * orth * mask * (0.45 + 0.55 * poisson));
                        }
                    }
                }
            }

            if (mask > 1e-4 || c_mask > 1e-4 || w_mask > 1e-4) {
                let max_ed = zr * 1.25;
                let ed_l = length(ed);
                delta += select(ed, ed * (max_ed / ed_l), ed_l > max_ed);

                if (max(max(mask, c_mask), w_mask) > max(max(dom_ez_mask, dom_ez_contact_mask), dom_ez_wave_mask)) {
                    dom_ez = ez;
                    dom_ez_mask = mask;
                    dom_ez_contact_mask = c_mask;
                    dom_ez_wave_mask = w_mask;
                    dom_ez_c = zc;
                    dom_ez_r = zr;
                    dom_ez_pa = pa;
                    dom_ez_pb = pb;
                    dom_ez_back = -rad_dir;
                    dom_ez_bias = bias_dir;
                    dom_ez_rlen = length(p_skel - zc);
                    dom_ez_t = t_seg_clamped;
                    dom_ez_cstr = ez_cstr;
                    dom_ez_is_limb = is_limb;
                }
            }
        }
    }
    if (modal_str > 1e-4 && zw_sum >= 1e-3) {
        let zw_arr = array<f32, 4>(zw.x, zw.y, zw.z, zw.w);
        for (var z = 0u; z < 4u; z++) {
            var wz = zw_arr[z];
            if (z == 2u && glute_active) {
                wz = max(wz, butt_w * 0.90) * glute_tail_keep;
            }
            if (wz < 1e-3 || (valid_mask & (1u << z)) == 0u) {
                continue;
            }
            var zc = centers[z].xyz;
            var zr = max(centers[z].w, 0.035);
            var mv = modes[z];
            if (z == 2u && glute_active) {
                zc = mix(glute_r_c, glute_l_c, glute_t);
                zr = glute_r;
                mv = vec4<f32>(
                    clamp(mv.x + glute_side * glute_diff_mode, -1.25, 1.25),
                    clamp(mv.y + glute_side * glute_diff_mode * 0.75, -1.25, 1.25),
                    mv.z,
                    mv.w,
                );
            }
            if (dot(mv, mv) < 1e-8) {
                continue;
            }
            var rot = pelvis_rot;
            if (z < 2u) { rot = chest_rot; }
            let q = (transpose(rot) * (p_skel - zc)) / zr;
            let fwd = select(q.x, -q.x, z == 2u);
            let apex = clamp(fwd * 0.65 + 0.35, 0.0, 1.4);
            let apex2 = apex * apex;

            let phi_droop = vec3<f32>(0.22 * apex * clamp(-q.z, 0.0, 1.2), 0.0, -0.85 * apex2);
            let phi_lag = vec3<f32>(0.18 * q.z * apex, 0.0, 0.90 * apex2);
            let r_fall = clamp(1.0 - 0.35 * dot(q, q), 0.0, 1.0);
            let phi_bulge = vec3<f32>(0.0, q.y, q.z) * (0.45 * r_fall);
            let phi_sway = vec3<f32>(0.0, 0.80 * apex2, -0.18 * q.y * apex);

            let mode_gain = select(0.16, 0.28, z == 2u);
            let local_d = (phi_droop * mv.x + phi_lag * mv.y + phi_bulge * mv.z + phi_sway * mv.w)
                * (wz * modal_str * zr * mode_gain);
            let max_d = zr * (0.35 + 0.35 * clamp(modal_str - 1.0, 0.0, 2.0));
            let l_len = length(local_d);
            let clamped = select(local_d, local_d * (max_d / l_len), l_len > max_d);
            delta += rot * clamped;
        }
    }

    let has_classic = zw_sum >= 1e-3 && (valid_mask & (1u << dom_z)) != 0u;
    let has_extra = max(dom_ez_mask, dom_ez_contact_mask) >= 1e-3;
    if (indent_str > 1e-4 && (cap_count > 0u || plane_count > 0u) && (has_classic || has_extra)) {
        var classic_mask = 0.0;
        var c_zc = vec3<f32>(0.0);
        var c_zr = 0.05;
        var c_back = vec3<f32>(-1.0, 0.0, 0.0);
        if (has_classic) {
            let eff_zw_sum = select(zw_sum, max(zw_sum, butt_w), dom_z == 2u && glute_active);
            classic_mask = smoothstep(0.03, 0.35, eff_zw_sum) * select(1.0, glute_tail_keep, dom_z == 2u && glute_active);
            c_zc = select(centers[dom_z].xyz, mix(glute_r_c, glute_l_c, glute_t), dom_z == 2u && glute_active);
            c_zr = max(select(centers[dom_z].w, glute_r, dom_z == 2u && glute_active), 0.035);
            let dom_parent_j = select(pelvis_j, chest_j, dom_z < 2u);
            let dom_rot = sft_rt_parent_basis(base, dom_parent_j);
            c_back = -dom_rot[0];
            if (dom_z == 2u) {
                c_back = normalize(dom_rot[0] * 0.78 + dom_rot[2] * 0.62);
            }
        }
        let extra_mask = select(0.0, dom_ez_contact_mask, has_extra);
        let e_zc = dom_ez_c;
        let e_zr = max(dom_ez_r, 0.038);
        let e_back = dom_ez_back;

        let indent_mask = max(classic_mask, extra_mask);
        let classic_w = select(
            select(0.0, 1.0, has_classic && !has_extra),
            classic_mask / max(classic_mask + extra_mask, 1e-4),
            classic_mask + extra_mask > 1e-4,
        );
        let zc = mix(e_zc, c_zc, classic_w);
        let zr = mix(e_zr, c_zr, classic_w);
        let back_dir = normalize(mix(e_back, c_back, classic_w) + vec3<f32>(1e-5, 0.0, 0.0));
        let zone_bit = select(0u, 1u << dom_z, classic_mask > 0.05)
            | select(0u, 1u << (4u + dom_ez), extra_mask > 0.05);
        let use_self_cap_guard = dom_ez_is_limb && extra_mask > 0.02;

        let p_cur = p_skel + delta;
        let rel_z = p_cur - zc;
        let rel_z_len = length(rel_z);
        let out_dir = select(vec3<f32>(1.0, 0.0, 0.0), rel_z / rel_z_len, rel_z_len > 1e-4);

        let rim_w = max(0.030, zr * 0.68);
        let bulge_gain = (0.28 + 0.38 * poisson) * clamp(indent_str, 0.0, 1.8) * rim_bulge_scale;
        let spill_gain = (0.30 + 0.42 * poisson) * clamp(rim_bulge_scale, 0.0, 2.5);
        let own_ab = dom_ez_pb - dom_ez_pa;
        let own_ab2 = max(dot(own_ab, own_ab), 1e-6);
        let own_axis = own_ab * inverseSqrt(own_ab2);
        let vert_rad_dir = normalize(mix(-dom_ez_back, out_dir, classic_w) + vec3<f32>(1e-5, 0.0, 0.0));
        let vert_rlen = mix(dom_ez_rlen, rel_z_len, classic_w);

        let cstr_pack = u32(max(ct_mat[3].z, 0.0) + 0.5);
        let cstr_chest = select(1.0, f32(cstr_pack & 255u) * 0.01, ct_ok);
        let cstr_butt = select(1.0, f32((cstr_pack >> 8u) & 255u) * 0.01, ct_ok);
        let cstr_belly = select(1.0, f32((cstr_pack >> 16u) & 255u) * 0.01, ct_ok);
        let classic_cstr = select(select(cstr_chest, cstr_butt, dom_z == 2u), cstr_belly, dom_z == 3u);
        let zone_cstr = mix(dom_ez_cstr, classic_cstr, classic_w);
        let c_indent_mask = indent_mask * clamp(zone_cstr, 0.0, 1.0);
        let z_over = max(zone_cstr - 1.0, 0.0);
        let c_pen_boost = 1.0 + z_over * 0.65;
        let c_bone_boost = 1.0 + z_over * 0.55;

        let belly_rel_p = transpose(pelvis_rot) * (p_cur - centers[3].xyz);
        let rib_t = select(0.0, smoothstep(0.010, 0.088, belly_rel_p.z), has_classic && dom_z == 3u);
        let rib_layer = vec3<f32>(min(c_zr * 0.07, 0.008), min(c_zr * 0.14, 0.016), 2.35);
        let hip_guard = select(0.0, 1.0 - classic_w, dom_ez == 2u || dom_ez == 3u);
        let bony_guard = max(rib_t * classic_w, hip_guard);

        if (c_indent_mask > 1e-4) {
            var cap_push = vec3<f32>(0.0);
            var cap_flank = vec3<f32>(0.0);
            var cap_rim = vec3<f32>(0.0);
            var cap_bone_ref = 0.008;
            for (var k = 0u; k < 8u; k++) {
                if (k >= cap_count) {
                    break;
                }
                let cm = palettes[st_base + 4u + (k >> 1u)];
                let c0 = (k & 1u) * 2u;
                let a = cm[c0].xyz;
                let raw_ra = cm[c0].w;
                if (raw_ra < 0.0 && (classic_w > 0.5 || (dom_ez != 4u && dom_ez != 5u))) {
                    continue;
                }
                let ra = abs(raw_ra);
                let b = cm[c0 + 1u].xyz;
                let raw_rb = cm[c0 + 1u].w;
                let soft_pair = raw_rb < 0.0;
                let rb = abs(raw_rb);

                let ab = b - a;
                let ab2 = max(dot(ab, ab), 1e-8);
                if (use_self_cap_guard) {
                    let cap_mid = 0.5 * (a + b);
                    let cap_axis = ab * inverseSqrt(ab2);
                    let own_t = clamp(dot(cap_mid - dom_ez_pa, own_ab) / own_ab2, 0.0, 1.0);
                    let own_proj = dom_ez_pa + own_ab * own_t;
                    if (length(cap_mid - own_proj) < 0.068 && dot(cap_axis, own_axis) > 0.88) {
                        continue;
                    }
                }
                let tv = clamp(dot(p_cur - a, ab) / ab2, 0.0, 1.0);
                let closest = a + ab * tv;
                let cap_r = mix(ra, rb, tv);
                let diff = p_cur - closest;
                let dist = length(diff);
                let n_rad = select(vec3<f32>(1.0, 0.0, 0.0), diff / dist, dist > 1e-5);

                let tz = clamp(dot(zc - a, ab) / ab2, 0.0, 1.0);
                let cz = a + ab * tz;
                let rz = mix(ra, rb, tz);
                let lobe_diff = zc - cz;
                let lobe_dist = length(lobe_diff);
                let sep_dir = select(n_rad, lobe_diff / lobe_dist, lobe_dist > 1e-4);

                let h_sep = dot(diff, sep_dir);
                let lat_vec = diff - sep_dir * h_sep;
                let lat_d = length(lat_vec);
                let face_w = smoothstep(-0.55, 0.15, dot(out_dir, -sep_dir));

                let backing_est = clamp(dot(sep_dir, back_dir), 0.0, 1.0);
                let soft_margin = (0.0018 + 0.0042 * backing_est) * softness;
                let eff_r = cap_r + soft_margin;
                let axis_align = select(0.0, abs(dot(sep_dir, own_axis)) * (1.0 - classic_w), use_self_cap_guard);
                let side_w = 1.0 - smoothstep(0.78, 0.94, axis_align);

                let mutual_soft = soft_pair;
                let rigid_w = select(1.0, 0.0, mutual_soft);
                let rest_guard = max(rigid_w * 0.85, bony_guard);
                let eff_flatness = mix(ct_flatness, min(ct_flatness, 1.10), rigid_w * 0.85);
                let eff_compliance = mix(ct_compliance, min(ct_compliance, 1.15), rest_guard);
                let eff_bone_scale = mix(ct_bone_depth, min(ct_bone_depth, 1.10), rest_guard);

                let flat_blend = clamp(eff_flatness, 0.0, 1.0);
                let extra_flat = max(eff_flatness - 1.0, 0.0);
                let limb_r_est = select(zr, zr * mix(0.80, 0.58, dom_ez_t), dom_ez_is_limb);
                let own_r_est = mix(limb_r_est, zr * 0.85, classic_w);

                let raw_mid_h = 0.5 * (lobe_dist + rz - own_r_est);
                let core_other = max(rz * 0.28, 0.012);
                let core_self = max(own_r_est * 0.28, 0.012);
                let core_scale = min(1.0, lobe_dist / max(core_other + core_self, 1e-4));
                let c_other = core_other * core_scale;
                let c_self = core_self * core_scale;
                let sym_mid_h = clamp(raw_mid_h, c_other, max(lobe_dist - c_self, c_other));
                let near_contact = smoothstep(eff_r + own_r_est + 0.014, eff_r + own_r_est - 0.004, lobe_dist);
                let hinge_calm = smoothstep(0.025, 0.075, lobe_dist);
                let seam_h = min(eff_r, sym_mid_h) + extra_flat * 0.008 * near_contact * hinge_calm;

                let dome_h = sqrt(max(eff_r * eff_r - lat_d * lat_d, 0.0));
                let patch_r = max(eff_r, min(zr, eff_r * 1.65)) * (1.0 + 0.28 * flat_blend + 0.18 * extra_flat);
                let lat_env = 1.0 - smoothstep(patch_r * 0.65, patch_r * 1.32, lat_d);

                let lobe_pen_eff = max((eff_r + own_r_est) - lobe_dist, 0.0);
                let extra_comp = max(eff_compliance - 3.0, 0.0);
                let fillet_comp = select(
                    1.25 - 0.20 * min(eff_compliance, 2.0),
                    mix(0.85, 0.35, clamp(extra_comp / 5.0, 0.0, 1.0)),
                    eff_compliance > 3.0,
                );
                let fillet_soft = (0.48 + 0.34 * softness) * fillet_comp;
                let base_fillet = clamp(lobe_pen_eff * fillet_soft, 0.0, zr * 0.38) * flat_blend;
                let rigid_fillet = clamp(max(lobe_pen_eff * 0.72, cap_r * 0.42), 0.008, zr * 0.42);
                let fillet_r = mix(base_fillet, rigid_fillet, rigid_w);

                let deep_t = smoothstep(eff_r * 0.65, eff_r * 0.08, h_sep);
                let flat_t = select(clamp(deep_t * eff_flatness, 0.0, 1.0), flat_blend, mutual_soft);
                let push_n = normalize(mix(n_rad, sep_dir, flat_t));
                let backing = clamp(dot(push_n, back_dir), 0.0, 1.0);
                let layers_c_raw = sft_rt_anatomical_layers(true, dom_z, dom_ez, out_dir, dom_ez_bias, backing, c_zr, rel_z_len);
                let layers_c = mix(layers_c_raw, rib_layer, rib_t);
                let layers_e = sft_rt_anatomical_layers(false, dom_z, dom_ez, -e_back, dom_ez_bias, backing, e_zr, dom_ez_rlen);
                let layers = mix(layers_e, layers_c, classic_w);
                let bone_lim = max(vert_rlen, zr) * (0.90 + max(eff_bone_scale - 2.0, 0.0) * 0.30) * c_bone_boost;
                let eff_fat = min(layers.x * eff_bone_scale * c_bone_boost, bone_lim * 0.75);
                let eff_bone = min(layers.y * eff_bone_scale * c_bone_boost, bone_lim);
                let eff_mk = layers.z / eff_compliance;

                let rad_pen = sft_rt_smooth_pos(eff_r - dist, rigid_fillet * 0.45 * rigid_w) * mix(1.0, face_w, rigid_w * 0.85);
                let rigid_pl_pen = sft_rt_smooth_pos(mix(dome_h, eff_r, 0.30 * flat_blend) - h_sep, fillet_r * 0.85) * lat_env * face_w;
                let target_h = mix(dome_h, seam_h, flat_blend);
                let soft_pen = sft_rt_smooth_pos(target_h - h_sep, fillet_r) * lat_env * face_w;
                let comp_drive = 1.0 + extra_comp * 0.12;
                let pen = select(mix(rad_pen, rigid_pl_pen, deep_t * flat_blend), mix(rad_pen, soft_pen, flat_blend), mutual_soft)
                    * side_w
                    * comp_drive
                    * c_pen_boost;

                let local_rim_w = select(1.0, mix(1.0 - flat_blend, 1.0, classic_w), mutual_soft && use_self_cap_guard);
                let cap_vol_scale = clamp(cap_r / max(zr * 0.65, 0.03), 0.16, 1.0);

                if (pen > 1e-5) {
                    let already_along = max(dot(cap_push, push_n), 0.0);
                    let pen_rem = max(pen - already_along, 0.0);
                    let bone_rem = max(eff_bone - already_along, 0.0);
                    let fat_rem = min(eff_fat, bone_rem * 0.75);
                    if (pen_rem > 1e-5 && bone_rem > 1e-4) {
                        let comp = sft_rt_compress_flesh(pen_rem, fat_rem, bone_rem, eff_mk, indent_str);
                        cap_push += push_n * comp.x;
                        cap_bone_ref = max(cap_bone_ref, eff_bone);
                        delta += push_n * (comp.x * c_indent_mask);
                        if (comp.y > 1e-5 && ct_lat_spread > 1e-4 && local_rim_w > 1e-3) {
                            let tang_out = out_dir - push_n * dot(out_dir, push_n);
                            let lat_tang = lat_vec - push_n * dot(lat_vec, push_n);
                            let tang_raw = tang_out + lat_tang * (flat_t * 0.85 / max(eff_r, 0.03));
                            let tl = length(tang_raw);
                            if (tl > 1e-4) {
                                let limb_spill_w = select(1.0, 0.45, use_self_cap_guard) * local_rim_w * mix(1.0, cap_vol_scale * 0.65, rigid_w);
                                let spill_cap = min(
                                    zr * (0.48 + max(ct_lat_spread - 1.0, 0.0) * 0.16) * (1.0 + z_over * 0.5),
                                    mix(zr * 0.65, min(comp.x * 0.55, cap_r * 0.42), rigid_w),
                                );
                                let spill = min(comp.y * ct_lat_spread * zone_cstr, spill_cap) * spill_gain * limb_spill_w * smoothstep(0.0, 0.25, tl) * c_indent_mask;
                                delta += (tang_raw / tl) * spill;
                            }
                        }
                        let tw = clamp((comp.x / max(cap_r, 0.025)) * mix(0.75, 1.05, backing) * c_indent_mask, 0.0, 0.65);
                        tilt_accum += (-push_n) * tw;
                        tilt_weight += tw;
                    }
                } else if (dist < cap_r + rim_w && rel_z_len < zr * 1.75 && layers.y > 1e-4 && side_w > 1e-3 && local_rim_w > 1e-3) {
                    let lobe_pen = (rz + zr) - lobe_dist;
                    if (lobe_pen > 0.0) {
                        let lobe_back = clamp(dot(sep_dir, back_dir), 0.0, 1.0);
                        let dir_bulge = mix(0.55 + 0.45 * (1.0 - free_push), 1.40, lobe_back);
                        let u = (dist - cap_r) / rim_w;
                        let rim = exp(-u * u * 2.4) * smoothstep(0.0, 0.25, u);
                        let collar_fade = (1.0 - 0.65 * clamp(ct_collar_sup - 1.0, 0.0, 1.0)) * (1.0 - 0.55 * bony_guard);
                        let pen_cap = min(lobe_pen, min(0.036, cap_r * 0.55));
                        let b_mag = min(
                            pen_cap * bulge_gain * dir_bulge * rim * c_indent_mask * c_pen_boost * side_w * local_rim_w * collar_fade * cap_vol_scale,
                            mix(0.024, 0.011, bony_guard),
                        );
                        let toward_cap = min(dot(out_dir, push_n), 0.0) * ct_collar_sup;
                        let rim_raw = out_dir - push_n * toward_cap;
                        let rim_len = length(rim_raw);
                        let rim_dir = select(out_dir, rim_raw / rim_len, rim_len > 1e-4);
                        cap_rim += rim_dir * b_mag;
                        cap_bone_ref = max(cap_bone_ref, eff_bone);
                    }
                }

                if (use_self_cap_guard && ct_lat_spread > 1e-4 && side_w > 1e-3 && layers.y > 1e-4) {
                    let eff_own_r = max(own_r_est, min(vert_rlen, zr * 1.15));
                    let squeeze_pen = max((eff_r + eff_own_r) - lobe_dist, 0.0) * side_w * (1.0 - classic_w);
                    if (squeeze_pen > 1e-4) {
                        let side_raw = cross(own_axis, sep_dir);
                        let side_len = length(side_raw);
                        if (side_len > 1e-4) {
                            let side_axis = side_raw / side_len;
                            let s_proj = dot(vert_rad_dir, side_axis);
                            let c_face = dot(vert_rad_dir, -sep_dir);
                            let hemi_w = smoothstep(-0.65, 0.20, c_face) * (1.0 - 0.35 * max(c_face, 0.0));
                            let flank_mag = min(squeeze_pen, zr * 0.55)
                                * (0.16 + 0.34 * poisson)
                                * ct_lat_spread
                                * zone_cstr
                                * clamp(indent_str, 0.0, 2.0)
                                * mix(1.0, cap_vol_scale * 0.40, rigid_w)
                                * hemi_w;
                            let f_dir = side_axis * select(-1.0, 1.0, s_proj >= 0.0);
                            let f_already = max(dot(cap_flank, f_dir), 0.0);
                            let f_add = max(min(abs(s_proj) * flank_mag, zr * 0.42) - f_already, 0.0);
                            let f_step = f_dir * f_add;
                            cap_flank += f_step;
                            delta += f_step * indent_mask;
                        }
                    }
                }
            }
            if (dot(cap_rim, cap_rim) > 1e-10) {
                let rim_free = 1.0 - smoothstep(0.0, max(cap_bone_ref * 0.45, 0.004), length(cap_push));
                delta += cap_rim * rim_free;
            }
        }

        if (plane_count > 0u && c_indent_mask > 1e-4) {
            let p_cur2 = p_skel + delta;
            let w_extra_comp = max(ct_compliance - 3.0, 0.0);
            let w_fillet_comp = select(
                1.25 - 0.20 * min(ct_compliance, 2.0),
                mix(0.85, 0.35, clamp(w_extra_comp / 5.0, 0.0, 1.0)),
                ct_compliance > 3.0,
            );
            let w_fillet = clamp(zr * (0.16 + 0.14 * softness) * w_fillet_comp * clamp(ct_flatness, 0.0, 1.0), 0.0, zr * 0.34);
            let w_comp_drive = 1.0 + w_extra_comp * 0.12;
            let w_bone_lim = max(vert_rlen, zr) * (0.90 + max(ct_bone_depth - 2.0, 0.0) * 0.30) * c_bone_boost;
            for (var pi = 0u; pi < 4u; pi++) {
                if (pi >= plane_count) {
                    break;
                }
                let pm = palettes[st_base + select(3u, 19u, pi >= 2u)];
                let pcol = (pi & 1u) * 2u;
                let pt = pm[pcol].xyz;
                let disk_r = pm[pcol].w;
                let n = pm[pcol + 1u].xyz;
                let p_zone_mask = u32(max(pm[pcol + 1u].w, 0.0) + 0.5);
                if ((p_zone_mask & zone_bit) == 0u) {
                    continue;
                }
                let rel = p_cur2 - pt;
                let sd = dot(rel, n);
                let tang = rel - n * sd;
                let t_len = length(tang);
                if (t_len < disk_r) {
                    let edge_fade = 1.0 - smoothstep(disk_r * 0.65, disk_r, t_len);
                    let backing = clamp(dot(n, back_dir), 0.0, 1.0);
                    let w_layers_c = mix(sft_rt_anatomical_layers(true, dom_z, dom_ez, out_dir, dom_ez_bias, backing, c_zr, rel_z_len), rib_layer, rib_t);
                    let w_layers_e = sft_rt_anatomical_layers(false, dom_z, dom_ez, -e_back, dom_ez_bias, backing, e_zr, dom_ez_rlen);
                    let layers = mix(w_layers_e, w_layers_c, classic_w);
                    let w_bd = mix(ct_bone_depth, min(ct_bone_depth, 1.15), bony_guard);
                    let w_comp_s = mix(ct_compliance, min(ct_compliance, 1.25), bony_guard);
                    let w_fat = min(layers.x * w_bd * c_bone_boost, w_bone_lim * 0.75);
                    let w_bone = min(layers.y * w_bd * c_bone_boost, w_bone_lim);
                    let w_mk = layers.z / w_comp_s;
                    let soft_margin = (0.003 + 0.0025 * max(ct_flatness - 1.0, 0.0)) * softness;
                    let w_pen = sft_rt_smooth_pos(soft_margin - sd, w_fillet) * edge_fade * w_comp_drive * c_pen_boost;
                    if (w_pen > 1e-5) {
                        let comp = sft_rt_compress_flesh(w_pen, w_fat, w_bone, w_mk, indent_str);
                        delta += n * (comp.x * c_indent_mask);
                        if (comp.y > 1e-5 && ct_lat_spread > 1e-4) {
                            let tang_dir = select(out_dir, tang / t_len, t_len > 1e-4);
                            let spill_cap = zr * (0.45 + max(ct_lat_spread - 1.0, 0.0) * 0.15) * (1.0 + z_over * 0.5);
                            let spill = min(comp.y * ct_lat_spread * zone_cstr, spill_cap) * spill_gain * edge_fade * c_indent_mask;
                            delta += tang_dir * spill;
                        }
                        let tw = clamp((comp.x / max(zr, 0.035)) * 0.90 * edge_fade * c_indent_mask, 0.0, 0.65);
                        tilt_accum += (-n) * tw;
                        tilt_weight += tw;
                    } else if (sd < rim_w * 0.90 && layers.y > 1e-4) {
                        let u = max(sd, 0.0) / (rim_w * 0.90);
                        let rim = exp(-u * u * 2.4) * smoothstep(0.0, 0.25, u) * edge_fade;
                        let tang_dir = select(out_dir, tang / t_len, t_len > 1e-4);
                        let collar_fade = 1.0 - 0.65 * clamp(ct_collar_sup - 1.0, 0.0, 1.0);
                        let toward_pl = min(dot(tang_dir, n), 0.0) * ct_collar_sup;
                        let rim_raw = tang_dir - n * toward_pl;
                        let rim_len = length(rim_raw);
                        let rim_dir = select(tang_dir, rim_raw / rim_len, rim_len > 1e-4);
                        delta += rim_dir * (0.015 * bulge_gain * rim * c_indent_mask * c_pen_boost * collar_fade);
                    }
                }
            }
        }
    }
    if (has_classic || dom_ez_wave_mask >= 1e-3) {
        let eff_wave_w = select(zw_sum, max(zw_sum, butt_w), dom_z == 2u && glute_active);
        let classic_wave = select(
            0.0,
            smoothstep(0.02, 0.30, eff_wave_w) * select(1.0, glute_tail_keep, dom_z == 2u && glute_active),
            has_classic,
        );
        let use_classic_wave = has_classic && classic_wave >= dom_ez_wave_mask;
        let wave_mask = max(classic_wave, dom_ez_wave_mask);
        if (wave_mask > 1e-3) {
            let wm = palettes[st_base + 8u];
            let p_wave = p_skel + delta;
            let zc_w = select(centers[dom_z].xyz, mix(glute_r_c, glute_l_c, glute_t), dom_z == 2u && glute_active);
            let out_w = select(-dom_ez_back, normalize(p_wave - zc_w + vec3<f32>(1e-5, 0.0, 0.0)), use_classic_wave);
            for (var wi = 0u; wi < 2u; wi++) {
                let w0 = wm[wi * 2u];
                let w1 = wm[wi * 2u + 1u];
                let amp2 = dot(w1.xyz, w1.xyz);
                if (amp2 < 1e-10) {
                    continue;
                }
                let amp = sqrt(amp2);
                let wn = w1.xyz * (1.0 / amp);
                let align = dot(out_w, -wn);
                let hemi = select(
                    smoothstep(-0.18, 0.35, align),
                    smoothstep(-0.35, 0.25, align),
                    use_classic_wave,
                );
                if (hemi < 1e-3) {
                    continue;
                }
                let w_dir = select(normalize(mix(wn, -out_w, 0.58)), wn, use_classic_wave);
                let w_rad = max(w0.w, 0.025);
                let phase = w1.w;
                let rel = p_wave - w0.xyz;
                let r = length(rel);
                let u = r / w_rad;
                if (u < 2.8) {
                    let env = exp(-u * u * 0.98);
                    let arg = u * 4.6 - phase;
                    let osc = cos(arg);
                    let eff_m = wave_mask * hemi;
                    delta += w_dir * (amp * env * osc * eff_m);
                    let r_tang = rel - w_dir * dot(rel, w_dir);
                    let rt_len = length(r_tang);
                    if (rt_len > 1e-4) {
                        let dh_du = amp * env * (-1.96 * u * osc - 4.6 * sin(arg));
                        let slope = clamp((dh_du / w_rad) * 1.45, -0.85, 0.85);
                        let wave_n = normalize((-w_dir) + (r_tang / rt_len) * slope);
                        let tw_w = clamp(abs(slope) * 0.78 * eff_m, 0.0, 0.60);
                        tilt_accum += wave_n * tw_w;
                        tilt_weight += tw_w;
                    }
                }
            }
        }
    }
    if (groin_active && groin_pelvis_w > 0.25 && groin_w <= 1e-3) {
        let g1 = palettes[st_base + 31u];
        let g_r = max(g0[0].w, 0.015);
        let g_pfwd = normalize(g1[2].xyz + vec3<f32>(1e-5, 0.0, 0.0));
        let g_pup = normalize(g1[3].xyz + vec3<f32>(0.0, 0.0, 1e-5));
        let base_c = g0[0].xyz - g_pfwd * 0.008 - g_pup * 0.024;
        let bd = length(p_skel - base_c);
        let env_r = max(g_r * 1.45, 0.032);
        if (bd < env_r * 1.6 && dot(p_skel - g0[0].xyz, g_pfwd) > -0.045) {
            let env = exp(-pow(bd / env_r, 2.0)) * smoothstep(0.25, 0.65, groin_pelvis_w);
            delta += g1[1].xyz * (env * 0.72);
        }
    }
    return sft_rt_apply_tilt(skin, p_skel, norm, delta, tilt_accum, tilt_weight, 0.60);
}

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
        sm = soft_tissue_skin_rt(flags, joints, weights, ws, vertex_pos(v), vertex_normal(v), sm);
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
