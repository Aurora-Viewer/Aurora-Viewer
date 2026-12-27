var<private> dbg_a: vec3<f32>;
var<private> dbg_b: vec3<f32>;
var<private> dbg_c: vec3<f32>;
// ------------------------------------------ the study of the shade-once pass
// (AURORA_SHADE_ONCE=check, once_check.rs) The forward pass's own values of
// each thing the shade-once pass reads back from its targets, and the
// shade-once pass with any of them in place of its own.

struct Study {
    // what fs_once_study takes from the forward pass (STUDY_*)
    mask: u32,
    // the layer fs_truth writes
    layer: u32,
    pad: vec2<u32>,
};
@group(3) @binding(43) var<uniform> study: Study;
@group(3) @binding(44) var study_truth: texture_2d_array<f32>;

const STUDY_PLACE: u32 = 1u;
const STUDY_NORMAL: u32 = 2u;
const STUDY_TANGENT: u32 = 4u;
const STUDY_PLANE: u32 = 8u;
const STUDY_TEXELS: u32 = 16u;
const STUDY_TURN: u32 = 32u;
const STUDY_OCCLUSION: u32 = 64u;
const STUDY_WIDTH: u32 = 128u;
const STUDY_UV: u32 = 256u;
const STUDY_STEPS: u32 = 512u;
const STUDY_RECORD: u32 = 1024u;

fn study_on(bit: u32) -> bool {
    return (study.mask & bit) != 0u;
}

fn truth(px: vec2<i32>, layer: i32) -> vec4<f32> {
    return textureLoad(study_truth, px, layer, 0);
}

fn truth_of(in: VsOut, front: bool, m: Material) -> vec4<f32> {
    let rec = records[in.record];
    let base_s = sample_tex(rec.tex.x, in.uv);
    let nrm_s = sample_tex(rec.tex.y, in.uv_n);
    let mr_s = sample_tex(rec.tex.z, in.uv_s);
    let em_s = sample_tex(rec.tex.w, in.uv_e);
    let n_var = normal_variance(m.n) + toksvig_variance(select(length(nrm_s.xyz * 2.0 - 1.0), 1.0, rec.tex.y == 1u));
    let steps_uv = vec4<f32>(dpdx(in.uv), dpdy(in.uv));
    let steps_n = vec4<f32>(dpdx(in.uv_n), dpdy(in.uv_n));
    let steps_s = vec4<f32>(dpdx(in.uv_s), dpdy(in.uv_s));
    let steps_e = vec4<f32>(dpdx(in.uv_e), dpdy(in.uv_e));
    let has_map = rec.tex.y != 1u;
    var kind = select(0u, 1u, has_map);
    kind |= select(0u, 2u, (rec.flags.x & FLAG_LEGACY_MAT) != 0u);
    kind |= select(0u, 4u, (rec.flags.x & FLAG_PBR) != 0u);
    kind |= select(0u, 8u, (rec.flags.x & FLAG_SKINNED) != 0u);
    kind |= select(0u, 16u, mask_cutoff(rec) > 0.0);
    kind |= select(0u, 32u, dot(in.tangent, in.tangent) > 1e-12);
    kind |= select(0u, 64u, front);
    switch (study.layer) {
        case 0u: { return vec4<f32>(in.world_pos, in.view_depth); }
        case 1u: { return vec4<f32>(m.geo_n, n_var); }
        case 2u: { return vec4<f32>(in.tangent, in.tangent_sign); }
        case 3u: { return vec4<f32>(shadow_face, shadow_flat); }
        case 4u: { return base_s; }
        case 5u: { return select(vec4<f32>(128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0), nrm_s, has_map); }
        case 6u: { return select(vec4<f32>(1.0), mr_s, rec.tex.z != 0u); }
        case 7u: { return select(vec4<f32>(1.0), em_s, rec.tex.w != 0u); }
        case 8u: { return vec4<f32>(in.uv, in.uv_n); }
        case 9u: { return steps_uv; }
        case 10u: { return steps_n; }
        case 11u: { return steps_s; }
        case 12u: { return steps_e; }
        case 13u: { return vec4<f32>(shadow_smooth, m.occlusion); }
        case 14u: { return vec4<f32>(f32(in.record), f32(kind), m.legacy_spec.a, m.roughness); }
        case 15u: { return vec4<f32>(m.n, m.legacy_env); }
        case 16u: { return vec4<f32>(in.uv_s, in.uv_e); }
        default: { return vec4<f32>(rez_fw, m.metallic); }
    }
}

@fragment
fn fs_truth(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return truth_of(in, front, eval_material(in, front));
}

@fragment
fn fs_truth_mask(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let m = eval_material(in, front);
    let t = truth_of(in, front, m);
    lod_fade_clip(rec, in.clip.xy);
    let alpha = mask_color(rec, m.color).a;
    if (alpha <= 0.0 || edge_out(in.record, in.clip.xy)) { discard; }
    return t;
}

fn study_material(in: VsOut, rec: DrawRecord, word: u32, front: bool, gx: vec2<f32>, gy: vec2<f32>, px: vec2<i32>) -> Material {
    var m: Material;
    let pbr = (rec.flags.x & FLAG_PBR) != 0u;
    let own = (rec.flags.x & FLAG_LEGACY_MAT) != 0u && !has_tex_anim(rec);
    let pbr_own = pbr && rec.legacy.w >= 0.0;
    var ux = once_uv_step(gx, rec);
    var uy = once_uv_step(gy, rec);
    let full = study_on(STUDY_STEPS);
    let bias = exp2(frame_tex_lod_x());
    let steps_uv = truth(px, 9) * bias;
    let steps_n = truth(px, 10) * bias;
    let steps_s = truth(px, 11) * bias;
    let steps_e = truth(px, 12) * bias;
    if (full) { ux = steps_uv.xy; uy = steps_uv.zw; }
    var base_s = once_tex(rec.tex.x, in.uv, ux, uy);
    var nrm_s = vec4<f32>(128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0);
    var mr_s = vec4<f32>(1.0);
    var em_s = vec4<f32>(1.0);
    // (the normal map's own)
    var nx = vec2<f32>(0.0);
    var ny = vec2<f32>(0.0);
    if (rec.tex.y != 1u) {
        var vx = ux;
        var vy = uy;
        if (own) {
            vx = ll_uv_step(gx, rec.mat_uv.xy, rec.legacy.x);
            vy = ll_uv_step(gy, rec.mat_uv.xy, rec.legacy.x);
        } else if (pbr_own) {
            vx = pbr_uv_step(gx, rec.mat_uv.xy, rec.legacy.x);
            vy = pbr_uv_step(gy, rec.mat_uv.xy, rec.legacy.x);
        }
        if (full) { vx = steps_n.xy; vy = steps_n.zw; }
        nrm_s = once_tex(rec.tex.y, in.uv_n, vx, vy);
        nx = vx;
        ny = vy;
    }
    if (rec.tex.z != 0u) {
        var vx = ux;
        var vy = uy;
        if (own) {
            vx = ll_uv_step(gx, rec.spec_uv.xy, rec.legacy.y);
            vy = ll_uv_step(gy, rec.spec_uv.xy, rec.legacy.y);
        } else if (pbr_own) {
            vx = pbr_uv_step(gx, rec.spec_uv.xy, rec.legacy.y);
            vy = pbr_uv_step(gy, rec.spec_uv.xy, rec.legacy.y);
        }
        if (full) { vx = steps_s.xy; vy = steps_s.zw; }
        mr_s = once_tex(rec.tex.z, in.uv_s, vx, vy);
    }
    if (rec.tex.w != 0u) {
        var vx = ux;
        var vy = uy;
        if (pbr_own) {
            vx = pbr_uv_step(gx, rec.spec_color.xy, rec.legacy.z);
            vy = pbr_uv_step(gy, rec.spec_color.xy, rec.legacy.z);
        }
        if (full) { vx = steps_e.xy; vy = steps_e.zw; }
        em_s = once_tex(rec.tex.w, in.uv_e, vx, vy);
    }
    dbg_a = nrm_s.xyz - truth(px, 5).xyz;
    dbg_c = vec3<f32>(length(nx - truth(px, 10).xy * bias) / max(length(nx), 1e-9), length(ny - truth(px, 10).zw * bias) / max(length(ny), 1e-9), length(in.uv_n - truth(px, 8).zw) / max(length(nx), 1e-9));
    if (study_on(STUDY_TEXELS)) {
        base_s = truth(px, 4);
        nrm_s = truth(px, 5);
        mr_s = truth(px, 6);
        em_s = truth(px, 7);
    }
    let n = in.normal;
    if (pbr) {
        m.color = vec4<f32>(srgb_to_linear(base_s.rgb), base_s.a) * rec.base_color;
    } else {
        m.color = vec4<f32>(srgb_to_linear(base_s.rgb * rec.base_color.rgb), base_s.a * rec.base_color.a);
    }
    m.geo_n = n;
    m.n = n;
    if (rec.tex.y != 1u && dot(in.tangent, in.tangent) > 1e-12) {
        m.n = once_relief(in, n, front, nrm_s.xyz);
    }
    if (study_on(STUDY_TANGENT) && rec.tex.y != 1u && dot(truth(px, 2).xyz, truth(px, 2).xyz) <= 1e-12) {
        // (a frame derived by the pixel has no tangent to give)
        m.n = truth(px, 15).xyz;
    }
    m.occlusion = 0.0;
    if (rec.tex.y != 1u && frame_misc().x >= 0.5 && frame_misc().x <= 1.5) {
        m.occlusion = normal_map_occlusion_of(n, m.n, once_across, once_down, 1.0 / in.clip.w);
    }
    m.metallic = clamp(rec.params.y * mr_s.b, 0.0, 1.0);
    m.roughness = clamp(rec.params.z * mr_s.g, 0.03, 1.0);
    m.ao = select(1.0, mr_s.r, pbr && frame_sky_ll().z > 0.5);
    m.emissive = rec.emissive.rgb * srgb_to_linear(em_s.rgb);
    if (deferred_emissive_off() && (rec.flags.x & (FLAG_PBR | FLAG_ALPHA_BLEND)) == FLAG_PBR) {
        m.emissive = vec3<f32>(0.0);
    }
    m.legacy_spec = vec4<f32>(0.0);
    m.legacy_env = 0.0;
    if ((rec.flags.x & FLAG_LEGACY_MAT) != 0u) {
        let gloss = rec.legacy.z * select(nrm_s.a, 1.0, rec.tex.y == 1u);
        m.legacy_spec = vec4<f32>(srgb_to_linear(mr_s.rgb) * rec.spec_color.rgb, gloss);
        m.legacy_env = rec.legacy.w * mr_s.a;
        m.metallic = 0.0;
        m.roughness = 1.0;
    }
    // The turn of the normal within the pixel: the smooth one's, as the
    // geometry pass read it on the pixel's own triangle; with the relief of a
    // normal map where the group of four lies on that surface alone (the same
    // draw, the same turn of the smooth normal), as the forward pass reads it.
    // Along the edge of a surface the group holds another one: the map is read
    // where the forward pass's triangle would carry it, at the two other
    // pixels of the group.
    var turn = once_turn(word >> 24u);
    let relief = normal_variance(m.n);
    let smooth_turn = normal_variance(n);
    // (read out here: a neighbour without a normal map skips the branch below,
    // and a derivative taken inside it would not see that pixel)
    let edge = fwidth(f32(in.record));
    if (rec.tex.y != 1u && (frame_light_mode_z() & SPECULAR_AA) != 0u) {
        if (edge == 0.0 && abs(smooth_turn - turn) <= turn * 0.25 + 0.0005) {
            turn = relief;
        } else if (dot(in.tangent, in.tangent) > 1e-12) {
            // (from the group's first pixel, as the cards take a derivative)
            let step = exp2(-frame_tex_lod_x());
            let at = vec2<f32>(vec2<u32>(in.clip.xy) & vec2<u32>(1u)) * step;
            let first = in.uv_n - nx * at.x - ny * at.y;
            let corner = once_relief(in, n, front, once_tex(rec.tex.y, first, nx, ny).xyz);
            let across = once_relief(in, n, front, once_tex(rec.tex.y, first + nx * step, nx, ny).xyz) - corner;
            let down = once_relief(in, n, front, once_tex(rec.tex.y, first + ny * step, nx, ny).xyz) - corner;
            turn += SPECULAR_AA_VARIANCE * (dot(across, across) + dot(down, down));
        }
    }
    var n_var = turn + toksvig_variance(select(length(nrm_s.xyz * 2.0 - 1.0), 1.0, rec.tex.y == 1u));
    dbg_b = vec3<f32>(n_var, truth(px, 1).w, fwidth(f32(in.record)));
    if (study_on(STUDY_TURN)) { n_var = truth(px, 1).w; }
    if (study_on(STUDY_OCCLUSION)) { m.occlusion = truth(px, 13).w; }
    m.own_roughness = m.roughness;
    if ((frame_light_mode_z() & SPECULAR_AA) != 0u) {
        if ((rec.flags.x & FLAG_LEGACY_MAT) != 0u) {
            if (m.legacy_spec.a > 0.0) {
                m.legacy_spec.a = specular_aa_gloss(m.legacy_spec.a, n_var);
            }
        } else {
            m.roughness = specular_aa_roughness(m.roughness, n_var);
        }
    }
    m.unlit = 0.0;
    if ((rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) {
        m.unlit = base_s.a;
        m.color.a = rec.base_color.a;
    }
    return m;
}

@fragment
fn fs_once_study(in: OnceVs) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let a = textureLoad(thin_a, px, 0);
    let b = textureLoad(thin_b, px, 0);
    if (b.x == 0xffffffffu) { discard; }
    var record = b.x & ONCE_RECORD;
    if (study_on(STUDY_RECORD)) { record = u32(truth(px, 14).x); }
    let rec = records[record];
    let front = (b.x & ONCE_FRONT) != 0u;
    let hand = (b.x >> ONCE_HAND_SHIFT) & 3u;
    var vo: VsOut;
    let w = 1.0 / bitcast<f32>(b.w);
    let ndc = vec2<f32>(in.clip.x * frame.screen.z * 2.0 - 1.0, 1.0 - in.clip.y * frame.screen.w * 2.0);
    let c = vec3<f32>(ndc * w, w) - in.t;
    var ep = vec3<f32>(dot(in.x, c), dot(in.y, c), dot(in.z, c));
    // (back from the curved planet the clip position is on: `curve_eye`)
    let d = ep.xy + (frame.eye.xy - frame.curvature.xy);
    ep.z += dot(d, d) * frame.curvature.z;
    vo.clip = vec4<f32>(in.clip.xy, 0.0, bitcast<f32>(b.w));
    vo.world_pos = ep + frame.eye.xyz;
    vo.view_depth = distance(ep, frame.camera_pos.xyz - frame.eye.xyz);
    // (the rest of the normal's bits, where the third target has them)
    var plane = vec2<u32>(0u);
    if (ONCE_PLANES) {
        plane = textureLoad(thin_c, px, 0).xy;
    }
    if (study_on(STUDY_PLACE)) {
        vo.world_pos = truth(px, 0).xyz;
        vo.view_depth = truth(px, 0).w;
    }
    let n = once_normal(b.y, plane.y);
    vo.normal = select(-n, n, front);
    if (study_on(STUDY_NORMAL)) { vo.normal = truth(px, 1).xyz; }
    let ray = vec3<f32>(dot(in.x, vec3<f32>(ndc, 1.0)), dot(in.y, vec3<f32>(ndc, 1.0)), dot(in.z, vec3<f32>(ndc, 1.0)));
    once_across = once_offset(vec3<f32>(in.x.x, in.y.x, in.z.x) * (2.0 * w * frame.screen.z), ray, n);
    once_down = once_offset(vec3<f32>(in.x.y, in.y.y, in.z.y) * (-2.0 * w * frame.screen.w), ray, n);
    vo.record = record;
    vo.tangent_sign = select(-1.0, 1.0, hand == ONCE_HAND_RIGHT);
    if (hand != 0u) {
        vo.tangent = once_axis(b.z) * (f32(b.z >> 24u) / 255.0);
    }
    if (study_on(STUDY_TANGENT) && dot(truth(px, 2).xyz, truth(px, 2).xyz) > 1e-12) {
        vo.tangent = truth(px, 2).xyz;
        vo.tangent_sign = truth(px, 2).w;
    }
    let st = bitcast<vec2<f32>>(a.xy);
    vo.uv = once_uv(st, rec);
    vo.uv_n = vo.uv;
    vo.uv_s = vo.uv;
    vo.uv_e = vo.uv;
    if ((rec.flags.x & FLAG_LEGACY_MAT) != 0u && !has_tex_anim(rec)) {
        vo.uv_n = ll_uv(st, rec.mat_uv, rec.legacy.x);
        vo.uv_s = ll_uv(st, rec.spec_uv, rec.legacy.y);
    } else if ((rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w >= 0.0) {
        vo.uv_n = pbr_uv(st, rec.mat_uv, rec.legacy.x);
        vo.uv_s = pbr_uv(st, rec.spec_uv, rec.legacy.y);
        vo.uv_e = pbr_uv(st, rec.spec_color, rec.legacy.z);
    }
    if (study_on(STUDY_UV)) {
        vo.uv = truth(px, 8).xy;
        vo.uv_n = truth(px, 8).zw;
        vo.uv_s = truth(px, 16).xy;
        vo.uv_e = truth(px, 16).zw;
    }
    if (plane.x != 0u) {
        shadow_face = once_axis(plane.x);
        shadow_flat = f32((plane.x >> 24u) - 1u) / 254.0;
        shadow_smooth = n;
    }
    if (study_on(STUDY_PLANE)) {
        shadow_face = truth(px, 3).xyz;
        shadow_flat = truth(px, 3).w;
        shadow_smooth = truth(px, 13).xyz;
    }
    rez_fw = fwidth(vo.world_pos);
    if (study_on(STUDY_WIDTH)) { rez_fw = truth(px, 17).xyz; }
    // (the frame's mip bias, as `sample_tex` takes it)
    let bias = exp2(frame_tex_lod_x());
    let m = study_material(vo, rec, b.x, front, unpack2x16float(a.z) * bias, unpack2x16float(a.w) * bias, px);
    let s = shade_material(vo, m);
    if (study_on(0x800u)) { return vec4<f32>(dbg_a, 1.0); }
    if (study_on(0x1000u)) { return vec4<f32>(dbg_b, 1.0); }
    if (study_on(0x2000u)) { return vec4<f32>(dbg_c, 1.0); }
    return vec4<f32>(s.color.rgb, 1.0);
}
