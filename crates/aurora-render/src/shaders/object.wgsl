// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/deferredUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     Copyright (c) 2018 Sascha Willems
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class2/deferred/alphaF.glsl,
//   newview/app_settings/shaders/class1/deferred/avatarAlphaShadowF.glsl,
//   newview/app_settings/shaders/class1/deferred/emissiveF.glsl,
//   newview/app_settings/shaders/class1/deferred/fullbrightF.glsl,
//   newview/app_settings/shaders/class1/interface/highlightF.glsl,
//   newview/lldrawpool.cpp, newview/lldrawpoolalpha.cpp,
//   newview/lldrawpoolalpha.h, newview/lldrawpoolavatar.cpp,
//   newview/lldrawpoolavatar.h, newview/llface.cpp, newview/llface.h,
//   newview/llfetchedgltfmaterial.cpp, newview/llfetchedgltfmaterial.h,
//   llrender/llglstates.h, newview/llheroprobemanager.cpp,
//   newview/llheroprobemanager.h, llrender/llimagegl.cpp,
//   llrender/llimagegl.h, llprimitive/llmaterial.cpp,
//   llprimitive/llmaterial.h, newview/llskinningutil.cpp,
//   newview/llskinningutil.h, newview/lltoolfocus.cpp, newview/lltoolfocus.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h, newview/llviewerdisplay.cpp,
//   newview/llviewerdisplay.h, newview/llviewerparceloverlay.cpp,
//   newview/llviewerparceloverlay.h, newview/llviewertextureanim.cpp,
//   newview/llviewertextureanim.h, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   llmath/llvolume.cpp, llmath/llvolume.h, newview/llvopartgroup.cpp,
//   newview/llvopartgroup.h, newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/app_settings/shaders/class3/deferred/materialF.glsl,
//   newview/app_settings/shaders/class1/deferred/materialV.glsl,
//   newview/app_settings/shaders/class1/avatar/avatarSkinV.glsl,
//   newview/app_settings/shaders/class3/deferred/multiPointLightF.glsl,
//   newview/app_settings/shaders/class2/deferred/pbralphaF.glsl,
//   newview/app_settings/shaders/class1/deferred/pbrglowF.glsl,
//   newview/app_settings/shaders/class1/deferred/pbropaqueF.glsl,
//   newview/app_settings/shaders/class1/deferred/pbropaqueV.glsl,
//   newview/app_settings/shaders/class1/deferred/pbrShadowAlphaBlendF.glsl,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class1/deferred/shadowAlphaMaskF.glsl,
//   newview/app_settings/shaders/class1/deferred/shadowUtil.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl,
//   newview/app_settings/shaders/class3/deferred/spotLightF.glsl,
//   newview/app_settings/shaders/class1/deferred/textureUtilV.glsl
//     Copyright (C) 2005-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/app_settings/shaders/class1/deferred/shadowV.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llrender/llrendertarget.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// From PyKat Resident's Radiance Viewer, ported with the author's permission
// (indra/):
//   newview/rdwetlook.cpp
//   newview/app_settings/shaders/class1/deferred/rdWetLookF.glsl
//     Copyright (C) 2026, Radiance Viewer contributors
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Object (prim / mesh / avatar) shading. Concatenated after common.wgsl.

// Alpha-masked faces use alpha-to-coverage with MSAA, an alpha test otherwise.
override ALPHA_TO_COVERAGE: bool = true;
// Only left-button pipelines enable the world Blend transparency rule.
override WORLD_LEFT_PICK: bool = false;
// AURORA_REFLECT_LATE_MASK=1: fs_reflect lights a fragment before its
// clip plane and alpha mask, as before (A/B only).
override REFLECT_LATE_MASK: bool = false;

// An object changing its level of detail (the viewer's scene/lod_fade.rs):
// for LOD_FADE_MS its new faces (`DrawRecord::LOD_FADE_IN`, 1) and its old
// ones (`LOD_FADE_OUT`, 2) are both drawn, through the masked passes, and
// each pixel keeps one of them: the new where the dither is below the
// fade's progress, the old elsewhere. Both read the same dither, so where
// they overlap a pixel shows exactly one: depth, shadows and the G-buffer
// stay those of an opaque surface, with no sorting and no blending.
const LOD_FADE_MS: f32 = 250.0;

// Interleaved gradient noise (Jimenez 2014), in [0, 1). Under a temporal
// anti-aliasing the pattern moves each frame (the effects clock stands for
// the frame number) and the history blends it into a fade; otherwise it
// stays still, a fine screen door for a quarter of a second.
fn lod_fade_dither(pixel: vec2<f32>, clock_ms: u32, temporal: bool) -> f32 {
    let shift = select(0.0, f32(clock_ms % 64u) * 5.588238, temporal);
    let p = floor(pixel) + vec2<f32>(shift);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// Whether the fragment at `pixel` of a record taking part in a change of
// level is left out at `clock_ms` (`identity.w`: the start in ms, its two
// low bits the mode, 0 none).
fn lod_fade_hides(rec: DrawRecord, pixel: vec2<f32>, clock_ms: u32, temporal: bool) -> bool {
    let fade = rec.identity.w;
    let mode = fade & 3u;
    if (mode == 0u) { return false; }
    let elapsed = f32(bitcast<i32>(clock_ms - (fade & ~3u)));
    let t = clamp(elapsed / LOD_FADE_MS, 0.0, 1.0);
    let d = lod_fade_dither(pixel, clock_ms, temporal);
    // the new faces show where d < t, the old ones where d >= t (each in
    // its parentheses: bare, `d < t, d >` would read as a template list)
    return select((d < t), (d >= t), mode == 1u);
}

// The cross-fade in the passes the frame's uniform drives (main view,
// prepass, reflections).
fn lod_fade_clip(rec: DrawRecord, pixel: vec2<f32>) {
    if (lod_fade_hides(rec, pixel, frame.anim_clock.x, (frame_features_x() & FEATURE_TEMPORAL_AA) != 0u)) {
        discard;
    }
}

// An opaque face drawn through the masked passes for its fade: its texture
// alpha is no coverage there, as in its own pass.
fn lod_fade_opaque(rec: DrawRecord) -> bool {
    return (rec.identity.w & 3u) != 0u && (rec.flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) == 0u;
}

// The fade at the draw distance (Preferences › Graphics, Aurora's own): an
// object comes and goes over a moment instead of at once. The culling keeps
// how much of each face is gone (cull.wgsl edge_fade) and draws an opaque one
// that fades with the masked ones, whose shaders, unlike the opaque ones',
// may leave pixels out; nothing else pays for it. Solid faces are dithered,
// blended ones thin out.
const EDGE_GONE: u32 = 0xffffu;
const EDGE_BLEND: u32 = 0x10000u;

// `tex_lod.y` stays a uniform in the folded pipelines (pipeline_fold.rs): the
// objects' pass of AURORA_DEMO_EDGE_FADE took 0.101 ms with the fade off and
// 0.106 ms with it on (RTX 3090, 2026-12-08).
fn edge_fades_on() -> bool {
    return (u32(frame.tex_lod.y) & 1u) != 0u;
}

fn edge_gone(record: u32) -> f32 {
    if (!edge_fades_on() || record >= arrayLength(&edge_fades)) { return 0.0; }
    return f32(edge_fades[record].y & EDGE_GONE) / f32(EDGE_GONE);
}

// The noise of the dither: the level-of-detail fade's (lod_fade_dither,
// moving each frame under a temporal anti-aliasing), shifted by the object's
// own share, so that two that fade over each other, or one that also
// changes its level, do not leave out the very same pixels.
fn edge_noise(record: u32, pixel: vec2<f32>) -> f32 {
    let own = f32(record % 64u) * vec2<f32>(7.0, 3.0);
    return lod_fade_dither(pixel + own, frame.anim_clock.x, (frame_features_x() & FEATURE_TEMPORAL_AA) != 0u);
}

// Whether a solid face leaves this pixel out.
fn edge_out(record: u32, pixel: vec2<f32>) -> bool {
    let gone = edge_gone(record);
    return gone > 0.0 && edge_noise(record, pixel) < gone;
}

// What is left of a blended face's alpha.
fn edge_alpha(record: u32) -> f32 {
    if (!edge_fades_on() || record >= arrayLength(&edge_fades)) { return 1.0; }
    let edge = edge_fades[record].y;
    return select(1.0, 1.0 - f32(edge & EDGE_GONE) / f32(EDGE_GONE), (edge & EDGE_BLEND) != 0u);
}

// Evaluated after skinning/attachment placement, in every surface/depth pass.
// Outside the actual ellipse, even geometry beyond the plane stays visible.
fn portal_clip(rec: DrawRecord, position: vec3<f32>) {
    if ((rec.flags.x & FLAG_PORTAL_CLIP) != 0u) {
        let code = rec.portal_clip.w;
        let y = select(code, sign(code) * (2.0 - abs(code)), abs(code) > 1.0);
        let normal = normalize(vec2<f32>(1.0 - abs(code), y));
        let local = position - rec.portal_clip.xyz;
        if (dot(local.xy, normal) < -0.0001) {
            let across = dot(local.xy, vec2<f32>(-normal.y, normal.x)) / PORTAL_HALF_WIDTH;
            let height = local.z / PORTAL_HALF_HEIGHT;
            if (across * across + height * height <= 1.0) { discard; }
        }
    }
}

// One analytically bounded Aurora surface, animated by the GPU clock. The
// navy/indigo depth, violet currents and teal rim come from the resolved theme
// in the record, not a baked image. Its outer corona is purely decorative.
struct PortalSurface { color: vec3<f32>, alpha: f32, glow: f32 };

fn portal_hash(p0: vec2<f32>) -> f32 {
    var p = fract(p0 * vec2<f32>(123.34, 456.21));
    p += vec2<f32>(dot(p, p + vec2<f32>(45.32)));
    return fract(p.x * p.y);
}

fn portal_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    return mix(mix(portal_hash(cell), portal_hash(cell + vec2<f32>(1.0, 0.0)), u.x),
        mix(portal_hash(cell + vec2<f32>(0.0, 1.0)), portal_hash(cell + vec2<f32>(1.0)), u.x), u.y);
}

fn portal_surface(rec: DrawRecord, uv: vec2<f32>, aa: f32) -> PortalSurface {
    let q = (uv * 2.0 - vec2<f32>(1.0)) * PORTAL_SURFACE_SCALE;
    let r = length(q);
    let angle = atan2(q.y, q.x);
    let time = f32(frame.anim_clock.x) * 0.001 * rec.params.y;
    let turn = r * 2.1 - time * 0.09;
    let flow = mat2x2<f32>(vec2<f32>(cos(turn), sin(turn)), vec2<f32>(-sin(turn), cos(turn))) * q;
    let drift = vec2<f32>(time * 0.045, -time * 0.028);
    let cloud = portal_noise(flow * 3.4 + drift) * 0.55
        + portal_noise(flow * 7.3 - drift * 1.5) * 0.3
        + portal_noise(flow * 15.9 + drift * 0.6) * 0.15;
    let depth = smoothstep(0.08, 0.9, r);
    let mist = smoothstep(0.2, 0.88, cloud);
    let current = pow(0.5 + 0.5 * sin(angle * 3.0 + r * 10.0 + cloud * 4.0 - time * 0.8), 8.0) * depth;
    let braid = pow(0.5 + 0.5 * sin(angle * 5.0 - r * 14.0 + cloud * 5.0 + time * 0.5), 14.0) * depth;
    let violet = srgb_to_linear(rec.base_color.rgb);
    let teal = srgb_to_linear(rec.emissive.rgb);
    let indigo = srgb_to_linear(rec.spec_color.rgb);
    let navy = srgb_to_linear(rec.legacy.rgb);
    let energy = rec.params.z;
    var core = navy * (0.7 + 2.0 * mist) + mix(indigo, violet, cloud) * (0.035 + mist * 0.22);
    core += (violet * current * 0.34 + teal * braid * 0.095) * energy;
    let star_cell = floor(q * 42.0);
    let star_distance = length(fract(q * 42.0) - vec2<f32>(0.5));
    let stars = step(0.992, portal_hash(star_cell)) * (1.0 - smoothstep(0.025, 0.12 + aa * 42.0, star_distance))
        * (0.55 + 0.45 * sin(time * 1.3 + portal_hash(star_cell) * 37.0));
    core += mix(indigo, teal, 0.45) * stars * 1.2 * (1.0 - smoothstep(0.7, 0.96, r)) * energy;
    let ripple = sin(angle * 11.0 - time * 1.7 + cloud * 3.0) * 0.003;
    let rim = exp(-pow((r - 1.0 - ripple) / max(0.006, aa * 0.8), 2.0));
    let inner = exp(-pow((r - 0.967) / 0.014, 2.0)) * 0.3;
    let corona = exp(-pow((r - 1.0) / 0.075, 2.0)) * (1.0 - smoothstep(1.08, PORTAL_SURFACE_SCALE, r));
    let arcs = pow(0.5 + 0.5 * sin(angle * 5.0 + time * 0.9 + cloud * 2.0), 12.0)
        * exp(-pow((r - 1.035) / 0.024, 2.0));
    let rim_color = mix(violet, teal, 0.5 + 0.5 * sin(angle * 2.0 - time * 0.6));
    let coverage = 1.0 - smoothstep(1.0 - aa, 1.0 + aa, r);
    let color = mix(indigo * 0.12, core, coverage)
        + rim_color * (rim * 0.85 + inner + corona * 0.24 + arcs * 0.6) * energy;
    let alpha = clamp(coverage + corona * 0.32 + rim * 0.7 + arcs * 0.25, 0.0, 1.0);
    return PortalSurface(color, alpha, clamp(rim * 0.22 + inner * 0.12 + corona * 0.04 + arcs * 0.08, 0.0, 1.0) * energy);
}

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @builtin(instance_index) instance: u32,
    @builtin(vertex_index) vertex: u32,
};

// Live morphs of the system avatar body (lip sync, body physics, facial
// expressions, hand poses) share one static, sparse delta bank in the
// palette buffer, read as vectors: per vertex of a part, (first entry,
// entry count, morph mask); per entry, (position delta, weight column) then (normal
// delta, 0). anim.xyz holds the geometry's first vertex, the vector of its
// first vertex in the bank and the vertex count; anim.w the column of its
// active morph mask. A part at rest costs one read. The weights are the skeleton's
// (LIVE_MORPH_WEIGHTS).
fn palette_vector(i: u32) -> vec4<f32> { return palettes[i >> 2u][i & 3u]; }

fn live_weight(rec: DrawRecord, k: u32) -> f32 {
    return palettes[rec.flags.y + LIVE_MORPH_WEIGHTS + (k >> 4u)][(k >> 2u) & 3u][k & 3u];
}

fn lip_delta(rec: DrawRecord, in: VsIn) -> mat2x3<f32> {
    var result = mat2x3<f32>(vec3<f32>(0.0), vec3<f32>(0.0));
    if ((rec.flags.x & FLAG_LIP_SYNC) != 0u && in.vertex >= rec.anim.x && in.vertex - rec.anim.x < rec.anim.z) {
        let moving = u32(live_weight(rec, rec.anim.w));
        if (moving == 0u) { return result; }
        let head = palette_vector(rec.anim.y + in.vertex - rec.anim.x);
        let first = u32(head.x);
        // (a bound on the bank's own data: no part has more live morphs)
        let count = min(u32(head.y), 64u);
        let mask = u32(head.z);
        var selected = mask & moving;
        for (var k = 0u; k < count; k++) {
            var i = k;
            // Bits follow bank order. The number of earlier entries at
            // this vertex is the offset of the next active one. A zero
            // mask keeps the linear walk (large parts or repeated deltas).
            if (mask != 0u) {
                if (selected == 0u) { break; }
                let below = (selected & (0u - selected)) - 1u;
                i = countOneBits(mask & below);
                selected &= selected - 1u;
            }
            let delta = palette_vector(first + 2u * i);
            let w = live_weight(rec, u32(delta.w));
            if (w != 0.0) {
                result[0] += delta.xyz * w;
                result[1] += palette_vector(first + 2u * i + 1u).xyz * w;
            }
        }
    }
    return result;
}

fn vertex_position(rec: DrawRecord, in: VsIn) -> vec3<f32> { return in.pos + lip_delta(rec, in)[0]; }

// Terrain reuses the unskinned parallel stream for two octahedral snorm16
// directions. See pack_terrain_frame: no extra buffer or vertex stride.
fn terrain_direction(bytes: vec4<u32>) -> vec3<f32> {
    let bits = bytes.x | (bytes.y << 8u) | (bytes.z << 16u) | (bytes.w << 24u);
    let p = unpack2x16snorm(bits);
    var n = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    if (n.z < 0.0) {
        n = vec3<f32>((vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(1.0), vec2<f32>(-1.0), p < vec2<f32>(0.0)), n.z);
    }
    return normalize(n);
}

// The terrain tangent: two snorm16 values in the first two unorm16 weights
// (types.rs pack_terrain_frame).
fn terrain_tangent(weights: vec4<f32>) -> vec3<f32> {
    let w = vec2<u32>(round(weights.xy * 65535.0));
    return terrain_direction(vec4<u32>(w.x & 0xffu, w.x >> 8u, w.y & 0xffu, w.y >> 8u));
}

fn vertex_normal(rec: DrawRecord, in: VsIn, delta: vec3<f32>) -> vec3<f32> {
    if ((rec.flags.x & FLAG_TERRAIN) != 0u) { return terrain_direction(in.joints); }
    return in.normal.xyz + delta;
}

// The tangent packed in the normal's w (aurora_render::pack_tangent): an
// angle in 127 steps around the normal, from the axis pair of
// tangent_basis (Duff et al. 2017), the handedness as its sign. Zero
// without one.
fn vertex_tangent(in: VsIn) -> vec4<f32> {
    let code = round(in.normal.w * 127.0);
    if (code == 0.0) {
        return vec4<f32>(0.0);
    }
    let n = normalize(in.normal.xyz);
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    let b1 = vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
    let b2 = vec3<f32>(b, s + n.y * n.y * a, -n.y);
    let angle = (abs(code) - 1.0) * (6.2831853 / 127.0);
    return vec4<f32>(b1 * cos(angle) + b2 * sin(angle), sign(code));
}

// textureUtilV.glsl tangent_space_transform, without the texture
// animation (an animated PBR face keeps the per-pixel frame, derived from
// its animated coordinates): the tangent turned back by the normal map's
// KHR rotation and flipped with the signs of its scale.
fn tangent_space_transform(t: vec3<f32>, w: f32, n: vec3<f32>, scale: vec2<f32>, rotation: f32) -> vec4<f32> {
    let scale_sign = sign(scale);
    var weights = vec2<f32>(cos(rotation), sin(rotation)) * scale_sign;
    weights.x += 1.0 - abs(sign(sign(weights.x) + 0.5 * sign(weights.y)));
    weights = normalize(weights);
    weights.y = -weights.y;
    let b = w * cross(n, t);
    return vec4<f32>(weights.x * t + weights.y * b, w * scale_sign.x * scale_sign.y);
}

// Skinning matrix of one mesh joint: owner joint world matrix times the
// mesh's inverse bind matrix (LLSkinningUtil::initSkinningMatrixPalette).
// Weather and pose tools are indexed by the original skeleton joint,
// even when a worn mesh uses a copy of its authored transform.
fn source_joint(joint: vec4<u32>) -> u32 {
    return select(joint.x, joint.y, joint.x >= SKELETON_ANCHOR);
}

fn joint_matrix(rec: DrawRecord, j: u32) -> mat4x4<f32> {
    let b = skin_binds[rec.flags.z + j];
    return palettes[rec.flags.y + b.joint.x] * b.inverse_bind;
}

// skin_products.wgsl writes three planes of matrices, in order: current
// and previous eye poses, then the current pose for shadow projections.
fn product_plane_size() -> u32 {
    return arrayLength(&avatar_data.products) / 3u;
}

// A zero offset requests the direct path. Check even the unused indices
// so a bad joint cannot read a matrix belonging to another mesh.
fn product_start(info: u32, j: vec4<u32>) -> u32 {
    let start = (info >> 1u) & 0x7ffffu;
    let count = info >> 20u;
    let fits = (start - 1u + count <= product_plane_size()) & all(j < vec4<u32>(count));
    return select(0u, start, fits);
}

fn weighted_products(base: u32, j: vec4<u32>, w: vec4<f32>, ws: f32) -> mat4x4<f32> {
    // With one full weight the normalized matrix is the joint itself.
    if (w.x == 1.0 && all(w.yzw == vec3<f32>(0.0))) {
        return avatar_data.products[base + j.x];
    }
    // Preserve the sum's order even with holes in the weights.
    let a = avatar_data.products[base + j.x] * w.x;
    let b = avatar_data.products[base + j.y] * w.y;
    if (w.z == 0.0 && w.w == 0.0) {
        if (w.y > 0.0) { return (a + b) * (1.0 / ws); }
        return a * (1.0 / ws);
    }
    let c = avatar_data.products[base + j.z] * w.z;
    let d = avatar_data.products[base + j.w] * w.w;
    var product = a;
    if (w.y > 0.0) { product += b; }
    if (w.z > 0.0) { product += c; }
    if (w.w > 0.0) { product += d; }
    return product * (1.0 / ws);
}

// Selected for Vulkan in object_shader_source. Metal also skips the rigid
// case above but keeps the original arithmetic for mixed weights.
fn weighted_products_sparse(base: u32, j: vec4<u32>, w: vec4<f32>, ws: f32) -> mat4x4<f32> {
    let first = avatar_data.products[base + j.x];
    // A vertex entirely attached to the first joint is already normalized.
    if (w.x == 1.0 && all(w.yzw == vec3<f32>(0.0))) {
        return first;
    }
    // Preserve the sum's order even with holes in the weights.
    var product = first * w.x;
    if (w.y > 0.0) { product += avatar_data.products[base + j.y] * w.y; }
    if (w.z > 0.0) { product += avatar_data.products[base + j.z] * w.z; }
    if (w.w > 0.0) { product += avatar_data.products[base + j.w] * w.w; }
    return product * (1.0 / ws);
}

// Linear blend skinning.
fn skin_matrix(rec: DrawRecord, j: vec4<u32>, w: vec4<f32>, invariant_position: bool) -> mat4x4<f32> {
    let ws = max(w.x + w.y + w.z + w.w, 1e-4);
    let start = product_start(rec.identity.z, j);
    if (start != 0u) {
        let offset = select(2u * product_plane_size(), 0u, invariant_position);
        return weighted_products(start - 1u + offset, j, w, ws);
    }
    var m = joint_matrix(rec, j.x) * w.x;
    if (w.y > 0.0) { m += joint_matrix(rec, j.y) * w.y; }
    if (w.z > 0.0) { m += joint_matrix(rec, j.z) * w.z; }
    if (w.w > 0.0) { m += joint_matrix(rec, j.w) * w.w; }
    return m * (1.0 / ws);
}

// `m` with its translation counted from `eye`.
fn from_eye(m: mat4x4<f32>, eye: vec3<f32>) -> mat4x4<f32> {
    var r = m;
    r[3] = vec4<f32>(r[3].xyz - eye, r[3].w);
    return r;
}

// Matrix of a vertex, placed relative to `eye`. What an avatar wears
// follows it without its records being written again: the scene keeps,
// beside each joint palette, the matrix that places the skeleton and the
// posed attachment points (rigid world matrices). A rigged mesh reads the
// first, a worn prim holds its placement relative to its point. The eye is
// taken away from the translation of the matrix that holds the place in
// the world (the record's, or its anchor's) before anything is multiplied.
fn placed_model(rec: DrawRecord, in: VsIn, eye: vec3<f32>, invariant_position: bool) -> mat4x4<f32> {
    if ((rec.flags.x & FLAG_SKINNED) != 0u) {
        let skin = skin_matrix(rec, in.joints, in.weights, invariant_position);
        if ((rec.flags.x & FLAG_ANCHORED) != 0u) {
            return from_eye(palettes[rec.flags.y + SKELETON_ANCHOR], eye) * skin;
        }
        return from_eye(rec.model, eye) * skin;
    }
    if ((rec.flags.x & FLAG_ANCHORED) != 0u) {
        return from_eye(palettes[rec.flags.y], eye) * rec.model;
    }
    return from_eye(rec.model, eye);
}

// placed_model as the last frame drew it (motion_history.rs): its
// palettes and the record's matrix of then.
fn prev_joint_matrix(rec: DrawRecord, j: u32) -> mat4x4<f32> {
    let b = skin_binds[rec.flags.z + j];
    return prev_palettes[rec.flags.y + b.joint.x] * b.inverse_bind;
}

fn prev_skin_matrix(rec: DrawRecord, j: vec4<u32>, w: vec4<f32>) -> mat4x4<f32> {
    let ws = max(w.x + w.y + w.z + w.w, 1e-4);
    let start = product_start(rec.identity.z, j);
    if (start != 0u) {
        return weighted_products(start - 1u + product_plane_size(), j, w, ws);
    }
    var m = prev_joint_matrix(rec, j.x) * w.x;
    if (w.y > 0.0) { m += prev_joint_matrix(rec, j.y) * w.y; }
    if (w.z > 0.0) { m += prev_joint_matrix(rec, j.z) * w.z; }
    if (w.w > 0.0) { m += prev_joint_matrix(rec, j.w) * w.w; }
    return m * (1.0 / ws);
}

fn prev_placed_model(rec: DrawRecord, in: VsIn, eye: vec3<f32>) -> mat4x4<f32> {
    let model = prev_models[in.instance];
    if ((rec.flags.x & FLAG_SKINNED) != 0u) {
        let skin = prev_skin_matrix(rec, in.joints, in.weights);
        if ((rec.flags.x & FLAG_ANCHORED) != 0u) {
            return from_eye(prev_palettes[rec.flags.y + SKELETON_ANCHOR], eye) * skin;
        }
        return from_eye(model, eye) * skin;
    }
    if ((rec.flags.x & FLAG_ANCHORED) != 0u) {
        return from_eye(prev_palettes[rec.flags.y], eye) * model;
    }
    return from_eye(model, eye);
}

// Soft-tissue contact mesh deformation (enhanced_physics.rs `write_soft_deform`):
// evaluates plush, strain-bounded surface cushioning and subtle volume-preserving
// rim swell in skeleton space (`feet ≈ 0`, Euclidean metres) for breasts, belly
// and butt, strictly gated to trunk skinning joints (excluding arms, hands,
// shoulders, head and legs) and smoothly capped to prevent flattening or collapse.
fn soft_palette(idx: u32, use_prev: bool) -> mat4x4<f32> {
    if (use_prev) {
        return prev_palettes[idx];
    }
    return palettes[idx];
}

fn trunk_joint_allowed(m3: mat4x4<f32>, j: u32) -> bool {
    if (j >= 208u) {
        return false;
    }
    let bucket = j / 24u;
    let lane = bucket & 3u;
    var v = m3[0];
    if (bucket >= 8u) {
        v = m3[2];
    } else if (bucket >= 4u) {
        v = m3[1];
    }
    let word_f = select(select(v.x, v.y, lane == 1u), select(v.z, v.w, lane == 3u), lane >= 2u);
    let bits = u32(word_f);
    return ((bits >> (j % 24u)) & 1u) != 0u;
}

// Trunk and proximal-thigh eligibility are separate. Only the cheek field
// may cross the pelvis/leg weight transition at the gluteal fold.
fn soft_skin_factors(bind_base: u32, mask: mat4x4<f32>, joints: vec4<u32>, weights: vec4<f32>) -> vec2<f32> {
    var eligible = vec2<f32>(0.0);
    let ws = max(dot(weights, vec4<f32>(1.0)), 1e-4);
    for (var i = 0u; i < 4u; i++) {
        if (weights[i] > 0.0) {
            let joint = skin_binds[bind_base + joints[i]].joint.x;
            let trunk = trunk_joint_allowed(mask, joint);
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

fn soft_ramp(u: f32, eps: f32) -> f32 {
    if (u <= -eps) {
        return 0.0;
    }
    if (u < eps) {
        let t = u + eps;
        return (t * t) / (4.0 * eps);
    }
    return u;
}

fn soft_max(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return max(a, b) + h * h * k * 0.25;
}

fn soft_cap_disp(v: vec3<f32>, max_len: f32) -> vec3<f32> {
    let len = length(v);
    if (len <= 1e-6 || max_len <= 1e-6) {
        return vec3<f32>(0.0);
    }
    let capped = min(len, max_len);
    return v * (capped / len);
}

fn soft_rim_envelope(s: f32) -> f32 {
    if (s <= 0.0 || s >= 4.0) {
        return 0.0;
    }
    return s * s * exp(2.0 * (1.0 - s)) * (1.0 - smoothstep(2.6, 4.0, s));
}

fn soft_dome(q: f32, inv_r: f32) -> f32 {
    if (inv_r <= 0.0 || q >= 1.0) {
        return 0.0;
    }
    return 1.0 - smoothstep(0.15, 1.0, q);
}

fn avatar_soft_compliance(
    m0: mat4x4<f32>,
    m1: mat4x4<f32>,
    m2: mat4x4<f32>,
    p_skel: vec3<f32>,
    trunk_factor: f32,
) -> vec4<f32> {
    let q0 = length(p_skel - m0[0].xyz) * m0[0].w;
    let q1 = length(p_skel - m0[1].xyz) * m0[1].w;
    let q2 = length(p_skel - m0[2].xyz) * m0[2].w;
    let q3 = length(p_skel - m0[3].xyz) * m1[3].x;

    let w0 = soft_dome(q0, m0[0].w);
    let w1 = soft_dome(q1, m0[1].w);
    let w2 = soft_dome(q2, m0[2].w);
    let w3 = soft_dome(q3, m1[3].x);

    let g_chest = smoothstep(SOFT_CHEST_START, SOFT_CHEST_START + 0.080, dot(p_skel - m1[0].xyz, m2[0].xyz));
    let g_torso = smoothstep(SOFT_TORSO_START, SOFT_TORSO_START + 0.080, dot(p_skel - m1[1].xyz, m2[1].xyz));
    let g_butt = smoothstep(m2[2].w, m2[2].w + 0.090, dot(p_skel - m1[2].xyz, m2[2].xyz));

    return vec4<f32>(w0 * g_chest, w1 * g_chest, w2 * g_torso, w3 * g_butt) * (m1[3].z * trunk_factor);
}

// For a loaded broad surface, reduce variation in depth across the contact
// patch. Spread displaced tissue in the tangent plane with a rounded shoulder.
fn breast_press_offset(delta: vec3<f32>, normal: vec3<f32>, gap: f32, width: f32,
                       limit: f32, load: f32, rim: f32) -> vec3<f32> {
    let tangent = (delta - normal * dot(delta, normal)) / width;
    let edge = tangent * exp(0.5 * (1.0 - dot(tangent, tangent)));
    let band = exp(-pow(max(gap, 0.0) / 0.065, 2.0));
    let flatten = 0.70 * soft_ramp(-gap, 0.016) + min(0.34 * load, 0.54 * limit) * band;
    let knee = 0.36 * limit;
    let lift = min(flatten, limit) + knee * tanh(max(flatten - limit, 0.0) / max(knee, 1e-5));
    let spread = min(0.60 * limit, 0.18 * load + 1.15 * rim) * band;
    return normal * lift + edge * spread;
}

fn avatar_soft_offset(
    rec: DrawRecord,
    base: u32,
    joints: vec4<u32>,
    weights: vec4<f32>,
    skinned: vec3<f32>,
    use_prev: bool,
) -> vec3<f32> {
    let idx = base + AVATAR_SOFT_DEFORM;
    let m0 = soft_palette(idx, use_prev);
    if (m0[3][3] != AVATAR_SOFT_MARK) {
        return vec3<f32>(0.0);
    }
    let m3 = soft_palette(idx + 3u, use_prev);
    let factors = soft_skin_factors(rec.flags.z, m3, joints, weights);
    if (factors.y <= 1e-4) {
        return vec3<f32>(0.0);
    }
    let m1 = soft_palette(idx + 1u, use_prev);
    let m2 = soft_palette(idx + 2u, use_prev);
    // Measure contact gaps on the moving skin. A pressed patch should
    // follow the collider through the rebound.
    let chest = chest_motion_offset(soft_palette(idx + CHEST_MOTION_SLOT, use_prev), m0, m1[0].xyz, m2, skinned, factors.x);
    let frame = soft_palette(idx + 10u, use_prev);
    let follow = chest + lower_motion_offset(soft_palette(idx + LOWER_MOTION_SLOT, use_prev), m0, m1, m2[1].xyz, frame, skinned, factors);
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
    let part_gain = vec4<f32>(1.0) - m3[2].yyzw;
    var comp = avatar_soft_compliance(m0, m1, m2, p_skel, factors.x) * part_gain;
    comp.w = max(comp.w, (lobes.x + lobes.y) * m1[3].z * part_gain.w * select(0.0, 1.0, m1[3].x > 0.0));
    let c_peak = max(max(comp.x, comp.y), max(comp.z, comp.w));
    if (c_peak <= 1e-4) {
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
        let mc = soft_palette(idx + 4u + k, use_prev);
        let masked = clamp(comp * mc[2], vec4<f32>(0.0), vec4<f32>(1.0));
        let om = vec4<f32>(1.0) - masked;
        let c = 1.0 - om.x * om.y * om.z * om.w;
        if (c <= 1e-4) {
            continue;
        }
        let bulge_amp = mc[3].x;
        let inv_rim = min(mc[3].y, 24.0);
        let eps = 0.018;
        let mass = max(dot(masked, vec4<f32>(1.0)), 1e-6);
        let slider = dot(masked, m2[3]) / mass;
        // Strain-safe direct surface gain keeps the deformation Jacobian strictly
        // diffeomorphic (zero polygon folding/crunching even on 90-degree side presses).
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
            if (patch_w <= 1e-3) {
                continue;
            }
            let gap = max(z_n, 0.0) / 0.072;
            let carried = load * exp(-gap * gap);
            let direct = surface_gain * min(soft_ramp(-z_n, max(eps, 0.032)), 0.055);
            let pressure = soft_max(carried, direct, 0.010) * depth_w * patch_w;
            let pen = limit * tanh(pressure / max(limit, 1e-5));
            let t_smooth = tan_v * inverseSqrt(r_tan2 + 0.038 * 0.038);
            let push_p = normalize(n_c * 0.78 - body_out * 0.28);
            let spread = 0.09 * pen;
            var rim = vec3<f32>(0.0);
            if (z_n > 0.0 && bulge_amp > 0.0) {
                let env = soft_rim_envelope(z_n * inv_rim) * patch_w;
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

            // Smooth blend from narrow Bento fingers (< 1 cm, fine = 1) to broad limbs & spheres (> 3.2 cm, fine = 0).
            let fine = 1.0 - smoothstep(0.010, 0.032, r_col);
            let core_r = clamp(0.45 * r_col + 0.024, 0.026, 0.055);
            let t_smooth = tan_v * inverseSqrt(r_tan2 + core_r * core_r);
            let broad_dir = normalize(-out_axis * 0.82 + t_smooth * 0.42);
            let fine_dir = normalize(-out_axis + t_smooth * 0.15);
            let push_dir = normalize(mix(broad_dir, fine_dir, fine));

            // Broad pillow cushion (C-infinity, deep overlap safe, zero tangential pile-up).
            let broad_eps = max(eps, 0.032);
            let depth_w_broad = smoothstep(-0.28, -0.16, signed_d);
            let gap_broad = max(signed_d, 0.0) / 0.072;
            let carried_broad = load * exp(-gap_broad * gap_broad);
            let direct_broad = surface_gain * min(soft_ramp(-signed_d, broad_eps), 0.055);
            let press_broad = soft_max(carried_broad, direct_broad, 0.010) * depth_w_broad;

            // Smooth Gaussian adipose dimple for narrow finger pokes: uniform-depth axial slab keeps
            // layered clothing in lockstep with skin while spanning 4–5 polygon rings smoothly.
            let dimple_sigma = clamp(1.80 * r_col + 0.016, 0.028, 0.050);
            let bell_r = exp(-r_tan2 / (dimple_sigma * dimple_sigma));
            let z_pen = soft_ramp(z_b + r_col, 0.028);
            let z_gate_fine = smoothstep(-r_col - 0.065, -r_col - 0.005, z_b)
                * (1.0 - smoothstep(0.028, 0.095, z_b));
            let fine_gain = 0.36 * slider / (0.65 + 0.45 * slider);
            let press_fine = min(soft_max(load * 0.92, fine_gain * z_pen, 0.008), 0.022)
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
                let env = soft_rim_envelope(rim_dist * min(inv_rim, 18.0)) * z_rim_gate;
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
        // Smooth partition-of-unity blend (`denom >= 1.0`): a single indenter fades
        // smoothly with zero `1/0.04` fringe cliff, while overlapping indenters average cleanly.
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
    total /= soft_max(support, 1.0, 0.25);
    if (has_fingers) {
        total += finger_offset(base, counts, p_skel, comp, use_prev);
    }
    return motion + soft_cap_disp(total, max_d_region + firm_room);
}

fn has_soft_deform(rec: DrawRecord) -> bool {
    return rec.hair.w != 1u && (rec.flags.x & (FLAG_SKINNED | FLAG_ANCHORED)) == (FLAG_SKINNED | FLAG_ANCHORED)
        && palettes[rec.flags.y + AVATAR_SOFT_DEFORM][3][3] == AVATAR_SOFT_MARK;
}

// GPU hair weight-transfer & multi-strand colliding physics (hair_physics.rs `write_hair_deform`):
// transfers hair vertices smoothly away from rigid body weights into a 6-strand x 4-link
// colliding guide cage + 10 live tapered body capsules & world obstacles in skeleton space.
fn hair_skel_base(rec: DrawRecord) -> u32 {
    if (rec.hair.x == 1u) {
        return rec.flags.y;
    }
    return rec.flags.y - rec.flags.y % PALETTE_STRIDE;
}

fn has_hair_physics(rec: DrawRecord, use_prev: bool) -> bool {
    let mode = rec.hair.x;
    if (mode == 0u || (rec.flags.x & FLAG_ANCHORED) == 0u) {
        return false;
    }
    if (mode == 1u && (rec.flags.x & FLAG_SKINNED) == 0u) {
        return false;
    }
    let idx = hair_skel_base(rec) + AVATAR_HAIR_PHYSICS;
    let m0 = soft_palette(idx, use_prev);
    // Rigged hair can still need its saved joint pose with the guides off.
    return m0[3][3] == AVATAR_HAIR_MARK || (mode == 1u && m0[3].y > 0.0);
}

fn hair_joint_group(h_base: u32, j: u32, use_prev: bool) -> u32 {
    if (j >= 192u) {
        return 9u;
    }
    let word_idx = j / 6u;
    let lane = j - word_idx * 6u;
    let m = soft_palette(h_base + 11u + (word_idx >> 4u), use_prev);
    let col = (word_idx >> 2u) & 3u;
    let row = word_idx & 3u;
    let v = m[col];
    let word_f = select(select(v.x, v.y, row == 1u), select(v.z, v.w, row == 3u), row >= 2u);
    return (u32(word_f) >> (lane * 4u)) & 15u;
}

fn hair_rodrigues(v: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let ang = length(r);
    if (ang <= 1e-5) {
        return v;
    }
    let k = r / ang;
    let c = cos(ang);
    let s = sin(ang);
    return v * c + cross(k, v) * s + k * (dot(k, v) * (1.0 - c));
}

fn hair_smootherstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / max(e1 - e0, 1e-5), 0.0, 1.0);
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn hair_soft_max0(a: f32, b: f32, k: f32) -> f32 {
    let m = max(a, b);
    let mn = min(a, b);
    if (mn <= 1e-6) {
        return m;
    }
    let h = max(k - (m - mn), 0.0) / k;
    let fade = smoothstep(0.0, k, mn);
    return m + h * h * k * 0.25 * fade;
}

fn hair_soft_min(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return max(min(a, b) - h * h * k * 0.25, 0.0);
}

fn hair_hermite(p0: vec3<f32>, p1: vec3<f32>, m0: vec3<f32>, m1: vec3<f32>, t: f32) -> vec3<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return (2.0 * t3 - 3.0 * t2 + 1.0) * p0
        + (t3 - 2.0 * t2 + t) * m0
        + (-2.0 * t3 + 3.0 * t2) * p1
        + (t3 - t2) * m1;
}

fn hair_eval_spline(s_disp: mat4x4<f32>, u: f32) -> vec3<f32> {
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
        return hair_hermite(vec3<f32>(0.0), v0, g0 * w0, g1 * w0, t);
    } else if (u <= d1) {
        let t = clamp((u - d0) / w1, 0.0, 1.0);
        return hair_hermite(v0, v1, g1 * w1, g2 * w1, t);
    } else if (u <= d2) {
        let t = clamp((u - d1) / w2, 0.0, 1.0);
        return hair_hermite(v1, v2, g2 * w2, g3 * w2, t);
    } else if (u <= d3) {
        let t = clamp((u - d2) / w3, 0.0, 1.0);
        return hair_hermite(v2, v3, g3 * w3, g4 * w3, t);
    }
    let extra = clamp((u - d3) / max(w3, 0.04), 0.0, 0.75);
    return v3 + (v3 - v2) * extra;
}

// Constant across a connected card. Welded hair also gets a continuous
// response field in head-rest space, so a UV or material seam cannot split it.
fn hair_card_response(ident: vec4<u32>, vertex: u32, rel: vec3<f32>) -> vec4<f32> {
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
fn hair_contact_weight(lane: vec4<f32>, rel: vec3<f32>, u: f32, length_m: f32) -> f32 {
    let along = clamp(u / length_m, 0.0, 1.0);
    let reach = smoothstep(0.16, 0.62, along);
    let side = dot(lane.xyz, rel) / max(lane.w * (0.70 + 0.30 * along * along), 1e-4);
    return sign(side) * smoothstep(0.0, 1.0, abs(side)) * reach;
}

fn hair_cap_push(p: vec3<f32>, a: vec3<f32>, ra: f32, b: vec3<f32>, rb: f32) -> vec3<f32> {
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
    let pen = soft_ramp(r - d, 0.006);
    if (pen > 1e-5) {
        let center_fade = smoothstep(0.06 * r, 0.62 * r, d);
        return (diff / max(d, 1e-4)) * (pen * center_fade);
    }
    return vec3<f32>(0.0);
}

// A surface can compress the bundle without projecting every layer onto one plane.
fn hair_support_clearance(rest_gap: f32, load: f32, thickness: f32) -> f32 {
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

fn hair_torso_cap_push(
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
    let clearance = hair_support_clearance(length(before - q) - r, load, 0.011);
    let pen = soft_ramp(r + clearance - d, 0.008);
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
        let tilt = anti_tunnel * hair_smootherstep(-0.10, 0.65, fwd_n);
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
fn hair_body_map_push(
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
    let clearance = skin_margin + hair_support_clearance(rest_gap, load, 0.011);
    let depth = r_surf + clearance - r_cur;
    let rear_recovery = back_lock * smoothstep(0.15, 0.35, back_lock) * max(dx, 0.0);
    let front_recovery = fl * smoothstep(0.15, 0.35, fl) * max(-dx, 0.0);
    let recovery = 1.35 * max(rear_recovery, front_recovery);
    let pen_rad = depth + smoothstep(0.0, 0.018, depth) * max(recovery - depth, 0.0);
    let pen_perp = pen_rad * max(dot(n_surf, e_r), 0.45);
    let pen = soft_ramp(pen_perp, 0.003) * end_w;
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
        let tilt = anti_tunnel * hair_smootherstep(-0.10, 0.65, fwd_n);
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
    let amount = min(soft_ramp((hit.x - r - h) * scale / len + 0.002, 0.003), 0.11 * scale);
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
    let shift = soft_ramp(dot(point - origin, normal) + 0.070 * hs, 0.020 * hs);
    if (w * shift > 0.0) {
        let drop = soft_ramp(down, 0.018 * hs);
        let slide = length(vec2<f32>(drop, shift)) - drop;
        return point - (normal * shift + cross(normal, left) * slide) * w;
    }
    return point;
}

fn hair_live_push(hit: vec2<f32>, point: vec3<f32>, normal: vec3<f32>, fallback: vec3<f32>, gain: f32) -> vec3<f32> {
    if (hit.y <= 0.0) { return fallback; }
    let travel = min(soft_ramp(hit.x + 0.002 - dot(point, normal), 0.003), 0.24) * gain;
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
        let hit = soft_ramp(height + 0.002 - dx - behind, 0.006);
        best = hair_soft_max0(best, hit, 0.007);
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

fn hair_front_cap_push(
    p: vec3<f32>, a: vec3<f32>, ra: f32, b: vec3<f32>, rb: f32,
    forward: vec3<f32>, before: vec3<f32>, allow_front: f32,
) -> vec3<f32> {
    let radial = hair_cap_push(p, a, ra, b, rb);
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
    let outward = min(soft_ramp(surface - depth, 0.007), 0.095);
    return mix(radial, forward * outward, patch_weight * front_weight);
}


fn hair_obs_push(p: vec3<f32>, pt: vec3<f32>, sr: f32, n: vec3<f32>, ext: f32, before: vec3<f32>, rest_pose: vec4<f32>) -> vec3<f32> {
    if (ext <= 1e-4) {
        return vec3<f32>(0.0);
    }
    if (sr > 1e-4) {
        let c = pt - n * sr;
        let diff = p - c;
        let d = length(diff);
        let outward = diff / max(d, 1e-4);
        let load = rest_pose.w * smoothstep(0.55, 0.90, dot(outward, rest_pose.xyz));
        let clearance = hair_support_clearance(length(before - c) - sr, load, 0.017);
        let pen = soft_ramp(sr + 0.003 + clearance - d, 0.006);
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
            let clearance = hair_support_clearance(dot(before - pt, n), load, 0.017);
            let pen = min(soft_ramp(0.003 + clearance - sd, 0.006), 0.055) * depth_w * edge_w;
            if (pen > 1e-5) {
                return n * pen;
            }
        }
    }
    return vec3<f32>(0.0);
}

fn hair_inv_ortho(anchor: mat4x4<f32>, p_world: vec3<f32>) -> vec3<f32> {
    let d = p_world - anchor[3].xyz;
    let a0 = anchor[0].xyz;
    let a1 = anchor[1].xyz;
    let a2 = anchor[2].xyz;
    return vec3<f32>(
        dot(d, a0) / max(dot(a0, a0), 1e-6),
        dot(d, a1) / max(dot(a1, a1), 1e-6),
        dot(d, a2) / max(dot(a2, a2), 1e-6),
    );
}

struct HairEval {
    pos: vec3<f32>,
    rot: vec3<f32>,
};

// Set by the vertex path and false for the shared skin pass, which
// binds precomputed transforms in place of the previous pose.
var<private> cached_hair_active: bool;
var<private> cached_soft_active: bool;
var<private> cached_hair_rot: vec3<f32>;
var<private> cached_soft_skin: mat4x4<f32>;
var<private> cached_soft_p_skel: vec3<f32>;
var<private> cached_soft_d0: vec3<f32>;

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
    return point - tangent * (min(factor, 0.15) * long_w * hair_smootherstep(0.05, 0.15, tether.w));
}

fn eval_hair_skel(rec: DrawRecord, in: VsIn, vp: vec4<f32>, rec_model: mat4x4<f32>, use_prev: bool, need_rot: bool) -> HairEval {
    let skel_base = hair_skel_base(rec);
    let h_base = skel_base + AVATAR_HAIR_PHYSICS;
    let h0 = soft_palette(h_base, use_prev);
    let h_posed = soft_palette(h_base + 1u, use_prev);
    let h_inv = soft_palette(h_base + 2u, use_prev);

    var p_orig = vec3<f32>(0.0);
    var p_head_rest = vec3<f32>(0.0);
    if (rec.hair.x == 1u) {
        let simulated = h0[3].w == AVATAR_HAIR_MARK;
        let binding = vec2<u32>(h0[3].xy);
        var ws = 0.0;
        for (var i = 0u; i < 4u; i++) {
            let wi = in.weights[i];
            if (wi > 0.0) {
                let b = skin_binds[rec.flags.z + in.joints[i]];
                // Sample BUTT before the bounce. Use the original joint to undo
                // the pelvis pose, including for partially weighted hair tips.
                let pose_joint = select(b.joint.x, binding.y, b.joint.x == binding.x);
                let jm = soft_palette(skel_base + pose_joint, use_prev) * b.inverse_bind;
                let qi = (jm * vp).xyz;
                p_orig += qi * wi;
                ws += wi;
                if (!simulated) { continue; }
                let grp = hair_joint_group(h_base, b.joint.x, use_prev);
                var ph_i: vec3<f32>;
                if (grp == 0u || grp > 8u) {
                    ph_i = (h_inv * vec4<f32>(qi, 1.0)).xyz;
                } else {
                    ph_i = (soft_palette(h_base + 2u + grp, use_prev) * vec4<f32>(qi, 1.0)).xyz;
                }
                p_head_rest += ph_i * wi;
            }
        }
        let inv_w = 1.0 / max(ws, 1e-4);
        p_orig *= inv_w;
        if (!simulated) { return HairEval(p_orig, vec3<f32>(0.0)); }
        p_head_rest *= inv_w;
    } else {
        let att_pal = soft_palette(rec.flags.y, use_prev);
        let p_world = (att_pal * rec_model * vp).xyz;
        let skel_anchor = soft_palette(skel_base + SKELETON_ANCHOR, use_prev);
        p_orig = hair_inv_ortho(skel_anchor, p_world);
        p_head_rest = (h_inv * vec4<f32>(p_orig, 1.0)).xyz;
    }

    let skull_c = h0[0].xyz;
    let skull_r = max(vec3<f32>(h0[0].w, h0[1].x, h0[1].y), vec3<f32>(0.05));
    let hs = clamp(skull_r.x / 0.118, 0.65, 1.65);
    let rel = p_head_rest - skull_c;
    // Close-hugging C2 asymmetric cranium dome: smoothly blends upper cap into compact base
    // with ZERO discontinuous step at rel.z = 0, then joins the anatomical hairline drop via
    // a C1 fillet (`hair_soft_max0`) so weighted-to-physics falloff is silky with zero kinks!
    let rz_t = hair_smootherstep(-0.055 * hs, 0.065 * hs, rel.z);
    let rz = mix(skull_r.z * 0.56, skull_r.z, rz_t);
    let r_eff = vec3<f32>(skull_r.x, skull_r.y, rz);
    let r_avg = (r_eff.x + r_eff.y + r_eff.z) * 0.33333334;
    let d_scalp = max(length(rel / r_eff) - 1.0, 0.0) * r_avg;
    let front_t = hair_smootherstep(-0.065 * hs, 0.055 * hs, rel.x);
    let z_line = mix(-0.032, 0.026, front_t) * hs;
    let d_drop = max(z_line - p_head_rest.z, 0.0);
    let base_away = hair_soft_max0(d_scalp, d_drop, 0.032 * hs);
    let front_side = hair_smootherstep(-0.005 * hs, 0.060 * hs, rel.x + 0.50 * abs(rel.y));
    let detached = hair_smootherstep(0.006 * hs, 0.031 * hs, d_scalp);
    let fall = max(0.060 * hs - rel.z, 0.0);
    let fringe = min(1.35 * fall + d_scalp, 0.22 * hs);
    let s_away = base_away + front_side * detached * max(fringe - base_away, 0.0);
    let rel_start = h0[1].z; // ~0.008 m: starts feather-soft right near the skull!
    let rel_end = h0[1].w;   // ~0.195 m: wide silky C2 flex transition into free physics!
    let strength = h0[2].x;
    // Strip rigid body weights (`mNeck`/`mChest`/`mTorso`) close to the skull (`0.5..7.0 cm`)
    // so upper hair NEVER gets tugged toward an un-turned chest and snapped back to physics,
    // while `flex_w` feathers smoothly across the full ~19 cm in one clean monotonic C2 curve!
    let release_w = hair_smootherstep(rel_start * 0.6, rel_start + 0.062, s_away) * strength;
    let flex_w = hair_smootherstep(rel_start, rel_end, s_away) * strength;

    let p_head_rigid = (h_posed * vec4<f32>(p_head_rest, 1.0)).xyz;
    var p_skel = mix(p_orig, p_head_rigid, release_w);
    let hair_rest = p_skel;
    // Share the guide and the shoulder route across a hanging strip.
    // Retain the original point for its width, curls and surface clearance.
    let card = hair_card_response(rec.hair, in.vertex, rel);
    let follow = smoothstep(0.025 * hs, 0.135 * hs, s_away);
    let guide_delta = vec3<f32>(card.yz * (0.96 * follow), 0.0);
    let guide_rel = rel + guide_delta;
    // Keep face-length fringe loose for hand contact. Use guide length
    // to tighten longer locks without changing reach partway down a lock.
    let rear_guide = 1.0 - hair_smootherstep(-0.065 * hs, 0.0, guide_rel.x);
    var long_w = 0.0;
    var tether = vec4<f32>(0.0);
    var hair_axis = vec3<f32>(0.0);
    var rot_vec = vec3<f32>(0.0);

    if (flex_w > 1e-4) {
        // Horizontal + downward azimuth direction avoids top-crown singularity and smoothly
        // blends front bangs, side locks, and back ponytail without sharp zone seams.
        let dir_h = normalize(vec3<f32>(guide_rel.xy, min(rel.z, -0.02)) + vec3<f32>(0.0, 0.0, -1e-4));
        let response = card.x;
        let u_away = max(s_away - rel_start * 0.40, 0.0);
        let twist_axis_raw = (h_posed * vec4<f32>(0.0, 0.0, -1.0, 0.0)).xyz;
        let twist_axis = select(vec3<f32>(0.0, 0.0, -1.0), normalize(twist_axis_raw), dot(twist_axis_raw, twist_axis_raw) > 1e-6);
        var disp_acc = vec3<f32>(0.0);
        var root_acc = vec3<f32>(0.0);
        var spine_acc = vec3<f32>(0.0);
        var bend_acc = vec3<f32>(0.0);
        var zone_acc = vec3<f32>(0.0);
        var rot_acc = vec3<f32>(0.0);
        var independent_acc = 0.0;
        var length_acc = 0.0;
        var twist_acc = 0.0;
        var w_acc = 0.0;
        for (var si = 0u; si < 6u; si++) {
            let s_disp = soft_palette(h_base + 13u + 2u * si, use_prev);
            let s_meta = soft_palette(h_base + 14u + 2u * si, use_prev);
            let act = s_meta[3].w;
            if (act <= 1e-4) {
                continue;
            }
            let cos_a = max(dot(dir_h, s_meta[0].xyz), 0.0);
            let w_s = act * pow(cos_a + 0.08, s_meta[0].w);
            let root_h = s_meta[1].xyz;
            let total_len = max(s_meta[1].w, 0.08);
            length_acc += w_s * total_len;
            let u = hair_soft_min(length(p_head_rest + guide_delta - root_h), u_away * 1.55, 0.050);
            var curve = s_disp + soft_palette(h_base + 34u + si, use_prev) * response;
            let lane = soft_palette(h_base + 61u + si / 4u, use_prev)[si % 4u];
            var lane_cross = 0.0;
            var lane_side = 0u;
            if (lane.w > 0.0) {
                lane_cross = hair_contact_weight(lane, p_head_rest + guide_delta - root_h, u, total_len);
                lane_side = select(0u, 1u, lane_cross > 0.0);
                curve += soft_palette(h_base + 43u + 2u * si + lane_side, use_prev) * abs(lane_cross);
                independent_acc += abs(lane_cross) * w_s;
            }
            disp_acc += hair_eval_spline(curve, u) * w_s;
            root_acc += root_h * w_s;
            let tip_s = (h_posed * vec4<f32>(root_h + vec3<f32>(0.0, 0.0, -total_len), 1.0)).xyz + s_disp[3].xyz;
            let root_s = (h_posed * vec4<f32>(root_h, 1.0)).xyz;
            let sp_v = tip_s - root_s;
            let sp_dir = select(vec3<f32>(0.0, 0.0, -1.0), normalize(sp_v), dot(sp_v, sp_v) > 1e-6);
            spine_acc += sp_dir * w_s;
            let u_norm = clamp(u / total_len, 0.0, 1.0);
            let bend_rot = mix(s_meta[2].xyz * min(2.0 * u_norm, 1.0), s_meta[3].xyz, clamp(2.0 * u_norm - 1.0, 0.0, 1.0));
            bend_acc += bend_rot * w_s;
            if (need_rot) {
                let turns = palettes[h_base + 40u + si / 2u];
                var mid = s_meta[2].xyz + turns[2u * (si % 2u)].xyz * response;
                var tip = s_meta[3].xyz + turns[2u * (si % 2u) + 1u].xyz * response;
                if (lane.w > 0.0) {
                    let edge_turns = palettes[h_base + 55u + si];
                    mid += edge_turns[2u * lane_side].xyz * abs(lane_cross);
                    tip += edge_turns[2u * lane_side + 1u].xyz * abs(lane_cross);
                }
                let n_bend = mix(mid * min(2.0 * u_norm, 1.0), tip, clamp(2.0 * u_norm - 1.0, 0.0, 1.0));
                rot_acc += (n_bend + twist_axis * (s_meta[2].w * u_norm)) * w_s;
            }
            zone_acc += s_meta[0].xyz * w_s;
            twist_acc += (s_meta[2].w * u_norm) * w_s;
            w_acc += w_s;
        }
        if (w_acc > 1e-4) {
            let inv_w = 1.0 / w_acc;
            if (need_rot) {
                rot_vec = (rot_acc * inv_w) * flex_w;
            }
            let disp = (disp_acc * inv_w) * flex_w;
            let root_posed = (h_posed * vec4<f32>(root_acc * inv_w, 1.0)).xyz;
            let v_rest = p_skel - root_posed;
            let r_rest = length(v_rest);
            let p_moved = p_skel + disp;
            let v_new = p_moved - root_posed;
            let r_new = length(v_new);
            // Arc-length-preserving rotational transport: prevents linear chord shrinking during
            // large 60-90 deg head turns & shoulder sweeps while leaving rest pose exact.
            let arc_w = flex_w * (1.0 - clamp(independent_acc * inv_w, 0.0, 1.0))
                * hair_smootherstep(0.05, 0.14, r_rest)
                * (1.0 - smoothstep(0.96, 1.01, r_new / max(r_rest, 1e-4)));
            // A guide can fold close to its root. Bound the gain of length
            // recovery there so tiny angular differences cannot stretch a card.
            let shortfall = max(r_rest - r_new, 0.0);
            let restore = 0.70 * arc_w * shortfall / max(r_new + 0.80 * shortfall, 1e-4);
            p_skel = root_posed + v_new * (1.0 + restore);

            // Cosserat ribbon cross-section alignment: un-tilts the hair ribbon width axis (`t_w`,
            // tangent to the head circumference and strictly zero along the radial spine) out of
            // the tilted head frame into the live gravity-draped strand frame (C2 smooth, Lipschitz = 1.0).
            let cross_ramp = hair_smootherstep(0.05, 0.15, r_rest);
            let bend_rad = (bend_acc * inv_w) * (flex_w * cross_ramp);
            if (dot(bend_rad, bend_rad) > 1e-6) {
                let t_h_raw = vec3<f32>(-zone_acc.y, zone_acc.x, 0.0);
                let t_h = select(vec3<f32>(0.0, 1.0, 0.0), normalize(t_h_raw), dot(t_h_raw, t_h_raw) > 1e-6);
                let t_w_raw = (h_posed * vec4<f32>(t_h, 0.0)).xyz;
                let t_w = select(vec3<f32>(0.0, 1.0, 0.0), normalize(t_w_raw), dot(t_w_raw, t_w_raw) > 1e-6);
                let cross_off = clamp(dot(v_rest, t_w), -0.075, 0.075);
                if (abs(cross_off) > 1e-4) {
                    let r_scaled = t_w * cross_off;
                    p_skel += hair_rodrigues(r_scaled, bend_rad) - r_scaled;
                }
            }

            // 3D Cosserat axial ribbon twist: gently rolls & untwists hair cross-sections around
            // the strand spine (bounded isometric rotation, Lipschitz = 1.0, zero card stretching).
            let twist_rad = (twist_acc * inv_w) * (flex_w * cross_ramp);
            if (abs(twist_rad) > 1e-4 && dot(spine_acc, spine_acc) > 1e-6) {
                let spine_axis = normalize(spine_acc);
                let v_cur = p_skel - root_posed;
                let along = dot(v_cur, spine_axis);
                let r_lat = v_cur - spine_axis * along;
                let lat_len = length(r_lat);
                if (lat_len > 1e-4) {
                    let lat_scale = min(1.0, 0.115 / lat_len);
                    let r_rot = hair_rodrigues(r_lat, spine_axis * (twist_rad * lat_scale));
                    p_skel = root_posed + spine_axis * along + r_rot;
                }
            }
            // Include ribbon alignment in the reach constraint. The small
            // allowance leaves ordinary bending and short fringe alone.
            let reach_w = mix(smoothstep(0.32 * hs, 0.43 * hs, length_acc * inv_w), 1.0, rear_guide);
            long_w = reach_w * hair_smootherstep(0.065 * hs, 0.28 * hs, -rel.z);
            tether = vec4<f32>(root_posed, r_rest);
            hair_axis = spine_acc * inv_w;
            let v = p_skel - root_posed;
            let len = length(v);
            let excess = soft_ramp(len - mix(1.18, 1.035, reach_w) * r_rest, max(0.015 * r_rest, 1e-4));
            p_skel -= v * (excess * mix(0.65 * flex_w, 1.0, reach_w) * cross_ramp / max(len, 1e-4));
        }
    }

    // 3-pass smooth-union anatomical body & world collision projection (14 shaped body
    // capsules covering neck, trapezius/shoulders, wide ribcage/back, live shaped breasts,
    // upper arms, forearms/hands, pelvis, and cranium + 3 world obstacles + floor!), with
    // early-out for free-air vertices and Lipschitz-safe neck/shoulder glide when leaning/prone.
    let push_w = hair_smootherstep(rel_start + 0.006, rel_end * 0.78, s_away) * strength;
    let col_w = hair_smootherstep(rel_start + 0.006, rel_end * 0.68, s_away) * smoothstep(0.0, 0.12, strength);
    if (col_w > 1e-4) {
        let support = soft_palette(h_base + 62u, use_prev);
        let rest_pose = support[2];
        let body_map_1 = u32(max(support[3].w, 0.0) + 0.5);
        let use_body_map = body_map_1 > 0u && (body_map_1 + 31u) <= arrayLength(&skin_binds);
        let m25 = soft_palette(h_base + 25u, use_prev);
        let m26 = soft_palette(h_base + 26u, use_prev);
        let m27 = soft_palette(h_base + 27u, use_prev);
        let m32 = soft_palette(h_base + 32u, use_prev);
        let m33 = soft_palette(h_base + 33u, use_prev);
        let prone_w = length(m33[1].xyz);
        let chest_fwd = select(vec3<f32>(1.0, 0.0, 0.0), support[3].xyz, dot(support[3].xyz, support[3].xyz) > 0.5);
        let front_centers = soft_palette(h_base + 63u, use_prev);
        let front_radii = soft_palette(h_base + 64u, use_prev);
        let rear_rest = 1.0 - hair_smootherstep(-0.025 * hs, 0.025 * hs, guide_rel.x);
        let head_front = hair_smootherstep(0.003 * hs, 0.045 * hs, guide_rel.x);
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
                let capsule = soft_palette(h_base + 31u, use_prev);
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
            let into = soft_ramp(0.045 - sign(side) * torso_front, 0.045);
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
                var bm = hair_body_map_push(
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
                let m = soft_palette(h_base + 25u + ci, use_prev);
                var c0: vec3<f32>;
                if (ci <= 2u || ci == 6u) {
                    let fl0 = select(front_lock, 0.0, ci == 0u);
                    c0 = hair_torso_cap_push(torso_point, m[0].xyz, m[0].w, m[1].xyz, m[1].w, chest_fwd, escape_dir, anti_tunnel, fl0, back_lock, p_before_col, rest_pose);
                } else if (ci == 3u) {
                    c0 = hair_front_cap_push(p_skel, m[0].xyz, m[0].w, m[1].xyz, m[1].w, chest_fwd, p_before_col, 1.0 - back_lock) * (1.0 - front_side_pre);
                } else {
                    c0 = hair_cap_push(p_skel, m[0].xyz, m[0].w, m[1].xyz, m[1].w);
                }
                push += c0;
                max_pen = max(max_pen, length(c0));
                var c1: vec3<f32>;
                if (ci <= 2u) {
                    c1 = hair_torso_cap_push(torso_point, m[2].xyz, m[2].w, m[3].xyz, m[3].w, chest_fwd, escape_dir, anti_tunnel, front_lock, back_lock, p_before_col, rest_pose);
                } else if (ci == 3u) {
                    c1 = hair_front_cap_push(p_skel, m[2].xyz, m[2].w, m[3].xyz, m[3].w, chest_fwd, p_before_col, 1.0 - back_lock) * (1.0 - front_side_pre);
                } else {
                    c1 = hair_cap_push(p_skel, m[2].xyz, m[2].w, m[3].xyz, m[3].w);
                }
                push += c1;
                max_pen = max(max_pen, length(c1));
            }
            let o0 = hair_obs_push(p_skel, m32[0].xyz, m32[0].w, m32[1].xyz, m32[1].w, p_before_col, rest_pose);
            push += o0;
            max_pen = max(max_pen, length(o0));
            let o1 = hair_obs_push(p_skel, m32[2].xyz, m32[2].w, m32[3].xyz, m32[3].w, p_before_col, rest_pose);
            push += o1;
            max_pen = max(max_pen, length(o1));
            let o2 = hair_obs_push(p_skel, m33[2].xyz, m33[2].w, m33[3].xyz, m33[3].w, p_before_col, rest_pose);
            push += o2;
            max_pen = max(max_pen, length(o2));
            if (m33[1].w > 0.5) {
                let fn_v = m33[0].xyz;
                let rest_gap = dot(p_before_col, fn_v) - m33[0].w;
                let clearance = hair_support_clearance(rest_gap, rest_pose.w, 0.017);
                let fp = fn_v * soft_ramp(m33[0].w + clearance - dot(p_skel, fn_v), 0.006);
                push += fp;
                max_pen = max(max_pen, length(fp));
            }
            let sum_len = length(push);
            if (sum_len <= 1e-5) {
                break;
            }
            let target_len = min(sum_len, max_pen * 1.15);
            p_skel += soft_cap_disp(push * ((target_len / sum_len) * 0.85), 0.16 * cap_scale);
            p_skel = hair_slide(p_skel, push / sum_len, tether, hair_axis, long_w);
        }
        p_skel = p_before_col + soft_cap_disp(p_skel - p_before_col, 0.24 * cap_scale);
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
    return HairEval(p_skel, rot_vec);
}

fn eye_vertex(rec: DrawRecord, in: VsIn, model: mat4x4<f32>, vp: vec4<f32>) -> vec4<f32> {
    let p = attached_eye_vertex(rec, in, model, vp);
    return p;
}

// Only share the current evaluation. The motion pass needs the previous
// palette against today's live surface and card bindings, just as before.
fn current_hair_skel(rec: DrawRecord, in: VsIn, vp: vec4<f32>, need_rot: bool) -> HairEval {
    // HAIR_POSE_LOOKUP
    return eval_hair_skel(rec, in, vp, rec.model, false, need_rot);
}

fn attached_eye_vertex(rec: DrawRecord, in: VsIn, model: mat4x4<f32>, vp: vec4<f32>) -> vec4<f32> {
    if (has_hair_physics(rec, false)) {
        let skel_base = hair_skel_base(rec);
        let he = current_hair_skel(rec, in, vp, true);
        cached_hair_active = true;
        cached_hair_rot = he.rot;
        return from_eye(palettes[skel_base + SKELETON_ANCHOR], frame.eye.xyz) * vec4<f32>(he.pos, 1.0);
    }
    if (has_soft_deform(rec)) {
        let base = rec.flags.y;
        let skin = skin_matrix(rec, in.joints, in.weights, true);
        let p_skel = skin * vp;
        let d_skel = avatar_soft_offset(rec, base, in.joints, in.weights, p_skel.xyz, false);
        cached_soft_active = true;
        cached_soft_skin = skin;
        cached_soft_p_skel = p_skel.xyz;
        cached_soft_d0 = d_skel;
        return from_eye(palettes[base + SKELETON_ANCHOR], frame.eye.xyz) * (p_skel + vec4<f32>(d_skel * p_skel.w, 0.0));
    }
    return model * vp;
}

fn prev_eye_vertex(rec: DrawRecord, in: VsIn, vp: vec4<f32>) -> vec4<f32> {
    let p = attached_prev_eye_vertex(rec, in, vp);
    return p;
}

fn attached_prev_eye_vertex(rec: DrawRecord, in: VsIn, vp: vec4<f32>) -> vec4<f32> {
    if (has_hair_physics(rec, true)) {
        let skel_base = hair_skel_base(rec);
        let p_skel = eval_hair_skel(rec, in, vp, prev_models[in.instance], true, false).pos;
        return from_eye(prev_palettes[skel_base + SKELETON_ANCHOR], frame.eye.xyz) * vec4<f32>(p_skel, 1.0);
    }
    if ((rec.flags.x & (FLAG_SKINNED | FLAG_ANCHORED)) == (FLAG_SKINNED | FLAG_ANCHORED)) {
        let base = rec.flags.y;
        if (rec.hair.w != 1u && prev_palettes[base + AVATAR_SOFT_DEFORM][3][3] == AVATAR_SOFT_MARK) {
            let skin = prev_skin_matrix(rec, in.joints, in.weights);
            let p_skel = skin * vp;
            let d_skel = avatar_soft_offset(rec, base, in.joints, in.weights, p_skel.xyz, true);
            return from_eye(prev_palettes[base + SKELETON_ANCHOR], frame.eye.xyz) * (p_skel + vec4<f32>(d_skel * p_skel.w, 0.0));
        }
    }
    return prev_placed_model(rec, in, frame.eye.xyz) * vp;
}

fn world_vertex(rec: DrawRecord, in: VsIn) -> vec4<f32> {
    let vp = vec4<f32>(vertex_position(rec, in), 1.0);
    let p = attached_world_vertex(rec, in, vp);
    return p;
}

fn attached_world_vertex(rec: DrawRecord, in: VsIn, vp: vec4<f32>) -> vec4<f32> {
    if (has_hair_physics(rec, false)) {
        let skel_base = hair_skel_base(rec);
        let p_skel = current_hair_skel(rec, in, vp, false).pos;
        return palettes[skel_base + SKELETON_ANCHOR] * vec4<f32>(p_skel, 1.0);
    }
    if (has_soft_deform(rec)) {
        let base = rec.flags.y;
        let skin = skin_matrix(rec, in.joints, in.weights, false);
        let p_skel = skin * vp;
        let d_skel = avatar_soft_offset(rec, base, in.joints, in.weights, p_skel.xyz, false);
        return palettes[base + SKELETON_ANCHOR] * (p_skel + vec4<f32>(d_skel * p_skel.w, 0.0));
    }
    return skinned_model(rec, in) * vp;
}

// The clip positions of a vertex for its motion, without the TAA jitter:
// this frame's (`ep`, placed relative to the eye) and the last frame's,
// placed as it was then. Its live morphs (lip_delta) count as they are now:
// their motion is left out.
fn motion_clips(rec: DrawRecord, in: VsIn, rest: vec4<f32>, ep: vec4<f32>) -> mat2x4<f32> {
    let prev = prev_eye_vertex(rec, in, rest);
    // both on this frame's curved planet: its centre moves with the camera,
    // which changes the drop by dÂ·Î”/R (a camera moving a metre a frame: a
    // fifth of a millimetre at 1 km on the Earth), no motion to show
    return mat2x4<f32>(frame.motion_vp * curve_eye(ep), frame.motion_prev_vp * curve_eye(prev));
}

// The world-space passes do not use @invariant. Their matrix products
// may contract multiply-adds, so never reuse the eye's rounded products.
fn skinned_model(rec: DrawRecord, in: VsIn) -> mat4x4<f32> {
    return placed_model(rec, in, vec3<f32>(0.0), false);
}

// The same, placed relative to the frame's eye, so the skinning, the vertex
// and the view work on distances from the camera. In region coordinates,
// single precision is too coarse high above the ground (0.24 mm steps above
// 2048 m: up to a pixel on close objects, different whenever the view
// changes).
fn eye_model(rec: DrawRecord, in: VsIn) -> mat4x4<f32> {
    return placed_model(rec, in, frame.eye.xyz, true);
}

// How much nearer a see-through face is tested than it lies, as a share of
// its distance: as if it stood SHEET_LEAD of its distance off its surface, on
// the eye's side (0.15 mm at 10 m, a sixtieth of a pixel or so of a window),
// whatever the angle it is seen under.
//
// A see-through face lying exactly on a solid one (moss or dirt laid on a
// floor, a decal) shows over it: it passes equal depths. The two depths are
// equal only where both faces have the very same triangles. Those of another
// object have their corners rounded to the pixels' grid apart, which turns
// each plane a little: seen from low, by many times what the depth can tell,
// and differently at each size drawn. The sheet showed in hard bands, others
// in the view than in a saved photo, in a mirror above all (2026-12-24, grid).
// The Second Life viewer, Firestorm and Alchemy draw the see-through faces
// last with GL_LEQUAL too (LLDrawPoolAlpha::renderAlpha, LLGLDepthTest), over
// a depth of 24 bits (LLRenderTarget::allocateDepth) whose steps, 0.06 mm at
// 10 m and 6 mm at 100 m, make most of these depths one: the lead is of that
// size, and leaves none torn.
//
// `edge`: the least cosine between the normal and the ray. Seen from low, the
// lead along the ray grows a hundredfold: only a normal that is the surface's
// own may ask for it (OWN_NORMALS_MARK). A plant's leaves often have theirs
// all up, and would show through the wall they stand behind.
fn sheet_lead(normal: vec3<f32>, ep: vec3<f32>, edge: f32) -> f32 {
    let whole = sqrt(dot(normal, normal) * dot(ep, ep));
    if (whole <= 0.0) {
        return SHEET_LEAD;
    }
    return SHEET_LEAD * whole / max(abs(dot(normal, ep)), whole * edge);
}

// Clip position of an eye view (`ep` relative to the eye, placed by
// `model`) with the face's layer rank (DrawRecord::set_layer_rank): a higher
// rank comes a few depth steps nearer, about 2^-20 of the distance each (some
// micrometres), so a worn layer lying exactly on the body wins on every face
// whatever the order of the draw records. Rank 0 leaves the depth untouched.
// A see-through face that is not rigged also has its `sheet_lead` (a rigged
// one lies on a body of the same bones, which its rank settles), but in a
// view without an eye: a HUD, placed on the screen and seen from the front,
// where a millimetre behind a panel hides a button. Every pass that tests
// depth against another goes through it (prepasses and scene pass).
// The planet's curvature bends it here (curve_eye), and only here: the
// prepasses and the scene pass keep the same operations, and `ep` stays
// the flat position the rest of the vertex uses.
fn eye_clip(rec: DrawRecord, in: VsIn, model: mat4x4<f32>, ep: vec4<f32>) -> vec4<f32> {
    let clip = frame.eye_view_proj * curve_eye(ep);
    let rank = (rec.flags.w >> LAYER_RANK_SHIFT) & LAYER_RANK_MAX;
    var nearer = f32(rank) * LAYER_DEPTH_STEP;
    // (a perspective's w is 0 at the eye, `ep`'s origin; 1 everywhere without)
    let from_eye = abs(frame.eye_view_proj[3].w) < 0.5;
    if (from_eye && (rec.flags.x & (FLAG_ALPHA_BLEND | FLAG_SKINNED)) == FLAG_ALPHA_BLEND) {
        let edge = select(SHEET_BENT_EDGE, SHEET_EDGE, (rec.identity.z & OWN_NORMALS_MARK) != 0u);
        nearer += sheet_lead(cofactor(model) * in.normal.xyz, ep.xyz, edge);
    }
    // reverse Z: a greater depth is nearer
    return vec4<f32>(clip.xy, clip.z * (1.0 + nearer), clip.w);
}

struct VsOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) record: u32,
    @location(4) view_depth: f32,
    // normal / specular (legacy) or metallic-roughness (PBR) map coordinates
    @location(5) uv_n: vec2<f32>,
    @location(6) uv_s: vec2<f32>,
    // PBR emissive map coordinates
    @location(7) uv_e: vec2<f32>,
    // coordinates the tangent frame of the normal map is derived from
    @location(8) uv_t: vec2<f32>,
    // the vertices' tangent frame (materialV.glsl vary_tangent, vary_sign):
    // zero for the per-pixel one
    @location(9) tangent: vec3<f32>,
    @location(10) @interpolate(flat) tangent_sign: f32,
    // Aurora Weather: how much snow lies on this point of the avatar
    // wearing it (0..1): the memory of its body part's side (avatar_snow),
    // and the point on the body its patches and crystals are laid out by
    // (avatar_snow_at)
    @location(11) snow: f32,
    @location(12) snow_at: vec3<f32>,
    // enhanced water's wet look (avatar_wet_on): where the point sits on
    // the avatar at rest (xyz, m: a rigged mesh's bind pose, a worn prim's
    // place on its attachment point; the wet look's patches and beads stay
    // put on the body as it moves) and how wet the memory keeps it (w)
    @location(13) rest_wet: vec4<f32>,
    // the water line around the avatar (types.rs AVATAR_WATER: z = x + y·px
    // + z·py, w the band above it; none: 0)
    @location(14) @interpolate(flat) waterline: vec4<f32>,
    // which way is down in the world, as a direction at rest (unit): the
    // way running drops go, whatever axes the mesh was made with and
    // however the avatar stands
    @location(15) rest_down: vec3<f32>,
};

fn cofactor(m: mat4x4<f32>) -> mat3x3<f32> {
    let a = m[0].xyz;
    let b = m[1].xyz;
    let c = m[2].xyz;
    return mat3x3<f32>(cross(b, c), cross(c, a), cross(a, b));
}

// The matrix that moves a vertex normal. A rigged vertex's normal is moved
// by its skinning matrix itself, as the Second Life viewer does
// (pbropaqueV.glsl, materialV.glsl, avatarSkinV.glsl: mat * (normal + pos)
// - mat * pos, then normalized), not by its inverse transpose: once a joint
// carries a non-uniform scale (shape sliders, scale bones), the two differ,
// and add-ons made for Second Life blend their normals into the body by that
// rule (issue 3201). The tangent of a rigged vertex already follows it. An
// unrigged face keeps the cofactor (the Second Life viewer's normal_matrix).
fn normal_matrix(rec: DrawRecord, model: mat4x4<f32>) -> mat3x3<f32> {
    if ((rec.flags.x & FLAG_SKINNED) != 0u) {
        return mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
    }
    return cofactor(model);
}

// Both forward and thin shading use the same tangent frame after deformation.
fn eye_tangent(rec: DrawRecord, model: mat4x4<f32>, t_local: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let t = normal_matrix(rec, model) * t_local;
    if (cached_hair_active) {
        return hair_eye_direction(rec, t);
    }
    if (cached_soft_active && dot(n, n) > 1e-20) {
        let nn = normalize(n);
        return t - nn * dot(t, nn);
    }
    return t;
}

// Bend the transformed normal and tangent together in skeleton space.
// A saved joint pose with no bend keeps the exact skinning result.
fn hair_eye_direction(rec: DrawRecord, n_world: vec3<f32>) -> vec3<f32> {
    if (dot(cached_hair_rot, cached_hair_rot) <= 1e-10) {
        return n_world;
    }
    let anchor = palettes[hair_skel_base(rec) + SKELETON_ANCHOR];
    let n_skel = vec3<f32>(
        dot(n_world, anchor[0].xyz),
        dot(n_world, anchor[1].xyz),
        dot(n_world, anchor[2].xyz),
    );
    let n_rot = hair_rodrigues(n_skel, cached_hair_rot);
    return cofactor(anchor) * n_rot;
}

// Reuses the hair bend rotation and soft-deform skin/offset cached by
// `eye_vertex` in the same vertex invocation so neither hair nor soft-tissue
// avatars evaluate twice per vertex.
fn eye_normal(rec: DrawRecord, in: VsIn, model: mat4x4<f32>, n_local: vec3<f32>) -> vec3<f32> {
    let n = attached_eye_normal(rec, in, model, n_local);
    return n;
}

fn attached_eye_normal(rec: DrawRecord, in: VsIn, model: mat4x4<f32>, n_local: vec3<f32>) -> vec3<f32> {
    if (has_hair_physics(rec, false)) {
        return hair_eye_direction(rec, normal_matrix(rec, model) * n_local);
    }
    if (has_soft_deform(rec)) {
        let base = rec.flags.y;
        let idx = base + AVATAR_SOFT_DEFORM;
        let m1 = palettes[idx + 1u];
        let contact_frame = palettes[idx + 10u];
        let counts = vec2<f32>(contact_frame[1].w, contact_frame[2].w);
        let has_fingers = any(counts > vec2<f32>(0.0));
        let follows = palettes[idx + CHEST_MOTION_SLOT][0].w > 0.0 || palettes[idx + LOWER_MOTION_SLOT][0].w > 0.0;
        if (m1[3].y > 0.0 || m1[3].w > 1e-4 || has_fingers || follows) {
            let m3 = palettes[idx + 3u];
            let factors = soft_skin_factors(rec.flags.z, m3, in.joints, in.weights);
            if (factors.y > 1e-4) {
                let p_skel = cached_soft_p_skel;
                var detail = 0.0;
                if (has_fingers) {
                    for (var h = 0u; h < 2u; h++) {
                        if (counts[h] > 0.0) {
                            let bound = finger_word(base + AVATAR_FINGER_CONTACTS + h * 4u, 0u, false);
                            let gap = length(p_skel - bound.xyz) - bound.w;
                            detail = max(detail, 1.0 - smoothstep(-0.010, 0.012, gap));
                        }
                    }
                }
                var deform_on = follows && dot(cached_soft_d0, cached_soft_d0) > 1e-14;
                if (!deform_on && (m1[3].y > 0.0 || detail > 0.0)) {
                    let comp = avatar_soft_compliance(palettes[idx], m1, palettes[idx + 2u], p_skel, factors.x);
                    deform_on = max(max(comp.x, comp.y), max(comp.z, comp.w)) > 1e-4;
                }
                if (!deform_on && m1[3].w > 1e-4) {
                    let lobes = cheek_weights(palettes[idx + 10u], p_skel, factors.y) * m1[3].w;
                    deform_on = lobes.x + lobes.y > 1e-4;
                }
                if (deform_on) {
                    let n_raw = normal_matrix(rec, cached_soft_skin) * n_local;
                    let n_len2 = dot(n_raw, n_raw);
                    if (n_len2 > 1e-20) {
                        let n0 = n_raw * inverseSqrt(n_len2);
                        let s = select(-1.0, 1.0, n0.z >= 0.0);
                        let a = -1.0 / (s + n0.z);
                        let b = n0.x * n0.y * a;
                        let b1 = vec3<f32>(1.0 + s * n0.x * n0.x * a, s * b, -s * n0.x);
                        let b2 = vec3<f32>(b, s + n0.y * n0.y * a, -n0.y);
                        // A 12 mm normal sample would straddle neighbouring pads.
                        let eps = mix(0.012, 0.0025, detail);
                        let d0 = cached_soft_d0;
                        let d1 = avatar_soft_offset(rec, base, in.joints, in.weights, p_skel + b1 * eps, false);
                        let d2 = avatar_soft_offset(rec, base, in.joints, in.weights, p_skel + b2 * eps, false);
                        let t1 = b1 * eps + (d1 - d0);
                        let t2 = b2 * eps + (d2 - d0);
                        let surface_n = cross(t1, t2);
                        let tangent_n = surface_n - n0 * dot(surface_n, n0);
                        let n_jac = normalize(n0 + tangent_n / max(dot(surface_n, n0), eps * eps * 0.65));
                        let n_def = normalize(mix(n0, n_jac, mix(0.58, 0.80, detail)));
                        return normal_matrix(rec, palettes[base + SKELETON_ANCHOR]) * n_def;
                    }
                }
            }
        }
    }
    return normal_matrix(rec, model) * n_local;
}

// Planar texgen (planarProjection, indra/newview/llface.cpp): the scaled
// volume position projected on a binormal / tangent pair picked from the
// unit-volume normal, two repeats per metre. `pos` is the unit-volume
// position; the object scale comes from the model matrix (rigged meshes
// have none, like LL's global volumes).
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

// Face texture coordinates before any transform: the vertex's own, or the
// planar projection when the texture entry asks for it.
fn face_st(in: VsIn, rec: DrawRecord) -> vec2<f32> {
    if ((rec.flags.x & FLAG_PLANAR) != 0u) {
        let st = planar_st(in.pos, in.normal.xyz, rec.model);
        // Local HUD zoom changes the screen size, never the texture repeats.
        let packed_zoom = rec.flags.x >> 16u;
        if (packed_zoom == 0u) { return st; }
        let zoom = f32(packed_zoom) / 4096.0;
        return (st - vec2<f32>(0.5)) / zoom + vec2<f32>(0.5);
    }
    return in.uv;
}

// LL texture-entry transform about the face center (LLFace xform), in GL
// texture space (t up). `sto`, `rot`: scale s, t, offset s, t and rotation.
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

// LL texture-entry transform (diffuse, or a legacy material's normal /
// specular map), then GL->wgpu V flip.
fn ll_uv(st: vec2<f32>, sto: vec4<f32>, rot: f32) -> vec2<f32> {
    let r = ll_xform(st, sto, rot);
    return vec2<f32>(r.x, 1.0 - r.y);
}

// textureUtilV.glsl texture_transform: SL (GL) t -> glTF v = 1 - t, then
// KHR_texture_transform (`so`: scale, offset; `r`: rotation). LL flips back
// to GL; our top-left-origin textures are sampled in glTF space directly.
fn pbr_uv(uv: vec2<f32>, so: vec4<f32>, r: f32) -> vec2<f32> {
    let st = vec2<f32>(uv.x, 1.0 - uv.y);
    let c = cos(r);
    let sn = sin(r);
    let v = st * so.xy;
    let rv = vec2<f32>(c * v.x + sn * v.y, -sn * v.x + c * v.y);
    return rv + so.zw;
}

fn te_uv(uv: vec2<f32>, rec: DrawRecord) -> vec2<f32> {
    if ((rec.flags.x & FLAG_PBR) != 0u) {
        return pbr_uv(uv, rec.uv_st, rec.params.x);
    }
    return ll_uv(uv, rec.uv_st, rec.params.x);
}

// ------------------------------------------------------ texture animation
// llSetTextureAnim, evaluated per vertex from the renderer clock (`clock`:
// ms, sub-ms fraction bits; Frame / ShadowParams anim_clock.zw). A line-by-line
// copy of aurora-render/src/tex_anim.rs (clock_counter, frame_from_counter),
// the port of LLViewerTextureAnim::animateTextures
// (indra/newview/llviewertextureanim.cpp, LGPL 2.1) and of the texture matrix
// of LLVOVolume::animateTextures: the animation replaces the rotation
// (ROTATE), the repeats (SCALE) or the offsets and repeats (frame grid) of the
// face's texture transform, `anim_xf` holds the texture entry's other parts.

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

fn has_tex_anim(rec: DrawRecord) -> bool {
    return (rec.flags.x & FLAG_TEX_ANIM) != 0u;
}

// Diffuse map coordinates of a face: texture entry (or PBR base color)
// transform, after the texture animation if any. An animated legacy face's
// animation already includes its texture entry transform.
fn diffuse_uv(st: vec2<f32>, rec: DrawRecord, clock: vec2<u32>) -> vec2<f32> {
    if (has_tex_anim(rec)) {
        let a = tex_anim_st(st, rec, clock);
        if ((rec.flags.x & FLAG_PBR) != 0u) {
            return pbr_uv(a, rec.uv_st, rec.params.x);
        }
        return vec2<f32>(a.x, 1.0 - a.y);
    }
    return te_uv(st, rec);
}

// LLViewerParcelOverlay: ownership stays on the terrain; property lines
// also sit at the water surface. Reuse the terrain vertices and depth.
@vertex
fn vs_land_overlay(in: VsIn) -> VsOut {
    let rec = records[in.instance];
    var out: VsOut;
    out.snow = 0.0;
    out.rest_wet = vec4<f32>(0.0);
    out.waterline = vec4<f32>(0.0);
    out.rest_down = vec3<f32>(0.0, 0.0, -1.0);
    out.world_pos = (rec.model * vec4<f32>(in.pos, 1.0)).xyz;
    out.record = in.instance;
    if (rec.params.x > 0.5) {
        out.world_pos.z = max(out.world_pos.z, rec.params.y);
    }
    out.world_pos.z += 0.025;
    out.clip = frame.eye_view_proj * curve_eye(vec4<f32>(out.world_pos - frame.eye.xyz, 1.0));
    return out;
}

// The dry vertex has a spare flat waterline varying. A positive w
// carries a constant linear colour. For a texture, a negative w carries
// the glTF linear factor and zero leaves the usual sRGB face tint.
fn diffuse_tint(rec: DrawRecord) -> vec4<f32> {
    if ((rec.flags.x & FLAG_PBR) != 0u) {
        return vec4<f32>(rec.base_color.rgb, select(-1.0, 1.0, rec.tex.x == 0u));
    }
    if (rec.tex.x == 0u) {
        return vec4<f32>(srgb_to_linear(rec.base_color.rgb), 1.0);
    }
    return vec4<f32>(0.0);
}

// Rigged attachments with plain texture coordinates have no terrain
// normals, lip morph, planar projection or texture animation. Both
// the thin pass and dry diffuse blending need the same placed vertex.
const SIMPLE_RIG: u32 = FLAG_SKINNED | FLAG_ANCHORED;
const DEPTH_DEFORM: u32 = FLAG_LIP_SYNC | FLAG_TERRAIN;
const COMPLEX_POSE: u32 = DEPTH_DEFORM | FLAG_TEX_ANIM | FLAG_PLANAR;

fn plain_rig(flags: u32) -> bool {
    return (flags & (SIMPLE_RIG | COMPLEX_POSE)) == SIMPLE_RIG;
}

struct RigVertex {
    clip: vec4<f32>,
    eye: vec3<f32>,
    normal: vec3<f32>,
};

fn rig_vertex(in: VsIn, rec: DrawRecord) -> RigVertex {
    let skin = skin_matrix(rec, in.joints, in.weights, true);
    let model = from_eye(palettes[rec.flags.y + SKELETON_ANCHOR], frame.eye.xyz) * skin;
    let rest = vec4<f32>(in.pos + vec3<f32>(0.0), 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    return RigVertex(eye_clip(rec, in, model, ep), ep.xyz, eye_normal(rec, in, model, in.normal.xyz + vec3<f32>(0.0)));
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let rec = records[in.instance];
    if (depth_contact_none(rec)) {
        // (no texel of it is written: one point outside the view)
        var none: VsOut;
        none.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
        return none;
    }
    if (BLEND_DIFFUSE && plain_rig(rec.flags.x)) {
        let v = rig_vertex(in, rec);
        var posed: VsOut;
        posed.clip = v.clip;
        posed.world_pos = v.eye + frame.eye.xyz;
        posed.normal = v.normal;
        posed.uv = te_uv(in.uv, rec);
        posed.record = in.instance;
        posed.waterline = diffuse_tint(rec);
        posed.view_depth = distance(v.eye, frame.camera_pos.xyz - frame.eye.xyz);
        return posed;
    }
    let model = eye_model(rec, in);
    // Share one sparse morph walk with the normal, wet memory and snow.
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    // (lighting, shadows and fog keep region coordinates)
    let wp = vec4<f32>(ep.xyz + frame.eye.xyz, ep.w);
    var out: VsOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = wp.xyz;
    out.normal = eye_normal(rec, in, model, vertex_normal(rec, in, morph[1]));
    // Only the dry diffuse blend pipelines use this module for the
    // vertex stage. No map frame, snow or wetness is read there.
    if (BLEND_DIFFUSE) {
        out.uv = diffuse_uv(face_st(in, rec), rec, frame.anim_clock.zw);
        out.record = in.instance;
        out.waterline = diffuse_tint(rec);
        out.view_depth = distance(ep.xyz, frame.camera_pos.xyz - frame.eye.xyz);
        return out;
    }
    // enhanced water on avatars: the water line around it and its wet
    // memory (avatar_water: the entry after the snow's block)
    let water = avatar_water(rec);
    out.waterline = water[1];
    out.rest_wet = vec4<f32>(0.0);
    out.rest_down = vec3<f32>(0.0, 0.0, -1.0);
    let wet_block = u32(max(water[2].x, 0.0) + 0.5);
    if (wet_block > 0u) {
        out.rest_wet.w = avatar_wet_memory(rec, in, rest, wet_block - 1u);
    }
    if (out.waterline.w > 0.0 || wet_block > 0u) {
        let skinned = (rec.flags.x & FLAG_SKINNED) != 0u;
        out.rest_wet = vec4<f32>(select((rec.model * rest).xyz, rest.xyz, skinned), out.rest_wet.w);
        // the world's down taken back through what places the rest pose (a
        // rigged mesh's skinning and anchor, a worn prim's attachment point)
        var to_world = model;
        if (!skinned && (rec.flags.x & FLAG_ANCHORED) != 0u) {
            to_world = palettes[rec.flags.y];
        }
        let cof = cofactor(to_world);
        let det = dot(to_world[0].xyz, cof[0]);
        let down = transpose(cof) * vec3<f32>(0.0, 0.0, -1.0) * sign(det);
        if (dot(down, down) > 1e-12) {
            out.rest_down = normalize(down);
        }
    }
    // snow on avatars, read by the facing just found (before it, the
    // normal was zero: its up a NaN, and no snow ever showed)
    out.snow = 0.0;
    out.snow_at = vec3<f32>(0.0);
    if (avatar_snowed(rec)) {
        out.snow = avatar_snow(rec, in, out.normal);
        out.snow_at = avatar_snow_at(rec, in, rest);
    }
    var st = face_st(in, rec);
    let animated = has_tex_anim(rec);
    if (animated) {
        // texture animation first (PBR: before each map's KHR transform,
        // textureUtilV.glsl texture_transform)
        st = tex_anim_st(st, rec, frame.anim_clock.zw);
    }
    if (animated && (rec.flags.x & FLAG_PBR) == 0u) {
        // the animation includes the texture entry transform; normal and
        // specular maps follow the diffuse one (LLFace::getGeometryVolume)
        out.uv = vec2<f32>(st.x, 1.0 - st.y);
    } else {
        out.uv = te_uv(st, rec);
    }
    out.uv_n = out.uv;
    out.uv_s = out.uv;
    out.uv_e = out.uv;
    if ((rec.flags.x & FLAG_LEGACY_MAT) != 0u && !animated) {
        out.uv_n = ll_uv(st, rec.mat_uv, rec.legacy.x);
        out.uv_s = ll_uv(st, rec.spec_uv, rec.legacy.y);
    } else if ((rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w >= 0.0) {
        // one KHR transform per map (LLFetchedGLTFMaterial::bind), packed in
        // the legacy fields: normal, metallic-roughness, emissive
        out.uv_n = pbr_uv(st, rec.mat_uv, rec.legacy.x);
        out.uv_s = pbr_uv(st, rec.spec_uv, rec.legacy.y);
        out.uv_e = pbr_uv(st, rec.spec_color, rec.legacy.z);
    }
    // A glTF normal map turns its tangent frame with its own transform
    // (textureUtilV.glsl tangent_space_transform). A legacy one does not:
    // LLFace::getGeometryVolume moves the normal map coordinates (xform) but
    // keeps the tangents of the volume face, built on its own texture
    // coordinates (LLVolumeFace::createTangents), so a map turned or flipped
    // by its repeats, by a planar mapping or by a texture animation has its
    // relief turned with it
    out.uv_t = out.uv_n;
    if ((rec.flags.x & FLAG_PBR) == 0u) {
        out.uv_t = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    }
    // The tangents built with the face (scene/tangents.rs), moved as the
    // Legacy Viewer moves them: by the normal's matrix, a rigged vertex's by
    // its skinning matrix (materialV.glsl, pbropaqueV.glsl)
    out.tangent = vec3<f32>(0.0);
    out.tangent_sign = 1.0;
    let pbr = (rec.flags.x & FLAG_PBR) != 0u;
    var vt = vec4<f32>(0.0);
    // FLAT_NORMAL (slot 1) always keeps the geometric normal in
    // eval_material, even when diagnostic texture reads are enabled.
    if ((frame_light_mode_z() & TANGENT_VERTEX) != 0u && rec.tex.y != 1u && !(pbr && animated)) {
        vt = vertex_tangent(in);
    }
    if (vt.w != 0.0) {
        let t = eye_tangent(rec, model, vt.xyz, out.normal);
        var tw = vec4<f32>(t, vt.w);
        if (pbr) {
            tw = tangent_space_transform(t, vt.w, normalize(out.normal), rec.mat_uv.xy, rec.legacy.x);
        }
        if (dot(tw.xyz, tw.xyz) > 1e-20) {
            out.tangent = normalize(tw.xyz);
            out.tangent_sign = tw.w;
        }
    }
    out.record = in.instance;
    out.view_depth = distance(ep.xyz, frame.camera_pos.xyz - frame.eye.xyz);
    return out;
}

struct DepthOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) @interpolate(flat) record: u32,
};

// Firestorm fullbrightF / pbropaqueF IS_HUD: base color plus emissive,
// without atmosphere or scene lighting. Keep the shared UV/animation path.
override HUD_SRGB_TARGET: bool = false;

// A HUD face: drawn straight to the screen, never into the G-buffer, it
// keeps its emissive without HDR (eval_material, deferred_emissive_off).
var<private> hud_pass: bool = false;

@fragment
fn fs_hud(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    // LLGLSPipeline / LLRenderPass::pushGLTFBatch (indra/llrender/llglstates.h,
    // indra/newview/lldrawpool.cpp, originally LGPL 2.1): back faces are
    // hidden unless double-sided. Per-face rejection preserves the
    // depth-sorted stream shared by translucent HUD materials.
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    hud_pass = true;
    let mat = eval_material(in, front);
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && mat.color.a < rec.params.w) { discard; }
    let blended = (rec.flags.x & FLAG_ALPHA_BLEND) != 0u;
    if (blended && mat.color.a < 0.004) { discard; }
    var rgb = mat.color.rgb + select(vec3<f32>(0.0), mat.emissive, (rec.flags.x & FLAG_PBR) != 0u);
    if (!HUD_SRGB_TARGET) { rgb = ll_linear_to_srgb(rgb); }
    return vec4<f32>(rgb, select(1.0, mat.color.a, blended));
}

// Position and motion do not need texture coordinates. Planar or
// animated faces can take these paths too. Keep their flags and the
// animation rate for normal_composition. As in vs_thin, spell out
// the known bits at each call so the unused vertex work can drop out.
const DEPTH_STATIC_EXCLUDE: u32 = SIMPLE_RIG | DEPTH_DEFORM | FLAG_ALPHA_BLEND;

struct DepthVertex {
    clip: vec4<f32>,
    normal: vec3<f32>,
    rest: vec4<f32>,
    ep: vec4<f32>,
};

// Neither terrain normals nor lip deltas apply here. Keep the zero
// additions and the order of the prepass and scene position math.
fn depth_vertex(in: VsIn, pose: DrawRecord) -> DepthVertex {
    let model = eye_model(pose, in);
    let rest = vec4<f32>(in.pos + vec3<f32>(0.0), 1.0);
    let ep = eye_vertex(pose, in, model, rest);
    let clip = eye_clip(pose, in, model, ep);
    let normal = eye_normal(pose, in, model, in.normal.xyz + vec3<f32>(0.0));
    return DepthVertex(clip, normal, rest, ep);
}

// Only an anchored skin or a static object without sheet_lead gets
// here. The former uses its skin data instead of a model matrix.
fn depth_pose(slot: u32, flags: vec4<u32>) -> DrawRecord {
    var pose: DrawRecord;
    pose.flags = flags;
    if ((flags.x & SIMPLE_RIG) == SIMPLE_RIG) {
        pose.identity.z = records[slot].identity.z;
        pose.hair = records[slot].hair;
    } else {
        pose.model = records[slot].model;
    }
    pose.anim.w = records[slot].anim.w;
    return pose;
}

fn plain_depth(in: VsIn, flags: vec4<u32>) -> DepthOut {
    let pose = depth_pose(in.instance, flags);
    let v = depth_vertex(in, pose);
    return DepthOut(v.clip, v.ep.xyz + frame.eye.xyz, in.instance);
}

// Depth prepass (opaque geometry and terrain): position only.
@vertex
fn vs_depth(in: VsIn) -> DepthOut {
    let flags = records[in.instance].flags;
    if ((flags.x & (SIMPLE_RIG | DEPTH_DEFORM)) == SIMPLE_RIG) {
        let bits = (flags.x & ~DEPTH_DEFORM) | SIMPLE_RIG;
        return plain_depth(in, vec4<u32>(bits, flags.yzw));
    }
    if ((flags.x & DEPTH_STATIC_EXCLUDE) == 0u) {
        return plain_depth(in, vec4<u32>(flags.x & ~DEPTH_STATIC_EXCLUDE, flags.yzw));
    }
    let rec = records[in.instance];
    let model = eye_model(rec, in);
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: DepthOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.record = in.instance;
    return out;
}

// Use the same position and texture animation at a cutout edge as in
// vs_main. The depth of a rigged face uses the base alpha without
// lighting, normals or motion (LAYER_BEHIND is zero).
@vertex
fn vs_coverage(in: VsIn) -> VsOut {
    let rec = records[in.instance];
    let model = eye_model(rec, in);
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: VsOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.uv = diffuse_uv(face_st(in, rec), rec, frame.anim_clock.zw);
    out.record = in.instance;
    return out;
}

@fragment
fn fs_depth_portal(in: DepthOut) {
    portal_clip(records[in.record], in.world_pos);
}

// The cutoff of a face the masked pipelines draw. An opaque one is there only
// while it fades (edge_gone), and its record still holds a cutoff it never
// uses: its texture's alpha must not cut it.
fn mask_cutoff(rec: DrawRecord) -> f32 {
    return select(0.0, rec.params.w, (rec.flags.x & FLAG_ALPHA_MASK) != 0u);
}

// The alpha the prepass tests a masked face with: the one eval_material
// gives fs_mask (texture alpha times face alpha; an emissive mask's texture
// alpha is not coverage, so the face alpha alone). Without MSAA, scene pass
// A draws its masked faces against this depth without writing any, so the
// two tests must keep the same texels.
fn prepass_mask_alpha(rec: DrawRecord, uv: vec2<f32>) -> f32 {
    if (lod_fade_opaque(rec)) { return 1.0; }
    let t = sample_tex(rec.tex.x, uv).a;
    return select(t, 1.0, (rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) * rec.base_color.a;
}

// Depth prepass for alpha-masked faces: alpha test only.
@fragment
fn fs_depth_mask(in: VsOut) {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    lod_fade_clip(rec, in.clip.xy);
    let a = prepass_mask_alpha(rec, in.uv);
    if (a < mask_cutoff(rec) || edge_out(in.record, in.clip.xy)) {
        discard;
    }
}

// The depth prepass with GTAO's mesh normals (gtao.rs, AURORA_GTAO_NORMALS):
// the position of vs_depth and the vertices' smooth normal, the shading's
// without its normal map. A normal taken from the depth is the flat
// triangle's, and showed the facets of low-poly meshes in the occlusion
// (#993). The same target takes the motion of each pixel (screen_motion).
struct DepthNormalOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) motion_cur: vec4<f32>,
    @location(2) motion_prev: vec4<f32>,
    @location(3) @interpolate(flat) composition: f32,
};

// What a face adds to the encoded normal's x (`NORMAL_COMPOSITION` or 0,
// common.wgsl): a running texture animation moves the texture over a face
// whose motion is still, which FSR's history cannot follow.
fn normal_composition(rec: DrawRecord) -> f32 {
    let animated = (rec.flags.x & FLAG_TEX_ANIM) != 0u && bitcast<f32>(rec.anim.w) != 0.0;
    return select(0.0, NORMAL_COMPOSITION, animated);
}

fn plain_depth_normal(in: VsIn, flags: vec4<u32>) -> DepthNormalOut {
    let pose = depth_pose(in.instance, flags);
    let v = depth_vertex(in, pose);
    let motion = motion_clips(pose, in, v.rest, v.ep);
    return DepthNormalOut(v.clip, v.normal, motion[0], motion[1], normal_composition(pose));
}

@vertex
fn vs_depth_normal(in: VsIn) -> DepthNormalOut {
    let flags = records[in.instance].flags;
    if ((flags.x & (SIMPLE_RIG | DEPTH_DEFORM)) == SIMPLE_RIG) {
        let bits = (flags.x & ~DEPTH_DEFORM) | SIMPLE_RIG;
        return plain_depth_normal(in, vec4<u32>(bits, flags.yzw));
    }
    if ((flags.x & DEPTH_STATIC_EXCLUDE) == 0u) {
        return plain_depth_normal(in, vec4<u32>(flags.x & ~DEPTH_STATIC_EXCLUDE, flags.yzw));
    }
    let rec = records[in.instance];
    let model = eye_model(rec, in);
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: DepthNormalOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.normal = eye_normal(rec, in, model, vertex_normal(rec, in, morph[1]));
    let motion = motion_clips(rec, in, rest, ep);
    out.motion_cur = motion[0];
    out.motion_prev = motion[1];
    out.composition = normal_composition(rec);
    return out;
}

// What the masked, portal-clipped and contact faces of that prepass need:
// vs_depth_normal's, with the diffuse coordinates and the region position.
struct DepthMaskOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) record: u32,
    @location(4) motion_cur: vec4<f32>,
    @location(5) motion_prev: vec4<f32>,
};

@vertex
fn vs_depth_mask_normal(in: VsIn) -> DepthMaskOut {
    let rec = records[in.instance];
    if (depth_contact_none(rec)) {
        // (as vs_main)
        var none: DepthMaskOut;
        none.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
        return none;
    }
    let model = eye_model(rec, in);
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: DepthMaskOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.normal = eye_normal(rec, in, model, vertex_normal(rec, in, morph[1]));
    out.uv = diffuse_uv(face_st(in, rec), rec, frame.anim_clock.zw);
    out.record = in.instance;
    let motion = motion_clips(rec, in, rest, ep);
    out.motion_cur = motion[0];
    out.motion_prev = motion[1];
    return out;
}

// The world normal facing the side drawn (eval_material), octahedral as in
// the G-buffer (plus `composition` on x), then the pixel's motion.
fn depth_normal(n: vec3<f32>, front: bool, motion_cur: vec4<f32>, motion_prev: vec4<f32>, composition: f32) -> vec4<f32> {
    let m = normalize(select(-n, n, front));
    return vec4<f32>(oct_encode(m) + vec2<f32>(composition, 0.0), screen_motion(motion_cur, motion_prev));
}

@fragment
fn fs_depth_normal(in: DepthNormalOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return depth_normal(in.normal, front, in.motion_cur, in.motion_prev, in.composition);
}

// Only selected while an avatar intersects a portal. The ordinary normal
// prepass keeps its compact vertex output without a record/position fetch.
@fragment
fn fs_depth_portal_normal(in: DepthMaskOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    return depth_normal(in.normal, front, in.motion_cur, in.motion_prev, normal_composition(rec));
}

// fs_depth_mask with the normal.
@fragment
fn fs_depth_mask_normal(in: DepthMaskOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    lod_fade_clip(rec, in.clip.xy);
    let a = prepass_mask_alpha(rec, in.uv);
    if (a < mask_cutoff(rec) || edge_out(in.record, in.clip.xy)) {
        discard;
    }
    return depth_normal(in.normal, front, in.motion_cur, in.motion_prev, normal_composition(rec));
}

// Alpha from which fs_depth_contact writes depth: half covered; into the
// depth the occlusion and the contact shadows read, 0.95 for the solid
// texels, then 0.88 for those opaque to the eye (SCREEN_SOLID_ALPHA,
// SCREEN_BLEND_ALPHA); 1/255 for the rigged fringes of
// `RiggedBlendDepth::Layers` (#1300), the Legacy Viewer's MINIMUM_ALPHA.
override DEPTH_CONTACT_ALPHA: f32 = 0.5;
override TRACE_RECEIVER_PASS: bool = false;

// Set by the pipelines of the occlusion's depth, which draw every blended
// face of the view up to three times for the few texels `depth_contact`
// keeps: the faces of which it keeps none are left out before they are
// rasterized (`depth_contact_none`).
override DEPTH_FACE_CULL: bool = false;

// Whether `depth_contact` keeps no texel of the face of `rec`, whatever its
// texture: its alpha is the texel's, 1 at most, times the face's own
// opacity, and what `receiver_coverage` makes of it is never more
// (`fiber_guide_coverage` scales it by a share, `traced_fade_coverage`
// takes the lesser of it and a limit). A face whose own opacity is under
// DEPTH_CONTACT_ALPHA thus has every texel discarded: a veil, a pane of
// tinted glass, the layers of a stack. Not the portal effect, which
// `depth_contact` writes without reading its alpha.
// AURORA_DEPTH_FACE_CULL=off draws them all, as before: the same depth.
fn depth_contact_none(rec: DrawRecord) -> bool {
    return DEPTH_FACE_CULL && (frame_light_mode_w() & DEPTH_FACE_CULL_OFF) == 0u
        && (rec.flags.x & FLAG_PORTAL_EFFECT) == 0u && rec.base_color.a < DEPTH_CONTACT_ALPHA;
}

fn uses_fiber_guide(rec: DrawRecord) -> bool {
    return (rec.flags.x & FLAG_SKINNED) != 0u &&
        (frame_misc().x > 0.5 || traced_mode(TRACED_BLEND_DEPTH));
}

// Use the bound view, including its actual mip count after streaming and
// page changes. An incomplete chain can end with more than one texel.
fn texture_last_extent(slot: u32) -> vec2<u32> {
    let loc = tex_loc.values[slot];
    let last = textureNumLevels(tex_pages[texture_page_index(loc)]) - 1u;
    return textureDimensions(tex_pages[texture_page_index(loc)], last);
}

// The three receiver passes discard raw alpha under 0.5. For higher
// alpha, a single last texel below SCREEN_BLEND_ALPHA gives zero coverage
// at every UV. The rising pass then writes zero, failing Greater in
// reverse Z. Leave a margin for filtering and decoding around the cutoff.
fn depth_fiber_none(rec: DrawRecord) -> bool {
    if (!DEPTH_FACE_CULL || (frame_light_mode_w() & DEPTH_FACE_CULL_OFF) != 0u ||
            (rec.flags.x & FLAG_PORTAL_EFFECT) != 0u || !uses_fiber_guide(rec)) {
        return false;
    }
    if (any(texture_last_extent(rec.tex.x) != vec2<u32>(1u))) {
        return false;
    }
    return sample_tex_level(rec.tex.x, vec2<f32>(0.5), 32.0).a < 0.85;
}

// Test dense blended faces once per draw before running the receiver
// vertices. Preserve all slots (including culled commands) for sided runs.
struct DepthDraw {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};
@group(1) @binding(7) var<storage, read> depth_draws: array<DepthDraw>;
@group(1) @binding(8) var<storage, read_write> filtered_draws: array<DepthDraw>;
@group(1) @binding(9) var<uniform> depth_runs: vec4<u32>;

@compute @workgroup_size(64)
fn cs_depth_commands(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= depth_runs.y + depth_runs.w) {
        return;
    }
    var at = depth_runs.x + i;
    if (i >= depth_runs.y) {
        at = depth_runs.z + (i - depth_runs.y);
    }
    var d = depth_draws[at];
    if (d.index_count != 0u && d.instance_count == 1u) {
        let rec = records[d.first_instance];
        if (depth_contact_none(rec) || depth_fiber_none(rec)) {
            d.index_count = 0u;
        }
    }
    filtered_draws[at] = d;
}

@vertex
fn vs_fiber_depth(in: VsIn) -> VsOut {
    let rec = records[in.instance];
    if (depth_contact_none(rec) || depth_fiber_none(rec)) {
        var none: VsOut;
        none.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
        return none;
    }
    let model = eye_model(rec, in);
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: VsOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    // (`texel_lies` measures the face's turn from the surface behind it)
    out.normal = eye_normal(rec, in, model, vertex_normal(rec, in, morph[1]));
    out.uv = diffuse_uv(face_st(in, rec), rec, frame.anim_clock.zw);
    out.record = in.instance;
    return out;
}

@vertex
fn vs_fiber_depth_normal(in: VsIn) -> DepthMaskOut {
    let rec = records[in.instance];
    if (depth_contact_none(rec) || depth_fiber_none(rec)) {
        var none: DepthMaskOut;
        none.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
        return none;
    }
    let model = eye_model(rec, in);
    let morph = lip_delta(rec, in);
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: DepthMaskOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.normal = eye_normal(rec, in, model, vertex_normal(rec, in, morph[1]));
    out.uv = diffuse_uv(face_st(in, rec), rec, frame.anim_clock.zw);
    out.record = in.instance;
    let motion = motion_clips(rec, in, rest, ep);
    out.motion_cur = motion[0];
    out.motion_prev = motion[1];
    return out;
}

// Tinted glass and uniformly translucent textures keep their usual
// receiver. At a texel close to the mean, another part of the image can
// distinguish a real alpha gradient from a constant texture.
fn receiver_coverage(rec: DrawRecord, uv: vec2<f32>, alpha: f32) -> f32 {
    // A single solid strand must not promote an entire fur shell to the depth
    // used for AO and direct shadows. Colour blending still uses the original
    // texel alpha. A decal on skin can still receive the skin's AO via its depth.
    let fiber_guide = uses_fiber_guide(rec);
    let traced_fade = traced_mode(TRACED_BLEND_DEPTH) &&
        alpha >= SCREEN_BLEND_ALPHA - 0.01 && alpha < 1.0 && rec.base_color.a >= 254.5 / 255.0;
    if (alpha < 0.5 || (!fiber_guide && !traced_fade)) { return alpha; }
    let texture_mean = sample_tex_level(rec.tex.x, uv, 32.0).a;
    if (fiber_guide && texture_mean < SCREEN_SOLID_ALPHA) {
        return fiber_guide_coverage(alpha, texture_mean);
    }
    if (!traced_fade) { return alpha; }
    let mean = texture_mean * rec.base_color.a;
    if (mean < SCREEN_SOLID_ALPHA) { return alpha; }
    var variation = abs(alpha - mean);
    if (variation <= 1.0 / 255.0) {
        let middle = sample_tex_level(rec.tex.x, vec2<f32>(0.5), 0.0).a * rec.base_color.a;
        let local = sample_tex_level(rec.tex.x, uv, max(texture_last_level(rec.tex.x) - 2.0, 0.0)).a * rec.base_color.a;
        variation = max(abs(middle - mean), abs(local - mean));
    }
    return traced_fade_coverage(alpha, mean, variation);
}

// The blended faces' side of the water (waterClip, deferredUtil.glsl): 1
// keeps the camera's side (drawn after the water), 2 the other side (drawn
// before it, POOL_ALPHA_PRE_WATER); 0, every other use, keeps all. A face
// crossing the surface is drawn in both lists, each half here. Only while
// the camera is above the water, as the lists are split
// (blend_order::water_sides); under it nothing is clipped, as before. The
// flat region water height (`frame.params.y`, main_water_height), the one
// the lists are split at, as LLDrawPoolAlpha uses getWaterHeight for both;
// not enhanced water's displaced level at the camera (`cam_up.w`), or a
// face within the waves would lose a slice, or be drawn twice unclipped.
// With enhanced water's waves the cut is at the waves' surface where the
// fragment is (water_surface_z), within the band they move the water in
// (`sea.wind.w`, the highest crest, as the lists widen their split by it:
// scene/mod.rs): cut at the flat level, a swimsuit's see-through part
// under a passing crest was drawn after the water, over it.
override WATER_CLIP: u32 = 0u;

fn water_clip_level(world_pos: vec3<f32>) -> f32 {
    let h = frame.params.y;
    if (!water_fx_on(1u) || abs(world_pos.z - h) > water_fx.sea.wind.w + 0.3) {
        return h;
    }
    return water_surface_z(world_pos.xy, h);
}

// Whether the camera is under the water for the blended faces' split: by
// the waves at the camera (`cam_up.w`, the renderer's camera_water_level,
// as the lists are split: scene/mod.rs build_lists), the still water in a
// reflection.
fn water_clip_camera_under() -> bool {
    return frame.camera_pos.z < select(frame.cam_up.w, frame.params.y, in_reflection_pass());
}

// Whether `world_pos` is on the camera's side (above) of the water for the
// split.
fn water_clip_above(world_pos: vec3<f32>) -> bool {
    // The drawn water takes precedence. Reconstruct the waves only where
    // that depth is missing. The waves worked out again here leave out the
    // chop's sway, and far off the water's mesh is straight across cells
    // metres wide, so a face just under the waves by them could stand in
    // front of the water as drawn, drawn before it with no fog and kept by
    // its depth: underwater plants with see-through leaves showed dark over
    // the waves at a grazing view (the human, 2026-12-01)
    let drawn = water_drawn_over(world_pos);
    if (drawn >= 0) {
        return drawn == 0;
    }
    return world_pos.z >= water_clip_level(world_pos);
}

fn water_clip(world_pos: vec3<f32>) {
    if (WATER_CLIP == 0u || water_clip_camera_under()) {
        return;
    }
    if ((WATER_CLIP == 1u) != water_clip_above(world_pos)) {
        discard;
    }
}

// Which depth holds the surface behind a blended texel, in the pipelines
// that draw the blended faces into the lighting depth (the occlusion's and
// the contact shadows'): 1 the prepass's (`depth_tex`), for the solid
// texels, which make the solid depth; 2 the solid depth (`solid_depth`),
// for the others. 0 in every other pipeline: each texel at its own.
override LAYER_BEHIND: u32 = 0u;

fn behind_depth(px: vec2<i32>) -> f32 {
    if (LAYER_BEHIND == 1u) {
        return textureLoad(depth_tex, px, 0);
    }
    return textureLoad(solid_depth, px, 0);
}

// Where the surface of depth `depth` in the pixel `px` stands, from the
// camera (as common.wgsl `on_occlusion_surface`).
fn behind_point(px: vec2<i32>, depth: f32) -> vec3<f32> {
    var size = vec2<f32>(textureDimensions(solid_depth));
    if (LAYER_BEHIND == 1u) {
        size = vec2<f32>(textureDimensions(depth_tex));
    }
    let uv = (vec2<f32>(px) + 0.5) / size;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let seen = frame.inv_view_proj_rot * vec4<f32>(ndc, max(depth, 1e-7), 1.0);
    return seen.xyz / seen.w;
}

// The cosines between which a blended texel turned from the surface behind
// it stops lying on it (rt_view.wgsl LAYER_TURN_CLEAR and LAYER_TURN, of
// the sun's rays).
const LYING_TURN_CLEAR: f32 = 0.8;
const LYING_TURN: f32 = 0.9;

// The mean opacity from which a face's texture is opaque throughout.
const LYING_OPAQUE_MEAN: f32 = 254.5 / 255.0;

// How much a blended texel `here` from the camera lies on the solid
// surface seen `there` behind it, the two turned by the cosine `turn` from
// each other, the texture of its face being of the mean opacity `mean`: 1
// for a layer on that surface, which stays out of the lighting depth; 0
// for a face of its own, which stands in it. A layer as the shading and
// the sun's rays hold it to be (common.wgsl `layer_on_surface`, within
// 3 cm or a hundredth of its distance; rt_view.wgsl `lies_on`, turned as
// the surface): its fainter texels take that surface's occlusion and
// shadows, and the sun's rays pass it on their way there. Its texels
// opaque to the eye stood in the depth as islands that far before the
// surface, and the contact shadows, whose reach grows with the distance,
// cast dark dashes from them on it: along the clouds of a sky dome whose
// layer of clouds hangs some metres before its backdrop, hundreds of
// metres off (2026-12-13, grid).
// Not a face whose texture is opaque throughout, which has no such
// islands: the top of a blended crate seen from far above keeps its depth,
// and its sides theirs beside it. Not a face turned across the surface:
// the side of a shoe 2 cm over the ground casts on it (issue 988).
fn lying_share(here: f32, there: f32, turn: f32, mean: f32) -> f32 {
    if (mean >= LYING_OPAQUE_MEAN) {
        return 0.0;
    }
    return layer_on_surface(here, there) * smoothstep(LYING_TURN_CLEAR, LYING_TURN, turn);
}

// `lying_share` of the texel of the face of `rec` drawn at `clip`, against
// the surface behind it in its pixel (`behind_depth`). None of the rigged
// faces: a layer worn on a body has its own rules (`receiver_coverage`,
// `risen_depth`).
fn texel_lies(rec: DrawRecord, uv: vec2<f32>, clip: vec4<f32>, world_pos: vec3<f32>, normal: vec3<f32>) -> f32 {
    if (LAYER_BEHIND == 0u || (frame_light_mode_w() & LAYER_LYING_OFF) != 0u
            || (rec.flags.x & (FLAG_SKINNED | FLAG_PORTAL_EFFECT)) != 0u) {
        return 0.0;
    }
    let px = vec2<i32>(clip.xy);
    let behind = behind_depth(px);
    // (reversed depth: 0 is the sky; a texel behind the surface is not drawn)
    if (behind <= 0.0 || behind >= clip.z) {
        return 0.0;
    }
    let here = distance(world_pos, frame.camera_pos.xyz);
    let at = behind_point(px, behind);
    let there = length(at);
    if (layer_on_surface(here, there) <= 0.0) {
        return 0.0;
    }
    let mean = sample_tex_level(rec.tex.x, uv, 32.0).a;
    if (mean >= LYING_OPAQUE_MEAN) {
        return 0.0;
    }
    // the surface's slope, from its neighbour nearer in depth each way
    let left = behind_depth(px - vec2<i32>(1, 0));
    let right = behind_depth(px + vec2<i32>(1, 0));
    let up = behind_depth(px - vec2<i32>(0, 1));
    let down = behind_depth(px + vec2<i32>(0, 1));
    let across = select(
        behind_point(px + vec2<i32>(1, 0), right) - at,
        at - behind_point(px - vec2<i32>(1, 0), left),
        abs(left - behind) < abs(right - behind),
    );
    let along = select(
        behind_point(px + vec2<i32>(0, 1), down) - at,
        at - behind_point(px - vec2<i32>(0, 1), up),
        abs(up - behind) < abs(down - behind),
    );
    let turn = abs(dot(normalize(normal), normalize(cross(across, along))));
    // (a slope read across an edge may be none: not a number)
    if (!(turn > LYING_TURN_CLEAR)) {
        return 0.0;
    }
    return lying_share(here, there, turn, mean);
}

// Depth of the blended faces from an opacity of DEPTH_CONTACT_ALPHA: those
// opaque to the eye, drawn over a copy of the prepass for the occlusion
// and the contact shadows (contact_shadows.rs); the half covered ones of
// the rigged faces and of the faces under the water.
// (returns the texel's alpha)
fn depth_contact(record: u32, uv: vec2<f32>, world_pos: vec3<f32>) -> f32 {
    let rec = records[record];
    if ((rec.flags.x & FLAG_PORTAL_EFFECT) != 0u) {
        // Its solid core occludes through the same opening; the decorative
        // quad corners/corona must never add a rectangular occluder.
        if (length((uv * 2.0 - vec2<f32>(1.0)) * PORTAL_SURFACE_SCALE) > 1.0) { discard; }
        return 1.0;
    }
    portal_clip(rec, world_pos);
    var alpha = sample_tex(rec.tex.x, uv).a * rec.base_color.a;
    if (TRACE_RECEIVER_PASS) { alpha = receiver_coverage(rec, uv, alpha); }
    if (alpha < DEPTH_CONTACT_ALPHA) {
        discard;
    }
    water_clip(world_pos);
    return alpha;
}

@fragment
fn fs_depth_contact(in: VsOut, @builtin(front_facing) front: bool) {
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    _ = depth_contact(in.record, in.uv, in.world_pos);
    // (a layer lying on the surface behind it: the rising texels' pass
    // writes what of its depth there is to write, `fs_depth_occlusion`)
    if (texel_lies(records[in.record], in.uv, in.clip, in.world_pos, in.normal) > 0.0) { discard; }
}

// fs_depth_contact with the normal and the motion (FSR's blended faces).
@fragment
fn fs_depth_contact_normal(in: DepthMaskOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    _ = depth_contact(in.record, in.uv, in.world_pos);
    // (as fs_depth_contact: the surface behind keeps its normal)
    if (texel_lies(records[in.record], in.uv, in.clip, in.world_pos, in.normal) > 0.0) { discard; }
    return depth_normal(in.normal, front, in.motion_cur, in.motion_prev, normal_composition(records[in.record]));
}

// The pipeline that draws the furthest see-through rigged surface of each
// pixel, before the solid ones, in place of the nearest (`fs_sky_layer`).
override FAR_LAYER: bool = false;
// The least opacity that surface has (a hair's own faint edges tell nothing
// of what it hangs before).
const FAR_LAYER_ALPHA: f32 = 0.1;

// The nearest fading surface that needs its own probe lighting. This
// target has its own depth test; the opaque background keeps its lighting.
@fragment
fn fs_sky_layer(in: DepthMaskOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    if ((!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) ||
            (rec.flags.x & (FLAG_FULLBRIGHT | FLAG_PORTAL_EFFECT)) != 0u) { discard; }
    portal_clip(rec, in.world_pos);
    let face = cross(dpdy(in.world_pos), dpdx(in.world_pos));
    let raw = sample_tex(rec.tex.x, in.uv).a * rec.base_color.a;
    if (raw < 0.004 || ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && raw < rec.params.w)) { discard; }
    let skinned = (rec.flags.x & FLAG_SKINNED) != 0u;
    if (!skinned && (raw >= 1.0 || rec.base_color.a <= SCREEN_BLEND_ALPHA)) { discard; }
    let texture_mean = sample_tex_level(rec.tex.x, in.uv, 32.0).a;
    let fiber = skinned && texture_mean < SCREEN_SOLID_ALPHA && traced_mode(TRACED_BLEND_DEPTH);
    if (FAR_LAYER) {
        if (!fiber || raw < FAR_LAYER_ALPHA) { discard; }
        // (none of those a solid surface hides)
        let uv = in.motion_cur.xy / in.motion_cur.w * vec2<f32>(0.5, -0.5) + 0.5;
        let size = vec2<i32>(textureDimensions(solid_depth));
        let solid = textureLoad(solid_depth, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0);
        if (in.clip.z < solid) { discard; }
    }
    // 1 where the texel is a whole surface's. (Tested once, after: under
    // `!fiber`, AMD's compiler would remove the fibres too, see
    // BLEND_WRITES_DEPTH)
    var whole = 0.0;
    if (!fiber) {
        whole = 1.0;
        if (!(raw >= 1.0 || rec.base_color.a <= SCREEN_BLEND_ALPHA)) {
            let alpha = receiver_coverage(rec, in.uv, raw);
            whole = select(0.0, 1.0, alpha >= SCREEN_SOLID_ALPHA || room_mask_share(alpha, texture_mean * rec.base_color.a, 0.0) >= 1.0);
        }
    }
    if (whole > 0.5) { discard; }
    let n = normalize(select(-in.normal, in.normal, front));
    // The GI uses the smooth normal. The visibility rays start off the
    // actual triangle, including on the back of a double-sided face.
    var flat = n;
    if (dot(face, face) > 0.0) { flat = normalize(select(-face, face, dot(n, face) >= 0.0)); }
    let bits = vec2<u32>(round(oct_encode(flat) * 31.0));
    return vec4<f32>(oct_encode(n), distance(in.world_pos, frame.camera_pos.xyz), select(-1.0, 1.0, raw >= SCREEN_BLEND_ALPHA) * (1.0 + f32(bits.x | (bits.y << 5u) | select(0u, 1024u, fiber))));
}

// What a blended face opaque to the eye adds to the encoded normal's y in
// Ray Reconstruction's copy of the motion (dlss_guides.wgsl holds the same
// value): the encoded normal itself lies within 0 and 1.
const NORMAL_RR_FACE: f32 = 2.0;

// fs_depth_contact_normal with the normal marked (renderer.rs `RrInputs`,
// `rr_blend`): the guides take this face's normal there.
@fragment
fn fs_depth_rr_face(in: DepthMaskOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    _ = depth_contact(in.record, in.uv, in.world_pos);
    let n = depth_normal(in.normal, front, in.motion_cur, in.motion_prev, normal_composition(records[in.record]));
    return n + vec4<f32>(0.0, NORMAL_RR_FACE, 0.0, 0.0);
}

// Within how far of the solid surface behind it a fading blended texel
// rises out of that surface in the occlusion's depth (m); not at all from
// twice that.
const OCCLUSION_RISE: f32 = 0.008;

// The depth a blended texel of `alpha` writes into the occlusion's depth
// once the solid ones are in it, from its own (`clip`, the fragment's
// position) and that of the solid surface behind it (`solid`, the solid
// depth of its pixel; reversed, 0 for the sky); 0, the sky's, where it
// writes none. Opaque to the eye (SCREEN_BLEND_ALPHA), its own. Fainter,
// none: the occlusion of what stands behind a pane of glass stays its own.
// Unless it lies just over that surface: a layer that fades out over a
// skin (a tattoo, a blush, a second skin, some millimetres over the body)
// rises out of the skin's depth from one half (DEPTH_CONTACT_ALPHA) to its
// own where it is opaque to the eye, a slope instead of a ledge along the
// line where it enters that depth, which the occlusion and the contact
// shadows drew as a line around it.
// (The main view's projection has no far plane: its depth is the near
// plane over the distance along the view.)
fn risen_depth(clip: vec4<f32>, solid: f32, alpha: f32) -> f32 {
    if (alpha >= SCREEN_BLEND_ALPHA) {
        return clip.z;
    }
    let along = 1.0 / clip.w;
    // from the texel to the surface behind it, along the view (m)
    let gap = along * (clip.z / max(solid, 1e-9) - 1.0);
    let over = 1.0 - smoothstep(OCCLUSION_RISE, 2.0 * OCCLUSION_RISE, gap);
    let risen = over * smoothstep(DEPTH_CONTACT_ALPHA, SCREEN_BLEND_ALPHA, alpha);
    if (gap < 0.0 || risen <= 0.0) {
        return 0.0;
    }
    return clip.z * along / (along + gap * (1.0 - risen));
}

// The depth a blended texel opaque to the eye writes into the lighting
// depth when it lies by `lies` on the surface behind it (`lying_share`;
// `behind`, that surface's depth in its pixel): its own at 0, none at 1 (0,
// the sky's: the surface's own stays), and between the two a depth that
// goes back from one to the other, so that a layer leaving its surface
// draws no ledge there. As `risen_depth`, it only ever moves away.
fn lying_depth(clip: vec4<f32>, behind: f32, lies: f32) -> f32 {
    if (lies <= 0.0) {
        return clip.z;
    }
    if (lies >= 1.0) {
        return 0.0;
    }
    let along = 1.0 / clip.w;
    let gap = along * (clip.z / max(behind, 1e-9) - 1.0);
    return clip.z * along / (along + gap * lies);
}

// The blended texels not yet solid into the occlusion's depth and the
// contact shadows' (risen_depth), after the solid ones
// (fs_depth_contact). Depth alone: a texel rising out of a surface leaves
// that surface its normal (those opaque to the eye have theirs from
// fs_depth_contact_normal). The depth only ever moves away: what the depth
// test rules out before the shader stays ruled out.
@fragment
@early_depth_test(less_equal)
fn fs_depth_occlusion(in: VsOut, @builtin(front_facing) front: bool) -> @builtin(frag_depth) f32 {
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    let alpha = depth_contact(in.record, in.uv, in.world_pos);
    // (common.wgsl `solid_depth`, of the size of the depth written here)
    let coverage = receiver_coverage(records[in.record], in.uv, alpha);
    if (coverage >= SCREEN_BLEND_ALPHA) {
        // opaque to the eye, on the surface behind it: the two passes
        // before this one left it out
        let lies = texel_lies(records[in.record], in.uv, in.clip, in.world_pos, in.normal);
        if (lies > 0.0) {
            return lying_depth(in.clip, behind_depth(vec2<i32>(in.clip.xy)), lies);
        }
    }
    return risen_depth(in.clip, textureLoad(solid_depth, vec2<i32>(in.clip.xy), 0), coverage);
}

// Depth of the rigged blended faces nearly opaque, before any of their
// colour (RiggedBlendDepth::Runs): what such a texel hides behind it
// shows through it by 5 % at most, while a fainter one, a soft strand edge,
// must not hide the strands drawn after it (#935).
@fragment
fn fs_depth_opaque(in: VsOut, @builtin(front_facing) front: bool) {
    let rec = records[in.record];
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    portal_clip(rec, in.world_pos);
    if (sample_tex(rec.tex.x, in.uv).a * rec.base_color.a < 0.95) {
        discard;
    }
    water_clip(in.world_pos);
}

struct Material {
    color: vec4<f32>,
    n: vec3<f32>,
    metallic: f32,
    roughness: f32,
    emissive: vec3<f32>,
    // legacy material (LLMaterial): specular color (linear) and glossiness,
    // environment reflection intensity
    legacy_spec: vec4<f32>,
    legacy_env: f32,
    // legacy "emissive mask": share of the unlit color (the texture alpha)
    unlit: f32,
    // ambient occlusion of the normal map's relief (normal_map_occlusion)
    occlusion: f32,
    // PBR: the material's own occlusion, the red of its packed
    // occlusion-roughness-metal map (softenLightF.glsl: ao = orm.r), 1 for
    // any other face
    ao: f32,
    // the face's normal without its normal map, which offsets the shadow
    // lookup (shadow_normal)
    geo_n: vec3<f32>,
    // the roughness the reflections choose their rays by, the G-buffer's
    // (`shade_material`): the material's, without what the specular
    // anti-aliasing adds to it for the face's own turn, with what the grain
    // of its normal map adds (`eval_material_base`)
    own_roughness: f32,
};

// The size of a texture's finest level here, in texels.
fn tex_size(idx: u32) -> vec2<f32> {
    return vec2<f32>(textureDimensions(tex_pages[texture_page_index(tex_loc.values[idx])]));
}

// The roughness a material's reflection of its surroundings is shaded with:
// the one the lights' highlights take, widened by the specular
// anti-aliasing, or the material's own where the traced reflections take
// that reflection's place. They work it out again from the G-buffer, which
// holds the material's own (`shade_material`), to take it out of the lit
// colour: shaded with another roughness, part of the probes' reflection
// stayed under the traced one, or more than it left with it.
fn env_roughness(m: Material) -> f32 {
    return select(m.roughness, m.own_roughness, traced_mode(TRACED_REFLECTIONS));
}

// Where a polished face is shaded from, while the traced reflections take
// the place of its own: the point, the way to the eye and the normal they
// find again from the depth and the G-buffer (`view_ray_to`, `fs_ssr_rt`),
// rather than the vertices' own, a rounding away: the probes' image was
// taken out that far beside where it was given, which left pale lines.
struct TracedView { at: vec3<f32>, v: vec3<f32>, n: vec3<f32> }

// `n` as the G-buffer gives it back: a normal along no axis is rounded there,
// and a mirror doubles what it is off by. At the Standard precision (8 bits)
// the shading keeps the finer normal: its lamps' highlights would step too.
fn held_normal(n: vec3<f32>) -> vec3<f32> {
    let e = oct_encode(normalize(n));
    if ((frame_light_mode_w() & GBUF_FLOAT) != 0u) {
        return oct_decode(unpack2x16float(pack2x16float(e)));
    }
    return oct_decode(unpack2x16unorm(pack2x16unorm(e)));
}

fn seen_as_traced(m: Material, clip: vec4<f32>, world_pos: vec3<f32>) -> TracedView {
    if (!traced_mode(TRACED_REFLECTIONS) || m.own_roughness > 0.6) {
        return TracedView(world_pos, normalize(frame.camera_pos.xyz - world_pos), m.n);
    }
    let away = view_ray_to(clip.xy, clip.z);
    return TracedView(frame.camera_pos.xyz + away, -normalize(away), held_normal(m.n));
}

// The normal that moves a fragment's shadow lookup off its surface. The
// Legacy Viewer moves it towards the light (sampleDirectionalShadow,
// deferred/shadowUtil.glsl), which leaves the place read in the map
// unchanged whatever the normal map; moved along the normal-mapped normal,
// the lookup followed the relief of the map and drew its pattern along the
// shadow edges. AURORA_SHADOW_FILTER=mapped brings that back, to compare.
fn shadow_normal(m: Material) -> vec3<f32> {
    if ((frame_light_mode_z() & SHADOW_OFFSET_MAPPED) != 0u) {
        return m.n;
    }
    return m.geo_n;
}

// Enhanced water on the avatar a record belongs to (types.rs AVATAR_WATER,
// the entry after its skeleton's snow block: its water line in the second
// column, its block of wet memory plus one in x of the third), a rigged
// mesh's from its base, a worn prim's from its anchor's skeleton (palettes
// are PALETTE_STRIDE apart); all zero for the rest. Only what the viewer
// marked (AVATAR_SNOW_MARK): the identity a palette starts with is no
// water. What hangs from a mover is anchored to a slot that is no
// skeleton's: the entry is cleared when the slot is taken for movers (the
// viewer's anchors.rs).
fn avatar_water(rec: DrawRecord) -> mat4x4<f32> {
    if ((rec.flags.x & (FLAG_SKINNED | FLAG_ANCHORED)) == 0u) {
        return mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    }
    // (the skeleton's first entry, as the snow finds it)
    let m = palettes[avatar_snow_base(rec) + AVATAR_WATER];
    if (m[3][3] != AVATAR_SNOW_MARK) {
        return mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    }
    return m;
}

// Enhanced water's wet look (scene/avatar_wet.rs; after PyKat Resident's
// Radiance Viewer, rdWetLookF.glsl and rdwetlook.cpp, originally LGPL 2.1): how wet joint
// `joint` of wet block `block` keeps a point `offset` from it (in the
// skeleton's frame, `linear` the joint's). Its eight cells lie along the
// up the water had in the joint's frame when it got wet, either way from
// the joint, and turn with it: an arm dipped stays wet where it was in
// the water, wherever it goes.
fn avatar_wet_joint(block: u32, joint: u32, offset: vec3<f32>, linear: mat3x3<f32>) -> f32 {
    let d = avatar_data.wet[block * AVATAR_WET_JOINTS + min(joint, AVATAR_WET_JOINTS - 1u)];
    if ((d.x | d.y) == 0u) { return 0.0; }
    let a = unpack2x16snorm(d.z);
    let b = unpack2x16snorm(d.w);
    let along = linear * vec3<f32>(a, b.x);
    let reach = max(b.y * 2.0, 0.05);
    let t = clamp(dot(offset, along) / max(length(along), 1e-6) / (2.0 * reach) + 0.5, 0.0, 1.0) * 8.0 - 0.5;
    let i = u32(clamp(floor(t), 0.0, 7.0));
    let f = clamp(t - f32(i), 0.0, 1.0);
    let cells = array<vec4<f32>, 2>(unpack4x8unorm(d.x), unpack4x8unorm(d.y));
    let lo = cells[i / 4u][i % 4u];
    let j = min(i + 1u, 7u);
    let hi = cells[j / 4u][j % 4u];
    return mix(lo, hi, f);
}

// How wet the memory keeps a vertex: a rigged mesh's, its joints' by their
// weights (the vertex where each holds it); a worn prim's, its attachment
// point's. `block`: the wearer's block (types.rs AVATAR_WET_BLOCKS).
fn avatar_wet_memory(rec: DrawRecord, in: VsIn, pos: vec4<f32>, block: u32) -> f32 {
    if ((rec.flags.x & FLAG_SKINNED) != 0u) {
        var wet = 0.0;
        var sum = 0.0;
        for (var k = 0u; k < 4u; k++) {
            let w = in.weights[k];
            if (w <= 0.0) { continue; }
            let b = skin_binds[rec.flags.z + in.joints[k]];
            let p = palettes[rec.flags.y + b.joint.x];
            let linear = mat3x3<f32>(p[0].xyz, p[1].xyz, p[2].xyz);
            let local = (b.inverse_bind * pos).xyz;
            wet += avatar_wet_joint(block, source_joint(b.joint), linear * local, linear) * w;
            sum += w;
        }
        return wet / max(sum, 1e-4);
    }
    if ((rec.flags.x & FLAG_ANCHORED) != 0u) {
        let p = palettes[rec.flags.y];
        let linear = mat3x3<f32>(p[0].xyz, p[1].xyz, p[2].xyz);
        return avatar_wet_joint(block, rec.flags.y % PALETTE_STRIDE, linear * (rec.model * pos).xyz, linear);
    }
    return 0.0;
}

// The wet look's grain (rdWetLookF.glsl rad_wet_hash, rad_wet_value_noise,
// rad_wet_shimmer_layers): smooth value noise, -1 to 1, of a few
// thousand cells across the face's texture, on a grid tilted against time
// so the change never pauses, two layers half a step apart.
fn avatar_wet_hash(cell: vec3<f32>) -> f32 {
    let q = bitcast<vec3<u32>>(vec3<i32>(cell));
    var h = (q.x * 1597334677u) ^ (q.y * 3812015801u) ^ (q.z * 2741598923u);
    h = (h ^ (h >> 16u)) * 2246822519u;
    h ^= h >> 13u;
    return f32(h) * (1.0 / 4294967295.0);
}

fn avatar_wet_value_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(avatar_wet_hash(i), avatar_wet_hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
    let b = mix(avatar_wet_hash(i + vec3<f32>(0.0, 1.0, 0.0)), avatar_wet_hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
    let c = mix(avatar_wet_hash(i + vec3<f32>(0.0, 0.0, 1.0)), avatar_wet_hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
    let d = mix(avatar_wet_hash(i + vec3<f32>(0.0, 1.0, 1.0)), avatar_wet_hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

fn avatar_wet_layers(cells: vec2<f32>, t: f32) -> f32 {
    let tilt = mat3x3<f32>(vec3<f32>(0.0, 0.8, 0.6), vec3<f32>(-0.8, 0.36, -0.48), vec3<f32>(-0.6, -0.48, 0.64));
    let p = tilt * vec3<f32>(cells, t);
    let a = avatar_wet_value_noise(p) * 2.0 - 1.0;
    let b = avatar_wet_value_noise(p + vec3<f32>(17.5, 41.5, 0.5)) * 2.0 - 1.0;
    return (a + b) * 0.7071;
}

// The grain at texture point `uv` of a point `w` wet: moving while its
// film is fresh, still from half wet down (rad_wet_shimmer). Where its
// cells (1500 across the texture) get smaller than a pixel it is read on
// coarser ones, two octaves blended, never under a pixel and a third:
// faded out there instead (they would flicker), it was gone from a few
// metres off, and the wet look lost its grain (Radiance's author's review,
// 2026-12-01).
fn avatar_wet_shimmer_at(cells: vec2<f32>, motion: f32) -> f32 {
    let still = avatar_wet_layers(cells, 0.0);
    if (motion <= 0.0) { return still; }
    let moving = avatar_wet_layers(cells, (frame.camera_pos.w % 1000.0));
    // toward the still pattern as it slows, never running backwards
    return mix(still, moving, motion) / sqrt((1.0 - motion) * (1.0 - motion) + motion * motion);
}
fn avatar_wet_shimmer(uv: vec2<f32>, w: f32) -> f32 {
    // (a little coarser than Radiance's 2000, its author's pick on seeing
    // ours, 2026-12-01)
    let cells = uv * 1500.0;
    let fine = max(length(dpdx(cells)), length(dpdy(cells)));
    let lod = log2(max(fine / 0.75, 1.0));
    let k = floor(lod);
    let t = lod - k;
    let motion = smoothstep(0.5, 1.0, w);
    let a = avatar_wet_shimmer_at(cells * exp2(-k), motion);
    let b = avatar_wet_shimmer_at(cells * exp2(-k - 1.0) + vec2<f32>(31.7, 12.9), motion);
    // (two independent noises blended lose contrast half way: restored)
    let n = mix(a, b, t) / sqrt((1.0 - t) * (1.0 - t) + t * t);
    return clamp(n, -1.0, 1.0);
}

// How much it shines by its wetness (rad_wet_shine): 0 dry, 1 soaked, 2
// under a fresh film; and a value blended dry, soaked, fresh by it.
fn avatar_wet_shine(w: f32) -> f32 {
    if (w < 0.33) { return 0.35 * w / 0.33; }
    if (w < 0.75) { return mix(0.35, 1.0, (w - 0.33) / 0.42); }
    if (w < 0.95) { return mix(1.0, 1.3, (w - 0.75) / 0.2); }
    return mix(1.3, 2.0, clamp((w - 0.95) / 0.05, 0.0, 1.0));
}

fn avatar_wet_blend(dry: f32, soaked: f32, fresh: f32, shine: f32) -> f32 {
    return select(mix(soaked, fresh, shine - 1.0), mix(dry, soaked, shine), shine < 1.0);
}

// Where the wet look's patches are wetter or drier (0..1): smooth noise of
// some 20 cm over the body at rest, so a damp shirt or skin dries unevenly
// instead of fading as a whole.
fn avatar_wet_patches(rest: vec3<f32>) -> f32 {
    return avatar_wet_value_noise(rest * 5.0) * 0.65 + avatar_wet_value_noise(rest * 12.0 + vec3<f32>(7.1, 3.3, 5.9)) * 0.35;
}

// A bead of water at a point of a sealed surface: x how far in it is (0
// outside, 1 at its centre), yzw which way the point lies from its centre
// over the body at rest (1 at its rim). One in some cells of about 2.5 cm
// over the body at rest, as many as `density` (0..1) lets; they stay put
// (a change of wetness never moves them: that snapped them about).
fn avatar_wet_bead(rest: vec3<f32>, density: f32) -> vec4<f32> {
    let q = rest * 40.0;
    let cell = floor(q);
    if (avatar_wet_hash(cell) > density) { return vec4<f32>(0.0); }
    let f = q - cell;
    let centre = vec3<f32>(0.5) + (vec3<f32>(avatar_wet_hash(cell + vec3<f32>(11.0, 0.0, 0.0)),
        avatar_wet_hash(cell + vec3<f32>(0.0, 23.0, 0.0)), avatar_wet_hash(cell + vec3<f32>(0.0, 0.0, 37.0))) - 0.5) * 0.5;
    // (within its cell, wherever the jitter puts it: no bead cut by a cell's edge)
    let radius = 0.08 + 0.12 * avatar_wet_hash(cell + vec3<f32>(51.0, 7.0, 3.0));
    let off = (f - centre) / radius;
    let d = length(off);
    if (d >= 1.0) { return vec4<f32>(0.0); }
    return vec4<f32>(sqrt(1.0 - d * d), off);
}

// A drop running down a sealed surface while it is soaked (`running`,
// 0..1), the same shape as a bead's (`avatar_wet_bead`): in cells of 5 cm
// over the body at rest, a few hold one, which slides through it along
// `down` (the world's down at rest: downhill whatever the mesh's axes) at
// some 2.5 cm a second (`time`, s), drawn out into a tail behind it, and
// fades in and out at the cell's edges.
fn avatar_wet_runner(rest: vec3<f32>, down: vec3<f32>, running: f32, time: f32) -> vec4<f32> {
    if (running <= 0.0) { return vec4<f32>(0.0); }
    let q = rest * 20.0;
    let cell = floor(q);
    if (avatar_wet_hash(cell + vec3<f32>(91.0, 13.0, 7.0)) > 0.15 * running) { return vec4<f32>(0.0); }
    let f = q - cell;
    let phase = fract(avatar_wet_hash(cell + vec3<f32>(73.0, 5.0, 29.0)) + time * 0.5);
    let radius = 0.08 + 0.05 * avatar_wet_hash(cell + vec3<f32>(51.0, 7.0, 3.0));
    let jitter = (vec3<f32>(avatar_wet_hash(cell + vec3<f32>(11.0, 0.0, 0.0)),
        avatar_wet_hash(cell + vec3<f32>(0.0, 23.0, 0.0)), avatar_wet_hash(cell + vec3<f32>(0.0, 0.0, 37.0))) - 0.5) * 0.3;
    let centre = vec3<f32>(0.5) + jitter + down * (0.7 * phase - 0.35);
    let off = (f - centre) / radius;
    // round ahead, a tail four times as long behind (against `down`)
    let ahead = dot(off, down);
    let side = off - down * ahead;
    let along = select(ahead / 4.0, ahead, ahead > 0.0);
    let shaped = side + down * along;
    let d = length(shaped);
    if (d >= 1.0) { return vec4<f32>(0.0); }
    let fade = smoothstep(0.0, 0.12, phase) * (1.0 - smoothstep(0.82, 1.0, phase)) * running;
    return vec4<f32>(sqrt(1.0 - d * d) * fade, shaped);
}

// A direction `v` over the body at rest, as it lies on the surface in the
// world: through the screen derivatives of both positions (`dr*` at rest,
// `dw*` in the world), whatever the skinning between them.
fn avatar_wet_rest_to_world(v: vec3<f32>, drx: vec3<f32>, dry: vec3<f32>, dwx: vec3<f32>, dwy: vec3<f32>) -> vec3<f32> {
    let a = dot(drx, drx);
    let b = dot(drx, dry);
    let c = dot(dry, dry);
    let det = a * c - b * b;
    if (abs(det) < 1e-30) { return vec3<f32>(0.0); }
    let p = dot(drx, v);
    let q = dot(dry, v);
    return ((c * p - b * q) * dwx + (a * q - b * p) * dwy) / det;
}

// How much a face's average colour (sRGB, its texture's smallest mip times
// its colour) looks like skin, 0..1: warm, red above green above blue, of a
// hue from some 8 to 45 degrees and a saturation from pale to deep brown.
// For a face whose material says nothing of its surface (avatar_wet_on):
// a skin layer worn over the body (a spanker's, with no specular nor
// glossiness) was taken for cloth and darkened as a soaked shirt beside its
// sealed body (the human, 2026-11-29). Cloth of a skin's tone is taken for
// skin: it darkens less, which shows far less than a skin taken for cloth.
fn avatar_wet_skin_tone(c: vec3<f32>) -> f32 {
    let hi = max(c.r, max(c.g, c.b));
    let lo = min(c.r, min(c.g, c.b));
    if (hi < 0.12 || hi - lo < 1e-3 || c.r < c.g || c.g < c.b) { return 0.0; }
    let sat = (hi - lo) / hi;
    let hue = 60.0 * (c.g - c.b) / (hi - lo);
    return smoothstep(0.06, 0.14, sat) * (1.0 - smoothstep(0.7, 0.85, sat)) * smoothstep(4.0, 10.0, hue) * (1.0 - smoothstep(45.0, 55.0, hue));
}

// What the wet look's water mirrors along `r` (the sheen, the beads, the
// meniscus): the reflection probes where they cover the point, as any shiny
// face's reflection (shade_pbr), else the sky. With the sky alone, a body
// wet in a lamp-lit hot spring at night mirrored a black sky and looked dry
// (Aurora's own effect after Radiance's; the Second Life viewer, Firestorm
// and Alchemy have none).
fn avatar_wet_env(world_pos: vec3<f32>, n: vec3<f32>, r: vec3<f32>, roughness: f32, frag: vec2<f32>) -> vec3<f32> {
    if (probes_on()) {
        let s = sample_probes(probe_point(world_pos, n), frag, r, clamp(roughness, 0.0, 1.0) * probe_max_lod());
        if (s.w > 0.0) {
            return s.rgb * probe_pass_radiance();
        }
    }
    // (the sky as before, where the traced probes see it)
    return sky_color(vec3<f32>(r.x, r.y, max(r.z, -0.2))) * screen_sky(frag);
}

// The highlight shapes of the wet look, the same for the sun and for a
// local light toward `l`: the film's sheen (`amount` how much it shines,
// `fabric` how much it is a weave), a bead's glint and the meniscus' glow.
// The sheen and the glint before their strength (WET_SHEEN, WET_GLINT): the
// sun's are cut below 0.001 before it, as they always were.
const WET_SHEEN: f32 = 0.6;
const WET_GLINT: f32 = 1.2;

fn avatar_wet_sheen_lobe(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, amount: f32, fabric: f32) -> f32 {
    let h = normalize(l + v);
    return pow(max(dot(n, h), 0.0), mix(60.0, 500.0, amount) * mix(1.0, 0.4, fabric)) * max(dot(n, l), 0.0)
        * mix(2.0, 8.0, amount) * mix(1.0, 0.35, fabric);
}

fn avatar_wet_bead_lobe(dome: vec3<f32>, v: vec3<f32>, l: vec3<f32>) -> f32 {
    return pow(max(dot(reflect(-l, dome), v), 0.0), 120.0) * smoothstep(0.0, 0.1, dot(dome, l));
}

fn avatar_wet_meniscus_lobe(curve: vec3<f32>, v: vec3<f32>, l: vec3<f32>) -> f32 {
    return pow(max(dot(curve, normalize(l + v)), 0.0), 80.0) * 0.8;
}

// The lobes of one wet pixel that take light: a weight of 0 leaves one out.
struct WetLobes {
    sheen_n: vec3<f32>,
    sheen_amount: f32,
    fabric: f32,
    sheen: f32,
    dome: vec3<f32>,
    bead: f32,
    curve: vec3<f32>,
    meniscus: f32,
};

// The local lights' highlights in the wet look's lobes, summed and weighted:
// each light's colour at its attenuation, as shade_pbr takes it (the point
// lights with their traced share, the projectors through their texture and
// shadow), in the units of frame.sun_color. One walk of the lights for the
// three lobes. Before, only the sun lit the wet look: at night by a lamp,
// none of it showed. A light below zero takes nothing from them (common.wgsl
// `lamp_glint`), as in `legacy_local_spec`.
fn avatar_wet_local(world_pos: vec3<f32>, v: vec3<f32>, frag: vec2<f32>, w: WetLobes) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var lights = light_walk(world_pos, frag);
    var spots = projector_walk(lights);
    first_lights(&lights);
    let share = local_share(frag);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = shared_light(i, share);
        let to_l = lt.pos_radius.xyz - world_pos;
        let dist = length(to_l);
        let radius = lt.pos_radius.w;
        if (dist < radius) {
            lights.at += 1u;
            let l = to_l / max(dist, 1e-4);
            sum += max(lt.color_falloff.rgb, vec3<f32>(0.0)) * ll_light_atten(dist / radius, lt.color_falloff.w) * avatar_wet_lobes(w, v, l);
        }
    }
    for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
        let at = projector_at(i, world_pos, w.sheen_n, frag);
        if (at.atten > 0.0) {
            spots.at += beam_counts(spots.at, at.beam);
            sum += max(at.color, vec3<f32>(0.0)) * at.atten * avatar_wet_lobes(w, v, at.l);
        }
    }
    return sum;
}

fn avatar_wet_lobes(w: WetLobes, v: vec3<f32>, l: vec3<f32>) -> f32 {
    var s = 0.0;
    if (w.sheen > 0.0) { s += avatar_wet_sheen_lobe(w.sheen_n, v, l, w.sheen_amount, w.fabric) * WET_SHEEN * w.sheen; }
    if (w.bead > 0.0) { s += avatar_wet_bead_lobe(w.dome, v, l) * WET_GLINT * w.bead; }
    if (w.meniscus > 0.0) { s += avatar_wet_meniscus_lobe(w.curve, v, l) * w.meniscus; }
    return s;
}

// Wet on an avatar's material: whatever is under the water line now (with
// the band above it the waves wash), and what the memory keeps wet
// (`in.rest_wet.w`), after Radiance's (rdWetLookF.glsl: rad_wet_darken,
// rad_wet_shine, rad_wet_pbr, rad_wet_legacy, rad_wet_normal). How it shows
// depends on what the material says the surface is, as water does:
// - what soaks it up (matte: cloth, felt) darkens most and only takes a
//   faint sheen; a face with no material is taken as in between;
// - what it cannot soak into (smooth, glossy: skin with a material, latex,
//   leather, vinyl) darkens less, its film shines, and beads of water sit
//   on it, drawn out into trickles while fresh;
// - what lets light through (hair, fur, lace) darkens and takes a soft
//   sheen, with no beads.
// It dries in patches. Under the water it only darkens (skin against water
// hardly reflects). What lets light through stays as see-through as it was.
fn avatar_wet_on(m_in: Material, in: VsOut) -> Material {
    var m = m_in;
    // (the screen derivatives the beads' domes need, taken before any
    // branch)
    let drx = dpdx(in.rest_wet.xyz);
    let dry = dpdy(in.rest_wet.xyz);
    let dwx = dpdx(in.world_pos);
    let dwy = dpdy(in.world_pos);
    let dz = fwidth(in.world_pos.z);
    let rec = records[in.record];
    var live = 0.0;
    // in the air (1) or under the water (0)
    var air = 1.0;
    // the line where the water meets the body now (the Sea page's "Water
    // line"): a thin meniscus a few millimetres wide, never under a pixel
    // and a half, along the water line that the waves beside the avatar
    // tilt and lift each frame (avatar_wet.rs)
    var meniscus = 0.0;
    if (in.waterline.w > 0.0) {
        let line = in.waterline.x + dot(in.waterline.yz, in.world_pos.xy);
        live = 1.0 - smoothstep(line, line + in.waterline.w, in.world_pos.z);
        air = smoothstep(line - 0.02, line + 0.02, in.world_pos.z);
        if (water_fx.wet.w > 0.0) {
            let half = max(0.003, dz * 0.75);
            meniscus = 1.0 - smoothstep(half, half * 2.0, abs(in.world_pos.z - line - 0.002));
        }
    }
    if (max(in.rest_wet.w, live) <= 0.002 || hud_pass || (rec.flags.x & FLAG_FULLBRIGHT) != 0u) { return m; }
    // drying in patches: some places hold the water longer than others
    let w = clamp(max(live, in.rest_wet.w * (0.85 + 0.3 * avatar_wet_patches(in.rest_wet.xyz))), 0.0, 1.0);
    let pbr = (rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w >= 0.0;
    // what the surface does with water, from its material: 1 soaks it up,
    // 0 sealed; and whether it lets light through here (hair, fur)
    let strand = (rec.flags.x & FLAG_ALPHA_BLEND) != 0u || ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && m.color.a < 0.99);
    // a face with no material says nothing: skin (a baked body) as often as
    // cloth, so in between: darker, a light sheen, a few beads
    // judged once for the whole face, from its maps' averages (their
    // smallest mip): judged pixel by pixel, a skin's specular or roughness
    // map drew its own pattern into the wetness, as dark patches, under
    // the water too
    var absorb = 0.5;
    var face_metal = 0.0;
    // (a face with no material, or a Legacy one that gives it no specular,
    // glossiness nor environment: nothing said of its surface)
    var says_nothing = !pbr && (rec.flags.x & FLAG_LEGACY_MAT) == 0u;
    let avg = sample_tex_level(rec.tex.z, vec2<f32>(0.5), 16.0);
    if (pbr) {
        // (skin, plating, leather: a roughness of 0.4 to 0.65; cloth 0.8 and up)
        face_metal = clamp(rec.params.y * avg.b, 0.0, 1.0);
        absorb = smoothstep(0.65, 0.95, clamp(rec.params.z * avg.g, 0.03, 1.0)) * (1.0 - face_metal);
    } else if ((rec.flags.x & FLAG_LEGACY_MAT) != 0u) {
        // any real specular, at the glossiness most materials keep (their
        // exponent's default, 51: 0.2), or any environment shine: sealed
        // (the specular is linear: a map's mid grey, or "Low" shininess,
        // is some 0.05; a skin's specular map is dark, a few hundredths)
        let spec = srgb_to_linear(avg.rgb) * rec.spec_color.rgb;
        let gloss = rec.legacy.z * select(sample_tex_level(rec.tex.y, vec2<f32>(0.5), 16.0).a, 1.0, rec.tex.y == 1u);
        // and a glossiness set above the default (51: 0.2) is a surface made
        // smooth on purpose, sealed whatever its specular: a head's skin kept
        // its specular map dark (some 0.003, hardly a highlight dry) and its
        // glossiness high, and was taken for cloth, its face far darker wet
        // than its body (the human, 2026-11-29); a body's or legs' skin map
        // of a hundredth or two counts in full
        let made_smooth = smoothstep(0.24, 0.32, gloss);
        let sealed_spec = max(smoothstep(0.04, 0.15, gloss) * smoothstep(0.002, 0.012, max(spec.r, max(spec.g, spec.b))), made_smooth);
        absorb = 1.0 - max(sealed_spec, smoothstep(0.02, 0.15, rec.legacy.w * avg.a));
        says_nothing = max(max(spec.r, max(spec.g, spec.b)) * 10.0, max(gloss, rec.legacy.w * avg.a)) < 0.02;
    }
    if (says_nothing) {
        // then its colour: a skin's tone is skin (sealed), anything else in
        // between as before
        let tint = sample_tex_level(rec.tex.x, vec2<f32>(0.5), 16.0).rgb * rec.base_color.rgb;
        absorb = mix(0.5, 0.05, avatar_wet_skin_tone(tint));
    }
    if (strand) { absorb = max(absorb, 0.6); }
    // darker and deeper (rad_wet_darken: nearly all of it by a third wet),
    // the more the more it soaks; a metal's or an emissive mask's share
    // left alone; the dimming takes the pale tones the power leaves (a
    // white shirt soaked goes grey)
    // what soaks water up stays dark until nearly dry (it wicks), then
    // dries softly; no hard edge nor tide mark: when the material is
    // misread (a face's skin taken for cloth), they drew bruises
    // (only what clearly soaks it up: a partly matte skin darkens a little,
    // with no edge)
    let cloth = smoothstep(0.55, 0.9, absorb);
    let wd = mix(w, smoothstep(0.03, 0.35, w), cloth);
    let dark = select(0.9 * wd / 0.33, mix(0.9, 1.0, clamp((wd - 0.33) / 0.62, 0.0, 1.0)), wd >= 0.33)
        * (1.0 - select(m.unlit, face_metal, pbr)) * (0.45 + 0.25 * absorb + 0.3 * cloth + select(0.0, 0.3, strand));
    // darker, keeping the colour's hue (the power alone deepened skin into
    // red), a little richer on cloth
    let c = max(m.color.rgb, vec3<f32>(0.0));
    // (in linear light: a third darker on screen is about half as bright
    // here, the sRGB curve hides the rest)
    let deep = pow(c, vec3<f32>(1.0 + (1.0 + 0.5 * cloth) * dark)) * (1.0 - (0.2 + 0.25 * cloth) * dark);
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    let same_hue = c * (dot(deep, luma) / max(dot(c, luma), 1e-4));
    // never darker than wet cloth gets (about 40 % on screen) or the rest
    // (some 30 %),
    // however the face was judged: a soaked sweater went nearly black
    // (most surfaces but metal and glass darken noticeably wet, richer a
    // little; cloth the most)
    let wetted = mix(same_hue, deep, 0.15 + 0.25 * cloth);
    let floor_ratio = 1.0 - mix(0.5, 0.65, max(absorb, cloth)) * smoothstep(0.0, 0.33, wd);
    let ratio = dot(wetted, luma) / max(dot(c, luma), 1e-4);
    // as much of the darkening as the Sea page's "Darkening" asks (1 as
    // drawn; past it, darker still)
    let darkened = wetted * max(floor_ratio / max(ratio, 1e-4), 1.0);
    m.color = vec4<f32>(max(mix(c, darkened, water_fx.wet.x), vec3<f32>(0.0)), m.color.a);
    let v = normalize(frame.camera_pos.xyz - in.world_pos);
    // the lobes the local lights light, gathered for one walk of the lights
    // at the end
    var lobes: WetLobes;
    lobes.sheen = 0.0;
    lobes.bead = 0.0;
    lobes.meniscus = 0.0;
    lobes.sheen_n = m.n;
    lobes.dome = m.n;
    // (its normal leans out and up, as the water's curve climbs the body)
    lobes.curve = normalize(m.geo_n + vec3<f32>(0.0, 0.0, 0.6));
    // the meniscus: a thin bright line of the surroundings and the lights in
    // the water's curve against the body, a darker edge under it
    if (meniscus > 0.0) {
        let curve = lobes.curve;
        // (a pale line seen from any side, brighter edge on)
        let fres = 0.35 + 0.65 * pow(1.0 - max(dot(curve, v), 0.0), 5.0);
        var glow = avatar_wet_env(in.world_pos, curve, reflect(-v, curve), 0.0, in.clip.xy) * fres;
        if (frame.sun_dir.w > 0.01) {
            glow += frame.sun_color.rgb * frame.sun_dir.w * avatar_wet_meniscus_lobe(curve, v, normalize(frame.sun_dir.xyz))
                * sun_shadow(in.world_pos, m.geo_n, in.view_depth, in.clip.xy);
        }
        m.emissive += glow * meniscus * m.color.a;
        lobes.meniscus = meniscus * m.color.a;
        m.color = vec4<f32>(m.color.rgb * (1.0 - 0.2 * meniscus), m.color.a);
    }
    // the shine (rad_wet_shine), in the air only: the film's on what is
    // sealed, a faint sheen on what soaks it up
    // (little sheen on anything that soaks even partly: a knit misjudged as
    // half sealed shone like leather)
    // (as much as the Sea page's "Shine" asks, as water_effects.rs
    // `wet_shine_stage` gives it, its default 1.5: up to 1 this look,
    // scaled; from 1 to 2 toward Radiance's own on every surface, reached at
    // 2 (rdWetLookF.glsl rad_wet_pbr, rad_wet_legacy: the
    // whole shine stage whatever the material, cloth too, its soaked and
    // fresh roughness 0.12 and 0.03, the film's cover and grain on all), for
    // the human to compare with its author's wet cloth, 2026-11-30)
    let strength = water_fx.wet.y;
    let his = clamp(strength - 1.0, 0.0, 1.0);
    let ours = mix(0.6, 0.08, smoothstep(0.1, 0.5, absorb)) * select(1.0, 0.6, strand) * min(strength, 1.0);
    // Radiance's four steps as it dries, kept whatever the strength: out of
    // the water a fresh film, almost a mirror over the relief, gone in a
    // fraction of a second (1 to 0.9 wet); then soaked, darker and a little
    // shiny (the strength's share, `soaked`); the shine fading out by a
    // third wet; only then the darkening easing off. (The strength scaled
    // the whole stage, the fresh film's too: at 100 % it never came, on
    // cloth hardly a sheen, and the look read as one even fade, Radiance's
    // author's review, 2026-12-01.)
    let stage = avatar_wet_shine(w) * air;
    let soaked = mix(ours, 1.0, his);
    let fresh = clamp(stage - 1.0, 0.0, 1.0) * min(strength, 1.0);
    let shine = min(select(stage * soaked, soaked + (stage - 1.0) * (2.0 - soaked) * min(strength, 1.0), stage > 1.0), 2.0);
    if (shine <= 0.0 && water_fx.wet.z <= 0.0) { return avatar_wet_lit(m, v, lobes); }
    let sealed = 1.0 - absorb;
    // what soaks even a little is a fabric: its wet sheen soft and dim, its
    // weave still showing (a wet shirt read as satin); none toward
    // Radiance's, nor under the fresh film (water over it, not in it)
    let fabric = smoothstep(0.05, 0.4, max(absorb, cloth)) * (1.0 - his) * (1.0 - fresh);
    let film = smoothstep(0.5, 1.0, w);
    // a full film hides the relief and the grain (on what is sealed; on all
    // toward Radiance's)
    let filmed = mix(sealed, 1.0, his);
    let cover = smoothstep(0.9, 1.0, w) * air * filmed;
    // (half the relief at most: a weave or a skin's pores still show; all
    // of it under the fresh film, on everything, as Radiance's)
    m.n = normalize(mix(m.n, m.geo_n, max(0.5 * cover * (1.0 - 0.7 * fabric), smoothstep(0.9, 1.0, w) * air * fresh)));
    // (in full on cloth, where it reads best: water caught in the weave)
    let grain = 1.0 + avatar_wet_shimmer(in.uv, w) * w * air * max(filmed, cloth) * (1.0 - cover);
    // beads on what is sealed and solid here, fewer as it dries, none under
    // a full film; faded out where they would be smaller than a few pixels
    var bead = 0.0;
    var rim = 0.0;
    // (only on what is clearly sealed: a cloth that half soaks takes none)
    // (none when the Sea page's "Beads" is off)
    let beading = smoothstep(0.4, 0.8, sealed) * water_fx.wet.z;
    if (!strand && beading > 0.0 && air > 0.0) {
        // (only where a drop is several pixels across: smaller, each one
        // was a white speck, a skin of pearls)
        let fine = max(length(drx), length(dry)) * 40.0;
        let seen = 1.0 - smoothstep(0.04, 0.09, fine);
        let density = 0.8 * beading * smoothstep(0.05, 0.45, w) * (1.0 - cover);
        if (seen > 0.0 && density > 0.0) {
            // a resting bead, or else a drop running while it is soaked
            var b = avatar_wet_bead(in.rest_wet.xyz, density);
            if (b.x <= 0.0) {
                b = avatar_wet_runner(in.rest_wet.xyz, normalize(in.rest_down), beading * smoothstep(0.3, 0.6, w) * (1.0 - cover), frame.camera_pos.w);
            }
            if (b.x > 0.0) {
                bead = smoothstep(0.0, 0.25, b.x) * seen * air;
                rim = (1.0 - smoothstep(0.05, 0.45, b.x)) * bead;
                // its dome catches the sun and the lamps as a drop does: a
                // small sharp glint where it turns a light toward the eye,
                // added over the light; the surface under it keeps its own
                // shading (a dome of the surface's normal shaded it as a
                // blister of paint)
                let out = avatar_wet_rest_to_world(b.yzw, drx, dry, dwx, dwy);
                let along = out - m.n * dot(out, m.n);
                if (dot(along, along) > 0.0) {
                    let d = length(b.yzw);
                    let dome = normalize(m.n * b.x + normalize(along) * min(d, 1.0));
                    // the surroundings in it, brightest toward its edge (Fresnel)
                    let edge = pow(1.0 - max(dot(dome, v), 0.0), 5.0);
                    m.emissive += avatar_wet_env(in.world_pos, dome, reflect(-v, dome), 0.0, in.clip.xy) * (0.02 + 0.3 * edge) * bead;
                    if (frame.sun_dir.w > 0.01) {
                        let glint = avatar_wet_bead_lobe(dome, v, normalize(frame.sun_dir.xyz));
                        if (glint > 0.001) {
                            let lit = sun_shadow(in.world_pos, m.geo_n, in.view_depth, in.clip.xy);
                            m.emissive += frame.sun_color.rgb * frame.sun_dir.w * glint * WET_GLINT * lit * bead;
                        }
                    }
                    lobes.dome = dome;
                    lobes.bead = bead;
                }
            }
        }
    }
    // a drop is clear: the surface shows through it a little darker, and its
    // thin rim refracts darker still
    m.color = vec4<f32>(m.color.rgb * (1.0 - 0.08 * bead) * (1.0 - 0.3 * rim), m.color.a);
    if (water_fx_on(2048u)) {
        // AURORA_WET_DEBUG: red soaks it up, green sealed, blue see-through,
        // bright where beads sit, by how wet
        let kind = select(vec3<f32>(absorb, sealed, 0.0), vec3<f32>(0.0, 0.0, 1.0), strand);
        m.color = vec4<f32>(mix(kind * (0.25 + 0.75 * w), vec3<f32>(1.0), bead), m.color.a);
        m.unlit = 1.0;
    }
    if (pbr) {
        let r = avatar_wet_blend(m.roughness, min(m.roughness, mix(0.12, 0.38, fabric)), min(m.roughness, mix(0.03, 0.3, fabric)), shine);
        m.roughness = clamp(mix(r * grain, 0.04, bead), 0.0, 1.0);
    } else {
        // the legacy faces' wet sheen is added over their light, their own
        // specular and environment left as they are: the legacy lighting's
        // glossy term takes light from a face lit past white (applyGlossEnv,
        // not clamped), so raising them drew dark patches on sunlit skin,
        // speckled by the grain; and its environment mixes the face toward
        // the sky it mirrors (grey blotches under clouds)
        let amount = clamp(shine * 0.5 * grain, 0.0, 1.0);
        if (amount > 0.0) {
            // (a film of water reads by a clear bright sheen over the skin
            // and a sharp highlight: water's own 2 % of the sky read as no
            // more than a slightly shinier skin)
            let fres = 0.06 + 0.94 * pow(1.0 - max(dot(m.n, v), 0.0), 5.0);
            // (a weave's sheen mirrors its surroundings blurred)
            var sheen = avatar_wet_env(in.world_pos, m.n, reflect(-v, m.n), mix(0.0, 0.4, fabric), in.clip.xy) * fres * mix(0.8, 0.45, fabric);
            if (frame.sun_dir.w > 0.01) {
                let highlight = avatar_wet_sheen_lobe(m.n, v, normalize(frame.sun_dir.xyz), amount, fabric);
                if (highlight > 0.001) {
                    sheen += frame.sun_color.rgb * frame.sun_dir.w * highlight * WET_SHEEN
                        * sun_shadow(in.world_pos, m.geo_n, in.view_depth, in.clip.xy);
                }
            }
            m.emissive += sheen * amount * m.color.a;
            lobes.sheen_n = m.n;
            lobes.sheen_amount = amount;
            lobes.fabric = fabric;
            lobes.sheen = amount * m.color.a;
        }
    }
    return avatar_wet_lit(m, v, lobes);
}

// The wet look's highlights from the local lights (avatar_wet_local), added
// over the light as the sun's are, by shade_material (avatar_wet_local_light),
// once a blended layer's own share of the lamps is known. A PBR face's own
// highlights already take them (its roughness lowered): only its beads and
// meniscus are added there.
fn avatar_wet_lit(m: Material, v: vec3<f32>, lobes: WetLobes) -> Material {
    wet_lobes = lobes;
    wet_view = v;
    return m;
}

// The lobes avatar_wet_on left for this fragment: none (all weights 0)
// unless it ran. One material per invocation, so the last is its own.
var<private> wet_lobes: WetLobes;
var<private> wet_view: vec3<f32>;

// Whether they take light.
fn wet_lit() -> bool {
    return wet_lobes.sheen > 0.0 || wet_lobes.bead > 0.0 || wet_lobes.meniscus > 0.0;
}

fn avatar_wet_local_light(in: VsOut) -> vec3<f32> {
    let w = wet_lobes;
    if (!wet_lit()) {
        return vec3<f32>(0.0);
    }
    // added to the emissive, which a classic sky scales by its final scale
    // (1.1), where the local lights take their own (0.9): as theirs
    return avatar_wet_local(in.world_pos, wet_view, in.clip.xy, w) * ll_local_scale() / ll_final_scale();
}

// Aurora Weather: the snow on avatars (the viewer's scene/avatar_snow.rs).
// Each skeleton's palette holds a block of it from AVATAR_SNOW: a header
// (the mark, the skeleton's rotation in its first three columns, the most
// snow on any side in w of the first), the joint leading each region (two
// to a float), the region of each palette entry (joints then anchors, four
// to a float), then six amounts per region, one per side of its leading
// joint's frame (+X, -X, +Y, -Y, +Z, -Z). What hangs from a mover (an
// object that moves by itself, worn ones too) is anchored to a slot that is
// no skeleton's: its header is cleared when the slot is taken for movers
// (the viewer's anchors.rs), so it takes no snow here.

// Float `f` of the snow block of the palette at `base`, counted through its
// matrices columns first.
fn snow_float(base: u32, f: u32) -> f32 {
    return palettes[base + AVATAR_SNOW + f / 16u][(f % 16u) / 4u][f % 4u];
}

// The region of palette entry `j` (0: none).
fn snow_region(base: u32, j: u32) -> u32 {
    let packed = u32(snow_float(base, 32u + j / 4u));
    return (packed >> (5u * (j % 4u))) & 31u;
}

// The snow on the sides of a region's frame facing `n` (skeleton space),
// blended by the square of each axis's share (an ambient cube): a point
// between the top and the front takes some of both.
fn snow_on_joint(base: u32, j: u32, n_skel: vec3<f32>) -> f32 {
    let r = snow_region(base, j);
    if (r == 0u || r >= AVATAR_SNOW_REGIONS) { return 0.0; }
    let lead = (u32(snow_float(base, 16u + r / 2u)) >> (8u * (r % 2u))) & 255u;
    let f = palettes[base + lead];
    // (a joint not posed yet, all zero, would give no frame: none)
    if (min(min(dot(f[0].xyz, f[0].xyz), dot(f[1].xyz, f[1].xyz)), dot(f[2].xyz, f[2].xyz)) < 1e-12) { return 0.0; }
    let axes = mat3x3<f32>(normalize(f[0].xyz), normalize(f[1].xyz), normalize(f[2].xyz));
    let n = transpose(axes) * n_skel;
    let o = 96u + r * 6u;
    let x = select(snow_float(base, o + 1u), snow_float(base, o), n.x >= 0.0);
    let y = select(snow_float(base, o + 3u), snow_float(base, o + 2u), n.y >= 0.0);
    let z = select(snow_float(base, o + 5u), snow_float(base, o + 4u), n.z >= 0.0);
    let n2 = n * n;
    return (n2.x * x + n2.y * y + n2.z * z) / max(n2.x + n2.y + n2.z, 1e-6);
}

// The snow block of the skeleton a record belongs to, and whether the
// viewer marked it with some snow on the avatar.
fn avatar_snow_base(rec: DrawRecord) -> u32 {
    if ((rec.flags.x & FLAG_SKINNED) != 0u) { return rec.flags.y; }
    return rec.flags.y - rec.flags.y % PALETTE_STRIDE;
}

fn avatar_snowed(rec: DrawRecord) -> bool {
    if ((rec.flags.x & (FLAG_SKINNED | FLAG_ANCHORED)) == 0u) { return false; }
    let head = palettes[avatar_snow_base(rec) + AVATAR_SNOW];
    return head[3][3] == AVATAR_SNOW_MARK && head[0][3] > 0.0;
}

// Where a vertex is on the body, for the snow's patches and crystals: its
// place in the frames of the joints it is skinned to at rest (the inverse
// binds), weighted as its skinning; a worn prim's, relative to its point.
// It moves with the body, and two meshes meeting at a seam (a top over a
// body, its sleeve) agree there, where their UVs (the patches' place
// before) are cut and laid out each their own way: a hard line across a
// shoulder.
fn avatar_snow_at(rec: DrawRecord, in: VsIn, pos: vec4<f32>) -> vec3<f32> {
    if ((rec.flags.x & FLAG_SKINNED) == 0u) {
        return (rec.model * pos).xyz;
    }
    var at = vec3<f32>(0.0);
    var weight = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let w = in.weights[k];
        if (w > 0.0) {
            at += w * (skin_binds[rec.flags.z + in.joints[k]].inverse_bind * pos).xyz;
            weight += w;
        }
    }
    return at / max(weight, 1e-4);
}

// How much snow lies on a vertex of an avatar (world normal `world_n`): a
// rigged mesh's through the joints it is skinned to, weighted as its
// skinning, a worn prim's through its attachment point; none for the rest
// or a block the viewer did not mark (the identity a palette starts with
// read as snow turned a car white).
fn avatar_snow(rec: DrawRecord, in: VsIn, world_n: vec3<f32>) -> f32 {
    let skinned = (rec.flags.x & FLAG_SKINNED) != 0u;
    var base = rec.flags.y;
    if (!skinned) {
        if ((rec.flags.x & FLAG_ANCHORED) == 0u) { return 0.0; }
        base = rec.flags.y - rec.flags.y % PALETTE_STRIDE;
    }
    let head = palettes[base + AVATAR_SNOW];
    if (head[3][3] != AVATAR_SNOW_MARK || head[0][3] <= 0.0) { return 0.0; }
    if (dot(world_n, world_n) < 1e-12) { return 0.0; }
    let root = mat3x3<f32>(head[0].xyz, head[1].xyz, head[2].xyz);
    let n_skel = transpose(root) * normalize(world_n);
    if (!skinned) {
        return clamp(snow_on_joint(base, rec.flags.y % PALETTE_STRIDE, n_skel), 0.0, 1.0);
    }
    var sum = 0.0;
    var weight = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let w = in.weights[k];
        if (w > 0.0) {
            sum += w * snow_on_joint(base, source_joint(skin_binds[rec.flags.z + in.joints[k]].joint), n_skel);
            weight += w;
        }
    }
    return clamp(sum / max(weight, 1e-4), 0.0, 1.0);
}

// The glints of the snow on an avatar at this pixel (avatar_snow_on): sun
// light the lighting adds times the sun's shadow (fs_main), so that none
// sparkles in the shade.
var<private> snow_glint: vec3<f32> = vec3<f32>(0.0);

fn snow_hash(p: vec3<i32>) -> u32 {
    var h = (bitcast<u32>(p.x) * 73856093u) ^ (bitcast<u32>(p.y) * 19349663u) ^ (bitcast<u32>(p.z) * 83492791u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    return h ^ (h >> 16u);
}

fn snow_rand(h: u32) -> f32 {
    return f32(h & 0xffffffu) / 16777215.0;
}

// Smooth value noise in 3D: its gradient (xyz) and value (w, 0..1).
fn snow_noise3(p: vec3<f32>) -> vec4<f32> {
    let i = vec3<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let du = 6.0 * f * (1.0 - f);
    let a = snow_rand(snow_hash(i));
    let b = snow_rand(snow_hash(i + vec3<i32>(1, 0, 0)));
    let c = snow_rand(snow_hash(i + vec3<i32>(0, 1, 0)));
    let d = snow_rand(snow_hash(i + vec3<i32>(1, 1, 0)));
    let e = snow_rand(snow_hash(i + vec3<i32>(0, 0, 1)));
    let g = snow_rand(snow_hash(i + vec3<i32>(1, 0, 1)));
    let h = snow_rand(snow_hash(i + vec3<i32>(0, 1, 1)));
    let o = snow_rand(snow_hash(i + vec3<i32>(1, 1, 1)));
    let k1 = b - a;
    let k2 = c - a;
    let k3 = e - a;
    let k4 = a - b - c + d;
    let k5 = a - c - e + h;
    let k6 = a - b - e + g;
    let k7 = -a + b + c - d + e - g - h + o;
    let v = a + k1 * u.x + k2 * u.y + k3 * u.z + k4 * u.x * u.y + k5 * u.y * u.z + k6 * u.z * u.x + k7 * u.x * u.y * u.z;
    let grad = du * vec3<f32>(
        k1 + k4 * u.y + k6 * u.z + k7 * u.y * u.z,
        k2 + k5 * u.z + k4 * u.x + k7 * u.z * u.x,
        k3 + k6 * u.x + k5 * u.y + k7 * u.x * u.y);
    return vec4<f32>(grad, v);
}

// The screen derivatives the snow's relief needs, taken where every pixel
// of the quad runs them (eval_material, before the snow's branches).
struct SnowDerivs {
    at_x: vec3<f32>,
    at_y: vec3<f32>,
    pos_x: vec3<f32>,
    pos_y: vec3<f32>,
};

// Snow on an avatar's material: as much as its body part's side holds
// (avatar_snow: it gathered there facing the sky, melts or slides off as
// it turns away), in patches laid out on the body (avatar_snow_at: they
// stay put as it moves, and run on across a seam), the more of it the more
// snow. Fresh powder as the ground's (env.wgsl snow_cover_lit): about 0.92
// white, a breath of blue, soft lumps, a soft sheen, and tiny ice facets
// that glint toward the sun, each its own way, so they come and go as the
// view or the body moves; far off, a soft shimmer rather than a flicker.
fn avatar_snow_on(m_in: Material, in: VsOut, front: bool, d: SnowDerivs) -> Material {
    var m = m_in;
    snow_glint = vec3<f32>(0.0);
    // (none on a two-sided face's back: the inside of a hood, under a brim
    // or a skirt; its snow is the outside's, judged by the front's facing)
    if (in.snow <= 0.001 || hud_pass || !front) { return m; }
    let p = in.snow_at;
    // where it lies: broad, gentle patches (about 20 cm; the
    // stronger and smaller ones drew blotches), whole where there is
    // enough of it...
    let patches = 0.5 + (snow_noise3(p * 5.0).w * 0.7 + snow_noise3(p * 13.0 + vec3<f32>(3.1, 7.7, 1.3)).w * 0.3 - 0.5) * 0.6;
    let level = in.snow * 1.25 - patches * 0.8;
    let core = smoothstep(0.0, 0.3, level);
    // ...and thinning out past their edge into a dusting of grains (about
    // 2 cm), the fewer the farther out; where a pixel spans grains, an even
    // thin veil instead (they would shimmer)
    let reach = clamp((level + 0.25) / 0.4, 0.0, 1.0);
    let grain = snow_noise3(p * 45.0 + vec3<f32>(11.0, 5.0, 2.0)).w;
    let fine = 1.0 - smoothstep(0.5, 1.5, length(rez_fw) * 45.0);
    let dust = mix(reach * 0.45, smoothstep(grain - 0.06, grain + 0.06, reach * 0.85) * 0.85, fine);
    // the snow's tint (white by default, Aurora Weather's coloured snow),
    // thinner as its opacity falls
    let tint = snow_tint();
    let cover = max(core, dust) * min(tint.a, 1.0);
    if (cover <= 0.0) { return m; }
    // soft lumps about 6 cm across, under a millimetre high: fresh powder
    // lies smooth (a surface gradient over the face's own facing:
    // Mikkelsen's bump mapping by the screen derivatives). Over the face's
    // smooth facing, not its normal map: the snow buries the cloth's folds
    // and the skin's pores (kept, they drew it wrinkled). None on hair or
    // anything cut out by its alpha: over its many layers of cards the
    // lumps drew a knit, popcorn
    let lump = snow_noise3(p * 18.0);
    let cards = (records[in.record].flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) != 0u;
    let slope = lump.xyz * 18.0 * 0.0007 * select(core, 0.0, cards);
    var sn = m.geo_n;
    let r1 = cross(d.pos_y, sn);
    let r2 = cross(sn, d.pos_x);
    let det = dot(d.pos_x, r1);
    if (abs(det) > 1e-14) {
        let grad = sign(det) * (dot(slope, d.at_x) * r1 + dot(slope, d.at_y) * r2);
        sn = normalize(abs(det) * sn - grad);
    }
    let white = vec3<f32>(0.92, 0.94, 0.97) * (0.985 + 0.015 * lump.w) * tint.rgb;
    m.color = vec4<f32>(mix(m.color.rgb, white, cover), m.color.a);
    m.n = normalize(mix(m.n, sn, cover));
    m.roughness = mix(m.roughness, 0.7, cover);
    m.own_roughness = mix(m.own_roughness, 0.7, cover);
    m.metallic *= 1.0 - cover;
    // (a soft, broad sheen for a legacy face, as the roughness gives a PBR one)
    m.legacy_spec = mix(m.legacy_spec, vec4<f32>(0.04, 0.04, 0.045, 0.35), cover);
    m.legacy_env *= 1.0 - cover;
    m.unlit *= 1.0 - cover;
    m.emissive *= 1.0 - cover;
    // and the wet look's local highlights, which shade_material adds later
    wet_lobes.sheen *= 1.0 - cover;
    wet_lobes.bead *= 1.0 - cover;
    wet_lobes.meniscus *= 1.0 - cover;
    // the glints: a point somewhere in a cell of 1.7 cm, in about one cell
    // of five up close (the face cuts the cells: fewer meet a point than on
    // the flat ground), no smaller than a pixel and as much light whatever
    // its size; a facet turned its own way, lit over a narrow angle
    let l = normalize(frame.sun_dir.xyz);
    if (frame.sun_dir.w > 0.0 && dot(sn, l) > 0.0) {
        let cells = p * 60.0;
        let h = snow_hash(vec3<i32>(floor(cells)) + vec3<i32>(17, 31, 47));
        let pixel = length(rez_fw) * 60.0;
        let sharp = 1.0 - smoothstep(0.3, 1.5, pixel);
        if (snow_rand(h) >= mix(0.97, 0.8, sharp)) {
            let spot = vec3<f32>(snow_rand(h ^ 0x9e3779b9u), snow_rand(h ^ 0x7f4a7c15u), snow_rand(h ^ 0x2545f491u)) * 0.6 + vec3<f32>(0.2);
            let radius = max(0.18, pixel * 0.7);
            let point = (1.0 - smoothstep(radius * 0.5, radius, length(fract(cells) - spot))) * min(0.0324 / (radius * radius), 1.0);
            let tilt = vec3<f32>(snow_rand(snow_hash(vec3<i32>(i32(h & 0xffffu), 5, 0))), snow_rand(snow_hash(vec3<i32>(i32(h >> 16u), 6, 0))), snow_rand(h ^ 0x68e31da4u)) - vec3<f32>(0.5);
            let facet = normalize(sn + tilt * 0.7 * sharp);
            let view = normalize(frame.camera_pos.xyz - in.world_pos);
            let half_v = normalize(l + view);
            let lobe = mix(40.0, 500.0, sharp);
            let bright = mix(1.5, 4.0, sharp);
            snow_glint = frame.sky_obj_light.rgb * frame.sun_dir.w * point * pow(max(dot(facet, half_v), 0.0), lobe) * bright * cover * tint.rgb;
        }
    }
    return m;
}

// Keep the derivatives in their original place, before a layer can
// discard a texel. The lighting only needs the result if screen_ao
// will actually use it.
var<private> diffuse_dx: vec3<f32>;
var<private> diffuse_dy: vec3<f32>;
var<private> pending_ao: bool = false;

fn diffuse_ao_gradients(p: vec3<f32>) {
    if (SCREEN_PATH && frame_misc().x >= 0.5 && frame_misc().x <= 1.5 && !in_reflection_pass()) {
        diffuse_dx = dpdx(p);
        diffuse_dy = dpdy(p);
        pending_ao = true;
    }
}

fn diffuse_shadow_surface(clip: vec4<f32>, p: vec3<f32>, normal: vec3<f32>, n: vec3<f32>, covered: bool) {
    // When the direct sun is behind the surface, shade_material omits
    // the shadow lookup. The water, studio lights and debug views can
    // still ask for its plane, independently of the direct sunlight.
    let auxiliary = (DEBUG_PATH && covered) || (SOFTBOX_PATH && covered) || (WATER_FX_PATH && covered);
    let away = is_classic_sky() && light_skip() && dot(n, frame.sun_dir.xyz) <= 0.0;
    set_shadow_surface_for(clip, p, normal, auxiliary || (covered && !away));
}

// Leave the diffuse texel in sRGB until shade_material. Rejected
// fragments need neither colour conversion nor lighting.
fn diffuse_material(in: VsOut, front: bool) -> Material {
    let rec = records[in.record];
    var m: Material;
    // An untiled glass pane often has only a face tint. Slot zero is
    // the reserved white texel, including its alpha (textures::WHITE).
    m.color = rec.base_color;
    if (rec.tex.x != 0u) {
        let texel = sample_tex(rec.tex.x, in.uv);
        let tinted = texel * rec.base_color;
        m.color = vec4<f32>(select(tinted.rgb, texel.rgb, in.waterline.w < 0.0), tinted.a);
    }
    blend_raw_alpha = m.color.a;
    let n = normalize(in.normal);
    m.n = select(-n, n, front);
    m.geo_n = m.n;
    // Take all derivatives before discard. The other half needs no
    // receiver plane and can bypass its construction.
    let other_half = BLEND_SPLIT != 0u && (BLEND_SPLIT == 1u) != (m.color.a >= 0.5);
    diffuse_shadow_surface(in.clip, in.world_pos, in.normal, m.n, !other_half);
    // The packet excludes clipped faces, rez effects and loading textures.
    diffuse_ao_gradients(in.world_pos);
    m.emissive = rec.emissive.rgb;
    // Under a sky with probe ambiance even a legacy surface takes the
    // metallic-roughness highlights from local lights.
    if (!is_classic_sky()) {
        m.ao = 1.0;
        m.metallic = clamp(rec.params.y, 0.0, 1.0);
        m.roughness = clamp(rec.params.z, 0.03, 1.0);
        m.own_roughness = m.roughness;
        if ((frame_light_mode_z() & SPECULAR_AA) != 0u) {
            m.roughness = specular_aa_roughness(m.roughness, normal_variance(m.n));
        }
    }
    // Split on the unfaded coverage, as in fs_blend. Do this after
    // normal_variance so even texels in the other half give derivatives.
    if (other_half) {
        discard;
    }
    m.color.a *= edge_alpha(in.record);
    return m;
}

fn eval_material(in: VsOut, front: bool) -> Material {
    if (BLEND_DIFFUSE) {
        return diffuse_material(in, front);
    }
    // Each effect returns the material it is given where no palette carries
    // its mark: a scene with one alone is not drawn with the other's code.
    // snow_glint starts at zero for each fragment.
    if (FOLD_AVATAR_NO_WATER && FOLD_AVATAR_NO_SNOW) {
        return eval_material_base(in, front);
    }
    if (FOLD_AVATAR_NO_SNOW) {
        return avatar_wet_on(eval_material_base(in, front), in);
    }
    // (the derivatives first, before the snow's own branches, which could
    // not take them)
    let d = SnowDerivs(dpdx(in.snow_at), dpdy(in.snow_at), dpdx(in.world_pos), dpdy(in.world_pos));
    if (FOLD_AVATAR_NO_WATER) {
        return avatar_snow_on(eval_material_base(in, front), in, front, d);
    }
    return avatar_snow_on(avatar_wet_on(eval_material_base(in, front), in), in, front, d);
}

// Fragment override for dry Exact and sorted colour draws. Zero keeps all
// record tests. FLAG_PBR (legacy.w >= 0) and FLAG_LEGACY_MAT are exclusive,
// blended, without terrain, portals, emissive masks or rez effects.
// Keep the original vertex shader, map transforms, TBN and coverage.
override BLEND_CLASS: u32 = 0u;

fn blend_class() -> u32 {
    // Wet Split must still fold as generic even before the backend
    // supplies the default value of the override.
    return select(0u, BLEND_CLASS, FOLD_AVATAR_NO_WATER && FOLD_AVATAR_NO_SNOW);
}

// The roughness a face's traced reflection is chosen by, widened by the grain
// of its normal map (`eval_material_base` says why). `across`, `down`: the
// map's coordinates from a pixel to the next.
fn grain_roughness(rec: DrawRecord, roughness: f32, uv: vec2<f32>, across: vec2<f32>, down: vec2<f32>) -> f32 {
    let map_size = tex_size(rec.tex.y);
    let texels = max(length(across * map_size), length(down * map_size));
    let share = smoothstep(GRAIN_TEXELS_FROM, GRAIN_TEXELS_ALL, texels);
    let still = uv + across * frame_jitter().x + down * frame_jitter().y;
    let wide = sample_tex_level(rec.tex.y, still, log2(max(texels, GRAIN_TEXELS_FROM)) + GRAIN_LOD).xyz * 2.0 - 1.0;
    let grain = toksvig_variance(length(wide)) * share;
    return max(roughness, min(specular_aa_roughness(roughness, grain), GRAIN_ROUGH_MAX));
}

fn eval_material_base(in: VsOut, front: bool) -> Material {
    set_shadow_surface(in.clip, in.world_pos, in.normal);
    let kind = blend_class();
    if (kind == 0u) {
        portal_clip(records[in.record], in.world_pos);
        rez_fw = fwidth(in.world_pos);
    }
    let rec = records[in.record];
    var m: Material;
    var base_s = vec4<f32>(1.0);
    if (kind == 0u || rec.tex.x != 0u) {
        base_s = sample_tex(rec.tex.x, in.uv);
    }
    blend_raw_alpha = base_s.a * rec.base_color.a;
    // each map with its own transform (legacy and PBR materials). A map the
    // face does not have is the one texel of its reserved texture
    // (textures.rs: WHITE 0, and FLAT_NORMAL 1, which nothing below uses
    // then), known without reading it (`read_skip`). The slots are the
    // draw's: the four fragments that share their derivatives take the same
    // branches, here and around `perturb_normal`.
    // A glTF face with just its base colour keeps the UV, tint and
    // coverage rules of glTF, even when the light is diffuse only.
    let lean = read_skip() || ((rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w < 0.0);
    var nrm_s = vec4<f32>(128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0);
    var mr_s = vec4<f32>(1.0);
    var em_s = vec4<f32>(1.0);
    if (!lean || rec.tex.y != 1u) {
        nrm_s = sample_tex(rec.tex.y, in.uv_n);
    }
    if (!lean || rec.tex.z != 0u) {
        mr_s = sample_tex(rec.tex.z, in.uv_s);
    }
    if (!lean || rec.tex.w != 0u) {
        em_s = sample_tex(rec.tex.w, in.uv_e);
    }
    var n = normalize(in.normal);
    if (!front) {
        n = -n;
    }
    let pbr = select((rec.flags.x & FLAG_PBR) != 0u, kind == FLAG_PBR, kind != 0u);
    let legacy = select((rec.flags.x & FLAG_LEGACY_MAT) != 0u, kind == FLAG_LEGACY_MAT, kind != 0u);
    if (kind != 0u) {
        // Exact dry classes need only alpha until after the list's depth
        // cut. Keep the unconverted texel for shade_material. Sample every
        // real map here with its own UV and the original implicit gradients.
        m.color = vec4<f32>(base_s.rgb, base_s.a * rec.base_color.a);
    } else if (pbr) {
        m.color = vec4<f32>(srgb_to_linear(base_s.rgb), base_s.a) * rec.base_color;
    } else {
        // SL multiplies texture and face color in sRGB, then linearizes
        m.color = vec4<f32>(srgb_to_linear(base_s.rgb * rec.base_color.rgb), base_s.a * rec.base_color.a);
    }
    m.geo_n = n;
    m.n = n;
    if (!lean || rec.tex.y != 1u) {
        let mapped = perturb_normal(n, in.world_pos, in.uv_t, in.tangent, in.tangent_sign, front, nrm_s.xyz);
        if (rec.tex.y != 1u) {
            m.n = mapped;
        }
    }
    // Only the dry path keeps these exact normals until shade_material.
    // Keep the gradients here, where all four fragments still have them.
    if (FOLD_AVATAR_NO_WATER && FOLD_AVATAR_NO_SNOW) {
        diffuse_ao_gradients(in.world_pos);
    } else {
        m.occlusion = normal_map_occlusion(n, m.n, in.world_pos, 1.0 / in.clip.w);
    }
    // glTF: G = roughness, B = metallic
    m.metallic = clamp(rec.params.y * mr_s.b, 0.0, 1.0);
    m.roughness = clamp(rec.params.z * mr_s.g, 0.03, 1.0);
    // a PBR face without a metallic-roughness map reads the white texture:
    // no occlusion. AURORA_PBR_OCCLUSION=0 (sky_ll.z = 0) leaves it out.
    m.ao = select(1.0, mr_s.r, pbr && frame_sky_ll().z > 0.5);
    // TE glow is not emissive: it only feeds the glow pass (fs_glow)
    m.emissive = rec.emissive.rgb;
    if (kind == 0u || rec.tex.w != 0u) {
        m.emissive *= srgb_to_linear(em_s.rgb);
    }
    if (kind == 0u && deferred_emissive_off() && !hud_pass && (rec.flags.x & (FLAG_PBR | FLAG_ALPHA_BLEND)) == FLAG_PBR) {
        m.emissive = vec3<f32>(0.0);
    }
    m.legacy_spec = vec4<f32>(0.0);
    m.legacy_env = 0.0;
    if (legacy) {
        // LLMaterial as materialF.glsl: specular = specular map x specular
        // color, glossiness = exponent x normal map alpha, environment =
        // intensity x specular map alpha; lit with Blinn-Phong (legacy_light)
        // on a diffuse base
        let gloss = rec.legacy.z * select(nrm_s.a, 1.0, rec.tex.y == 1u);
        if (kind == FLAG_LEGACY_MAT) {
            // The possible glare test uses gloss and environment only.
            m.legacy_spec = vec4<f32>(mr_s.rgb, gloss);
        } else {
            m.legacy_spec = vec4<f32>(srgb_to_linear(mr_s.rgb) * rec.spec_color.rgb, gloss);
        }
        m.legacy_env = rec.legacy.w * mr_s.a;
        m.metallic = 0.0;
        m.roughness = 1.0;
    }
    // geometric specular anti-aliasing (specular_aa_roughness): the normal's
    // variance read here, where the derivatives are still allowed
    // Only the exponent of the whole draw can rule out gloss here.
    // Individual normal-map alphas may vary within a derivative group.
    var n_var = 0.0;
    if (kind != FLAG_LEGACY_MAT || rec.legacy.z != 0.0) {
        n_var = normal_variance(m.n) + toksvig_variance(select(length(nrm_s.xyz * 2.0 - 1.0), 1.0, rec.tex.y == 1u));
    }
    // The traced reflections' roughness. A normal map whose texels are no
    // larger than a pixel (a glitter finish, a pebbled leather, a fine
    // weave, seen from a few metres) gives each pixel a normal of its own:
    // one mirror ray a pixel then shows a lamp in the few pixels whose ray
    // meets it and the dark room in their neighbours, bright dots that
    // change with every move of the eye (a polished frame in a dark room
    // with light strips, under any anti-aliasing). Such a relief is a
    // roughness the pixel cannot resolve: the variance of the map's normals
    // within the pixel widens the roughness the reflections read, as it
    // widens the highlights', and the pixel takes the glossy rays, which
    // show it the room blurred (no further: `GRAIN_ROUGH_MAX`). Neither the
    // face's own turn (a polished rim keeps its mirror ray, #5745) nor a
    // relief drawn over several pixels (`GRAIN_TEXELS_FROM`: the far slope
    // of a bump mirrors a whole image, AURORA_DEMO_GLOSSY_BUMPS) does.
    // Whatever the specular anti-aliasing's setting: this chooses the
    // reflection a pixel can show, not the width of a highlight.
    //
    // The variance is read from the map itself: the shortening of its
    // normals (`toksvig_variance`) a level above the one whose texels are a
    // pixel wide (`GRAIN_LOD`), at the point the pixel's centre shows
    // without the anti-aliasing's jitter (`frame_jitter`). A still view then
    // gives a pixel the same roughness at every frame. Measured between the
    // frame's samples (the turn of the mapped normal from a pixel to the
    // next), it followed the jitter: a pebble's flat top a pixel or two wide
    // read as a mirror on the one frame in nine whose samples all fell on
    // it, and as rough on the others, a flash at the jitter's pace that no
    // history of the mirror rays could hold (the pixel had none on the
    // other frames). The face's own turn has no part in it: the map knows
    // nothing of the face. A grain tilted under some 10° shortens its
    // normals less than an 8-bit map's rounding does (`toksvig_variance`'s
    // floor): it keeps its mirror rays, and their memory steadies it
    // (rt_reflect.wgsl `mirror_kept`).
    //
    // (a face without a normal map, a legacy material, and every pixel
    // while the reflections are not traced: nothing read, the roughness
    // kept to the bit. The slots and the mode are the draw's and the
    // frame's: the four fragments that share their derivatives take the
    // same branch.)
    m.own_roughness = m.roughness;
    if (rec.tex.y != 1u && (rec.flags.x & FLAG_LEGACY_MAT) == 0u && traced_mode(TRACED_REFLECTIONS) && (frame_light_mode_w() & GRAIN_OWN_OFF) == 0u) {
        m.own_roughness = grain_roughness(rec, m.roughness, in.uv_n, dpdx(in.uv_n), dpdy(in.uv_n));
    }
    if ((frame_light_mode_z() & SPECULAR_AA) != 0u) {
        if (legacy) {
            if (m.legacy_spec.a > 0.0) {
                m.legacy_spec.a = specular_aa_gloss(m.legacy_spec.a, n_var);
            }
        } else {
            m.roughness = specular_aa_roughness(m.roughness, n_var);
        }
    }
    m.unlit = 0.0;
    if (kind == 0u && (rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) {
        // "emissive mask": the texture alpha says how much of the face
        // shows its own color instead of the lit one (materialF.glsl
        // getEmissive, mixed in softenLightF.glsl), not an added light
        m.unlit = base_s.a;
        m.color.a = rec.base_color.a;
    }
    m.color.a *= edge_alpha(in.record);
    return m;
}

// LLPipeline::createLUTBuffers "lightFunc": normalized Blinn-Phong.
fn ll_light_func(nh: f32, gloss: f32) -> f32 {
    let e = gloss * gloss * 368.0;
    let norm = ((e + 2.0) * (e + 4.0)) / (8.0 * PI * (pow(2.0, -e / 2.0) + e));
    return pow(max(nh, 0.0), e) * norm;
}

// Specular of one light for legacy materials (materialF.glsl).
fn ll_spec(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, gloss: f32) -> f32 {
    let nl = dot(n, l);
    let h = normalize(l + v);
    let nh = dot(n, h);
    if (nl <= 0.0 || nh <= 0.0) {
        return 0.0;
    }
    let nv = max(dot(n, v), 1e-4);
    let vh = max(dot(v, h), 1e-4);
    let lit = min(nl * 6.0, 1.0);
    let fres = pow(1.0 - vh, 5.0) * 0.4 + 0.5;
    let gtdenom = 2.0 * nh;
    let gt = max(0.0, min(gtdenom * nv / vh, gtdenom * nl / vh));
    return legacy_finite(lit * fres * ll_light_func(nh, gloss) * gt / (nh * nl));
}

// AURORA_LEGACY_NAN=off|check (frame.light_mode.z): `off` lets a legacy
// highlight or environment term that is not a number through, as before
// (0.9.8); `check` paints magenta where one was caught.
const LEGACY_NAN_OFF: u32 = 0x200000u;
const LEGACY_NAN_CHECK: u32 = 0x400000u;
// Whether this fragment caught one (the `check` mode). Reset by
// shade_material.
var<private> legacy_nan: bool = false;

fn not_finite(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7f800000u) == 0x7f800000u;
}

// A legacy lighting term (a highlight, an environment sample) that is not a
// finite number gives none. The highlight's divisions and powers can give
// a NaN at grazing angles, and the min, max and clamp that follow are left
// to the card: NVIDIA returns the other operand (no highlight), AMD keeps
// the NaN, which `finite_hdr` turns black: black eyebrows, beards and eye
// layers on mesh heads in 0.9.8, after #3389 had only taken its alpha
// away. Tested on the bits, as legacy_glare_alpha: a driver may fold
// `x != x` to false.
fn legacy_finite(x: f32) -> f32 {
    if ((frame_light_mode_z() & LEGACY_NAN_OFF) != 0u) {
        return x;
    }
    let bad = not_finite(x);
    legacy_nan = legacy_nan || bad;
    return select(x, 0.0, bad);
}

fn legacy_finite3(c: vec3<f32>) -> vec3<f32> {
    if ((frame_light_mode_z() & LEGACY_NAN_OFF) != 0u) {
        return c;
    }
    let bad = not_finite(c.x) || not_finite(c.y) || not_finite(c.z);
    legacy_nan = legacy_nan || bad;
    return select(c, vec3<f32>(0.0), bad);
}

// The "glare" of a blended legacy material (class3/deferred/materialF.glsl,
// DIFFUSE_ALPHA_MODE_BLEND): the brightness of its sharp environment
// reflection times the environment intensity, plus its local light
// highlights. The face's alpha is max(texture alpha, glare) (shade_material),
// so a transparent layer with a specular map shows its reflections only:
// the "wet" and "shine" layers worn over mesh bodies (#1420). The sun's
// highlight does not count, as there. Reset by shade_material, written by
// legacy_light and add_light_glare.
var<private> legacy_glare: f32 = 0.0;

// AURORA_LEGACY_GLARE=0 (frame.light_mode.z): no glare, the blended legacy
// faces take their texture alpha and leave early as before #3259, to tell
// a glare fault from another on a card we cannot test (#3259 follow-up:
// squares on blended leaves and streaks in hair on AMD cards).
const LEGACY_GLARE_OFF: u32 = 0x100000u;

fn legacy_glare_on() -> bool {
    return (frame_light_mode_z() & LEGACY_GLARE_OFF) == 0u;
}

// The alpha the glare gives a face of emissive mask `unlit`, as
// materialF.glsl: glare *= 1 - emissive, then min(glare, 1). A glare that
// is not a number (a degenerate normal or environment sample) gives none:
// min and clamp of a NaN are left to the card, and one card's 1 drew
// whole quads of empty texels. Tested on the bits: a driver may fold
// `g != g` to false.
fn legacy_glare_alpha(unlit: f32) -> f32 {
    let g = legacy_glare * (1.0 - clamp(unlit, 0.0, 1.0));
    return select(clamp(g, 0.0, 1.0), 0.0, not_finite(g) || !legacy_glare_on());
}

// Legacy material lighting applied to the sun + sky result `col`, as
// softenLightF.glsl: sun highlight, applyGlossEnv and applyLegacyEnv. The
// local light highlights are separate (legacy_local, legacy_local_spec), as
// LL adds them in another pass (multiPointLightF).
fn legacy_light(col_in: vec3<f32>, base: vec3<f32>, unlit: f32, spec: vec4<f32>, env: f32, n: vec3<f32>, v: vec3<f32>,
                world_pos: vec3<f32>, frag: vec2<f32>, shadow: f32, sun_lin: vec3<f32>, sky_scale: f32) -> vec3<f32> {
    var col = col_in;
    if (spec.a <= 0.0 && env <= 0.0) {
        return mix(col, base, unlit);
    }
    let r = reflect(-v, n);
    // The glossy and sharp lookups can each replace the reflected sky.
    // Keep both validity checks, including when a probe misses.
    var both: ProbePair;
    if (probes_on()) {
        both = sample_probes_pair(
            probe_point(world_pos, n),
            frag,
            ProbeLookup(r, (1.0 - spec.a) * probe_max_lod(), false),
            ProbeLookup(r, 0.0, false),
            env > 0.0,
            true,
            vec3<f32>(0.0),
        );
    }
    let glossy = both.a.w > 0.0;
    let sharp = env > 0.0 && both.b.w > 0.0;
    // The NaN diagnostic also checks the unused sharp lobe when env is zero.
    let check = DEBUG_PATH && (frame_light_mode_z() & LEGACY_NAN_CHECK) != 0u;
    var sky = vec3<f32>(0.0);
    if (!read_skip() || check || !glossy || (env > 0.0 && !sharp)) {
        sky = sky_color(vec3<f32>(r.x, r.y, max(r.z, -0.2))) * sky_scale * (0.35 + 0.65 * shadow) * screen_sky(frag);
    }
    var gloss_sky = select(sky, both.a.rgb * probe_pass_radiance(), glossy);
    var env_sky = select(sky, both.b.rgb * probe_pass_radiance(), sharp);
    // and both take the mirror, the environment as fully glossy
    let gm = mirror_tap(world_pos, r, spec.a);
    gloss_sky = mix(gloss_sky, gm.rgb, gm.a);
    if (env > 0.0) {
        let em = mirror_tap(world_pos, r, 1.0);
        env_sky = mix(env_sky, em.rgb, em.a);
    }
    // sampleReflectionProbesLegacy clamps both: a very bright sky does not
    // wash a shiny face out
    gloss_sky = clamp(legacy_finite3(gloss_sky), vec3<f32>(0.0), vec3<f32>(10.0));
    env_sky = clamp(legacy_finite3(env_sky), vec3<f32>(0.0), vec3<f32>(10.0));
    // with GTAO, the glossy reflection fades in creases as a PBR one
    // (specular_occlusion; its roughness from the glossiness, as the probe
    // level above); the sharp environment is a mirror's lobe, which that
    // occlusion leaves alone
    gloss_sky *= specular_occlusion(frag, r, 1.0 - spec.a, 1.0);
    if (spec.a > 0.0) {
        let l = normalize(frame.sun_dir.xyz);
        col += ll_spec(n, v, l, spec.a) * shadow * sun_lin * spec.rgb;
        // applyGlossEnv: its "fake energy conservation" is not clamped, a
        // face lit above 1 loses light there
        var fresnel = clamp(1.0 - dot(v, n), 0.3, 1.0);
        fresnel = fresnel * fresnel * spec.a;
        let glossenv = gloss_sky * 0.5 * spec.rgb * fresnel * (vec3<f32>(1.0) - col);
        col = max(col + glossenv * 0.5, vec3<f32>(0.0));
    }
    // emissive mask, between the highlights and the environment
    col = mix(col, base, unlit);
    if (env > 0.0) {
        // applyLegacyEnv
        var fresnel = 1.0 - dot(v, n);
        fresnel = min(fresnel * fresnel + env, 1.0);
        col = mix(col, env_sky * env * fresnel * 0.5, env);
        legacy_glare += clamp(max(max(env_sky.r, env_sky.g), env_sky.b), 0.0, 1.0) * env;
    }
    return col;
}

// Whether an empty texel of a blended face may still glare: a legacy
// material with an environment, or a glossy one with a local light or a
// projector over it (the sun's highlight never glares). A glossy hair far
// from any local light keeps leaving before the lighting (fs_blend).
fn legacy_may_glare(rec: DrawRecord, m: Material, world_pos: vec3<f32>, frag: vec2<f32>) -> bool {
    if (blend_class() == FLAG_PBR || (rec.flags.x & FLAG_LEGACY_MAT) == 0u || !legacy_glare_on()) {
        return false;
    }
    if (m.legacy_env > 0.0) {
        return true;
    }
    if (m.legacy_spec.a <= 0.0) {
        return false;
    }
    let lights = light_walk(world_pos, frag);
    return walk_any(lights);
}

// calcPointLightOrSpotLight's glare (materialF.glsl) from the highlight of
// one local light, as written there: the red first, then the brightest.
// `strongest` of it is one lamp's (`strongest_of`): the red is its alone.
fn add_light_glare(sc: vec3<f32>, strongest: f32) {
    legacy_glare = max(legacy_glare, sc.r * strongest) + max(max(sc.r, sc.g), sc.b);
}

// The part of the colour of light `i` that its strongest lamp gives: 1, but for
// a lamp of `light_list` that stands for several (`highlight_most`). Of the
// lamps' glares one after the other, the strongest first, the brightest add up
// and the red counts once.
fn strongest_of(i: i32) -> f32 {
    if (LIGHTS_PATH && lights_listed()) {
        return light_list.strongest[i];
    }
    return 1.0;
}

// The most a highlight of light `i`, of `color`, may add. It is held to 1 for
// each lamp: a lamp of `light_list` that stands for several of its hue at one spot
// (scene/lights.rs `merge`) has their colours added up, over 1, and its highlight
// is held to that. A studio light may be over 1 alone, and is held to 1 like any
// other: those are the first of the list (`light_forward.w`). Without the list
// the limit is a constant, which costs nothing.
fn highlight_most(i: i32, color: vec3<f32>) -> f32 {
    if (LIGHTS_PATH && lights_listed()) {
        let sum = max(color.r, max(color.g, color.b)) / 3.25;
        return select(max(sum, 1.0), 1.0, f32(i) < frame.light_forward.w);
    }
    return 1.0;
}

// Local light highlights of legacy materials (multiPointLightF). Our light
// colors are PBR radiances (diffuse divided by pi): SL's classic light
// colors are those over pi.
// A projector's highlight takes the color of its texture, and a face with
// an environment intensity `env` shows the projector's image (spotLightF).
// Neither is ever below zero: a light that takes light away leaves them.
fn legacy_local_spec(spec: vec4<f32>, env: f32, n: vec3<f32>, v: vec3<f32>, world_pos: vec3<f32>, frag: vec2<f32>) -> vec3<f32> {
    var col = vec3<f32>(0.0);
    if (spec.a <= 0.0 && env <= 0.0) {
        return col;
    }
    var lights = light_walk(world_pos, frag);
    var spots = projector_walk(lights);
    first_lights(&lights);
    if (spec.a > 0.0) {
        let share = local_share(frag);
        for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
            let lt = shared_light(i, share);
            let to_l = lt.pos_radius.xyz - world_pos;
            let dist = length(to_l);
            let radius = lt.pos_radius.w;
            if (dist < radius) {
                lights.at += 1u;
                let atten = ll_light_atten(dist / radius, lt.color_falloff.w);
                let s = ll_spec(n, v, to_l / max(dist, 1e-4), spec.a) * atten;
                let most = highlight_most(i, lt.color_falloff.rgb);
                let sc = clamp(s * lt.color_falloff.rgb / 3.25 * spec.rgb, vec3<f32>(0.0), vec3<f32>(most));
                col += sc;
                add_light_glare(sc, strongest_of(i));
            }
        }
    }
    if (!FOLD_BLEND_POINTS) {
        for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
            let at = projector_at(i, world_pos, n, frag);
            if (at.atten <= 0.0) {
                continue;
            }
            spots.at += beam_counts(spots.at, at.beam);
            if (spec.a > 0.0) {
                let s = ll_spec(n, v, at.l, spec.a) * at.atten;
                let sc = clamp(s * at.color / 3.25 * spec.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
                col += sc;
                add_light_glare(sc, 1.0);
            }
            if (env > 0.0) {
                let place = projector_image_at(i, world_pos, reflect(-v, n));
                if (place.z > 0.0) {
                    let image = projector_specular(frame_projector(i).tex.x, place.xy, (1.0 - spec.a) * 0.6);
                    col += max(frame_light(i).color_falloff.rgb, vec3<f32>(0.0)) / 3.25 * image.rgb * at.shadow * env;
                }
            }
        }
    }
    return col;
}

// For `legacy_local`, the highlight of one local light as `legacy_local_spec`
// works it out, added to `col`, and its glare added to the face's. The light
// is towards `l`, of `color` before `atten` dims it, and adds `most` at most,
// `strongest` of it one lamp's.
fn add_local_highlight(col: ptr<function, vec3<f32>>, spec: vec4<f32>, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, color: vec3<f32>, atten: f32, most: f32, strongest: f32) {
    let s = ll_spec(n, v, l, spec.a) * atten;
    let sc = clamp(s * color / 3.25 * spec.rgb, vec3<f32>(0.0), vec3<f32>(most));
    *col += sc;
    add_light_glare(sc, strongest);
}

// For `legacy_local`, what projector `i` of the frame adds to `col`, `at`
// being what it sends to the point: its highlight and its image, as
// `legacy_local_spec` works them out.
fn add_projector_highlight(col: ptr<function, vec3<f32>>, i: i32, at: LightAt, spec: vec4<f32>, env: f32, n: vec3<f32>, v: vec3<f32>, world_pos: vec3<f32>) {
    if (at.atten <= 0.0) {
        return;
    }
    if (spec.a > 0.0) {
        add_local_highlight(col, spec, n, v, at.l, at.color, at.atten, 1.0, 1.0);
    }
    if (env > 0.0) {
        let place = projector_image_at(i, world_pos, reflect(-v, n));
        if (place.z > 0.0) {
            let image = projector_specular(frame_projector(i).tex.x, place.xy, (1.0 - spec.a) * 0.6);
            *col += max(frame_light(i).color_falloff.rgb, vec3<f32>(0.0)) / 3.25 * image.rgb * at.shadow * env;
        }
    }
}

// The local lights on a legacy face under a classic sky, its colour and its
// highlights: `ll_local_diffuse` and `legacy_local_spec` in one walk, as
// multiPointLightF and spotLightF do both, so that each light is worked out
// once. The same terms are summed in the same order: whoever changes one of
// the three changes the others (light_skip_tests.rs compares them). The two
// walks stay for what else calls them, and for the Mac, which takes them here
// too (lib.rs `one_lamp_walk`).
fn legacy_local(base: vec3<f32>, spec: vec4<f32>, env: f32, n: vec3<f32>, v: vec3<f32>, world_pos: vec3<f32>, frag: vec2<f32>) -> vec3<f32> {
    lamps_taken = vec3<f32>(0.0);
    var local = vec3<f32>(0.0);
    var col = vec3<f32>(0.0);
    var lights = light_walk(world_pos, frag);
    var spots = projector_walk(lights);
    let share = local_share(frag);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = shared_light(i, share);
        let to_l = lt.pos_radius.xyz - world_pos;
        let dist = length(to_l);
        let radius = lt.pos_radius.w;
        if (dist < radius) {
            lights.at += 1u;
            let l = to_l / max(dist, 1e-4);
            let nl = dot(n, l);
            // (behind the face: no colour, and ll_spec gives no highlight)
            if (nl > 0.0) {
                let atten = ll_light_atten(dist / radius, lt.color_falloff.w);
                local += lamp_given(lt.color_falloff.rgb / 3.25 * nl * atten * base);
                if (spec.a > 0.0 && walk_first(lights, i)) {
                    add_local_highlight(&col, spec, n, v, l, lt.color_falloff.rgb, atten, highlight_most(i, lt.color_falloff.rgb), strongest_of(i));
                }
            }
        }
    }
    if (!FOLD_BLEND_POINTS) {
        for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
            let at = projector_at(i, world_pos, n, frag);
            spots.at += beam_counts(spots.at, at.beam);
            local += lamp_given(ll_diffuse_light(at, n, base));
            add_projector_highlight(&col, i, at, spec, env, n, v, world_pos);
        }
    }
    lamps_taken *= ll_local_scale();
    return local * ll_local_scale() + col * ll_local_scale();
}

// The softboxes' shadows on the material `m` (`softbox_prepare`), for all that
// takes their light below: `legacy_local` and `legacy_local_spec` show their
// image in a face with an environment, and the wet look's drops and water line
// have normals of their own (`avatar_wet_local`; its film has that of the face,
// but under snow).
fn material_softboxes(m: Material, world_pos: vec3<f32>, frag: vec2<f32>) {
    let w = wet_lobes;
    let wet = w.bead > 0.0 || w.meniscus > 0.0 || (w.sheen > 0.0 && any(w.sheen_n != m.n));
    let v = normalize(frame.camera_pos.xyz - world_pos);
    let mirrored = select(vec3<f32>(0.0), reflect(-v, m.n), m.legacy_env > 0.0);
    softbox_prepare(world_pos, m.n, frag, mirrored, wet);
}

// Whether a softbox's shadow changes the light of a face. No lamp lights a
// `fullbright` one. Under a classic sky the lamps' light is multiplied by the
// face's colour, zero for a `black` one (`shade_material`); under any other, their
// highlights do not take that colour (`shade_pbr`). The wet look's highlights are
// over all of these faces.
fn softbox_counts(black: bool, fullbright: bool) -> bool {
    return wet_lit() || !(fullbright || (black && is_classic_sky()));
}

struct Shaded {
    color: vec4<f32>,
    n: vec3<f32>,
    roughness: f32,
    metallic: f32,
};

// The rez effect (the viewer's scene/rez.rs, `DrawRecord::rez`): an
// object still loading is a glowing grid, then a line rising from its
// bottom reveals it; leaving, the line comes down (a derez) and leaves the
// grid behind. Its colors run along the brand gradient of the theme
// (`frame.rez_gradient`: the leading edge, the middle, the trail); x of
// the first entry's w picks the look (`REZ_STYLE_*`). World-space lines a
// pixel wide, anti-aliased with the derivatives `rez_fw` keeps.
const REZ_HOLOGRAM: u32 = 1u;
const REZ_SWEEP: u32 = 2u;
const REZ_DEREZ: u32 = 3u;
const REZ_FADE: u32 = 4u;
const REZ_GLINT: u32 = 5u;
// the grid's lines trace in over this long (s); a derez's line comes down
// in this part of its time, its grid fades out in the rest
const REZ_INTRO: f32 = 0.2;
const REZ_DEREZ_LINE: f32 = 0.5;
// grid and scanlines; scanlines only; a fine wireframe
const REZ_STYLE_GRID: u32 = 1u;
const REZ_STYLE_SCAN: u32 = 2u;
const REZ_STYLE_WIRE: u32 = 3u;

// fwidth(world position) of the fragment, taken where the control flow is
// still uniform (`eval_material`, `fs_glow`): `shade_material` may run
// after a discard.
var<private> rez_fw: vec3<f32> = vec3<f32>(0.0);

// The brand gradient at `t` (0 the leading edge, 1 the trail), linear.
fn rez_gradient(t: f32) -> vec3<f32> {
    let u = clamp(t, 0.0, 1.0) * 2.0;
    let a = frame.rez_gradient[0].rgb;
    let b = frame.rez_gradient[1].rgb;
    let c = frame.rez_gradient[2].rgb;
    return select(mix(b, c, u - 1.0), mix(a, b, u), u < 1.0);
}

fn rez_hash(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453);
}

// 1 on the lines of a grid `step` metres apart, a pixel wide, none along
// the axis a face is square to (it would light the whole face); faded out
// where the lines get closer than a few pixels.
fn rez_lines(p: vec3<f32>, n: vec3<f32>, step: f32) -> f32 {
    let fw = max(rez_fw / step, vec3<f32>(1e-5));
    let q = abs(fract(p / step - 0.5) - 0.5);
    let l = vec3<f32>(1.0) - smoothstep(fw * 0.5, fw * 1.5, q);
    let along = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.75), vec3<f32>(0.95), abs(n));
    let dense = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.12), vec3<f32>(0.35), fw);
    let w = l * along * dense;
    return max(w.x, max(w.y, w.z));
}

// Horizontal scanlines `step` apart, a pixel wide.
fn rez_scan(z: f32, step: f32) -> f32 {
    let fw = max(rez_fw.z / step, 1e-5);
    let q = abs(fract(z / step - 0.5) - 0.5);
    return (1.0 - smoothstep(fw * 0.5, fw * 1.5, q)) * (1.0 - smoothstep(0.12, 0.35, fw));
}

// The look of what is still to come: a dark tint of the surface, lines in
// the gradient (`g`: where on it), a glowing rim, a soft band of light
// climbing it and a faint shimmer of its cells.
fn rez_hologram(col: vec3<f32>, in: VsOut, n: vec3<f32>, g: f32, h: f32, t: f32, style: u32) -> vec3<f32> {
    let tint = rez_gradient(g);
    let v = normalize(frame.camera_pos.xyz - in.world_pos);
    let rim = pow(1.0 - abs(dot(n, v)), 3.0);
    var lines: f32;
    if (style == REZ_STYLE_SCAN) {
        lines = rez_scan(in.world_pos.z, 0.05);
    } else if (style == REZ_STYLE_WIRE) {
        lines = max(rez_lines(in.world_pos, n, 0.125), 0.35 * rez_lines(in.world_pos, n, 0.03125));
    } else {
        lines = max(rez_lines(in.world_pos, n, 0.25), 0.4 * rez_scan(in.world_pos.z, 0.0625));
    }
    let cell = floor(in.world_pos / 0.25);
    let shimmer = 0.8 + 0.2 * sin(t * 5.0 + rez_hash(cell) * 6.2831853);
    let climb = exp(-pow((fract(h - t * 0.45) - 0.5) * 7.0, 2.0));
    let body = col * 0.08 + tint * (0.035 + 0.05 * climb);
    return body + tint * (lines * (1.0 + 1.6 * climb) * shimmer + rim * 0.6);
}

// The effect's progress, 0 to 1, over the time held above the mode's byte
// (ms).
fn rez_progress(rec: DrawRecord, elapsed: f32) -> f32 {
    return clamp(elapsed * 1000.0 / max(f32((rec.rez.y >> 8u) & 0xfffu), 1.0), 0.0, 1.0);
}

// Where the line is (world height) and its half width. A derez brings it
// down in the first part of its time (`REZ_DEREZ_LINE`), then the grid it
// left fades out from the top (`rez_alpha`).
fn rez_line(rec: DrawRecord, elapsed: f32) -> vec2<f32> {
    let bottom = bitcast<f32>(rec.rez.z);
    let height = max(bitcast<f32>(rec.rez.w), 0.05);
    var t = rez_progress(rec, elapsed);
    let derez = (rec.rez.y & 0xffu) == REZ_DEREZ;
    if (derez) {
        t = clamp(t / REZ_DEREZ_LINE, 0.0, 1.0);
    }
    // eased: it starts and lands softly; a derez runs it backwards
    var e = t * t * (3.0 - 2.0 * t);
    if (derez) {
        e = 1.0 - e;
    }
    let band = max(height * 0.02, 0.015);
    return vec2<f32>(bottom - 3.0 * band + e * (height + 6.0 * band), band);
}

// A derez's fading front, in heights from the bottom (above 1: none yet).
fn rez_fade_front(rec: DrawRecord, elapsed: f32) -> f32 {
    let t = clamp((rez_progress(rec, elapsed) - REZ_DEREZ_LINE) / (1.0 - REZ_DEREZ_LINE), 0.0, 1.0);
    return 1.08 - 1.16 * t;
}

// Opacity of a derezzing face (drawn blended while it lasts: rez.rs): the
// grid goes from the top down. 1 for every other face.
fn rez_alpha(rec: DrawRecord, in: VsOut) -> f32 {
    if (BLEND_DIFFUSE || blend_class() != 0u) {
        return 1.0;
    }
    if ((rec.rez.y & 0xffu) != REZ_DEREZ) {
        return 1.0;
    }
    let elapsed = f32(bitcast<i32>(frame.anim_clock.x - rec.rez.x)) * 0.001;
    let bottom = bitcast<f32>(rec.rez.z);
    let height = max(bitcast<f32>(rec.rez.w), 0.05);
    let h = (in.world_pos.z - bottom) / height;
    let front = rez_fade_front(rec, elapsed);
    return 1.0 - smoothstep(front - 0.08, front, h);
}

// Whether a face still shows the grey texel of a texture loading: its
// base texture's slot points at the shared placeholder layer
// (`textures::PLACEHOLDER`, slot 4) until its first texels arrive.
fn rez_still_grey(rec: DrawRecord) -> bool {
    return tex_loc.values[rec.tex.x] == tex_loc.values[4u];
}

// Height of the fragment within its object (0 bottom, 1 top), for the
// gradient: the record's own bounds, or (none given) from its placement,
// the prim's height in its model matrix (a worn or rigged face, placed by
// the GPU, takes the middle).
fn rez_height(rec: DrawRecord, in: VsOut) -> f32 {
    let height = bitcast<f32>(rec.rez.w);
    if (height > 0.0) {
        return clamp((in.world_pos.z - bitcast<f32>(rec.rez.z)) / height, 0.0, 1.0);
    }
    if ((rec.flags.x & (FLAG_ANCHORED | FLAG_SKINNED)) != 0u) {
        return 0.5;
    }
    let half = max(0.5 * length(rec.model[2].xyz), 0.025);
    return clamp((in.world_pos.z - rec.model[3].z + half) / (2.0 * half), 0.0, 1.0);
}

fn rez_apply(rec: DrawRecord, in: VsOut, n: vec3<f32>, col: vec3<f32>) -> vec3<f32> {
    if (BLEND_DIFFUSE) {
        return col;
    }
    var mode = rec.rez.y & 0xffu;
    if (mode == 0u) {
        // with the effect on (frame.rez_gradient[1].w), a face still
        // showing the grey of a texture loading is the grid instead, until
        // its own texture comes (no grey, and no face waits for another)
        if (frame.rez_gradient[1].w < 0.5 || !rez_still_grey(rec)) {
            return col;
        }
        mode = REZ_HOLOGRAM;
    }
    // (a look of its own above the line's length, else the frame's)
    let own_style = rec.rez.y >> 20u;
    let style = select(u32(frame.rez_gradient[0].w), own_style, own_style != 0u);
    // (the grid of a face with no effect of its own runs on the clock, its
    // lines already traced)
    let elapsed = select(f32(frame.anim_clock.x) * 0.001, f32(bitcast<i32>(frame.anim_clock.x - rec.rez.x)) * 0.001, rec.rez.y != 0u);
    let bottom = bitcast<f32>(rec.rez.z);
    let height = max(bitcast<f32>(rec.rez.w), 0.05);
    let h = rez_height(rec, in);
    let level = rez_level(n);
    if (mode == REZ_HOLOGRAM) {
        // the gradient from the bottom up; its lines trace in from the
        // base first, behind a bright edge, over the grid's dark body (the
        // surface itself is still the untextured grey: never shown)
        let holo = rez_hologram(col, in, n, h, h, elapsed, style);
        let body = col * 0.08 + rez_gradient(h) * 0.035;
        let front = elapsed / REZ_INTRO;
        let shown = 1.0 - smoothstep(front - 0.05, front, h);
        let edge = exp(-pow((h - front) / 0.03, 2.0)) * (1.0 - smoothstep(1.0, 1.15, front)) * level;
        return mix(body, holo, shown) + mix(rez_gradient(0.0), vec3<f32>(1.0), 0.5) * edge * 3.0;
    }
    if (mode == REZ_FADE) {
        // loaded with no line for it: the grid gives way to the textures
        let t = rez_progress(rec, elapsed);
        let holo = rez_hologram(col, in, n, h, h, elapsed, style);
        return mix(holo, col, t * t * (3.0 - 2.0 * t));
    }
    let lb = rez_line(rec, elapsed);
    let above = in.world_pos.z - lb.x;
    let band = lb.y;
    if (mode == REZ_GLINT) {
        // an object arriving: the line passes over what is there and
        // hides nothing; a face still loading stays the grid (on the clock,
        // as without the glint), the others show their surface, with a
        // short trail under the line
        var base = col;
        if (frame.rez_gradient[1].w >= 0.5 && rez_still_grey(rec)) {
            base = rez_hologram(col, in, n, h, h, f32(frame.anim_clock.x) * 0.001, style);
        }
        let below = 1.0 - smoothstep(-band * 0.5, band * 0.5, above);
        let trail = rez_gradient(1.0) * exp(min(above, 0.0) / (band * 8.0)) * 0.5 * below;
        let core = exp(-pow(above / (band * 0.45), 2.0)) * level;
        let halo = exp(-pow(above / (band * 1.6), 2.0)) * level;
        return base + trail + mix(rez_gradient(0.0), vec3<f32>(1.0), 0.65) * core * 4.0 + rez_gradient(0.15) * halo * 1.4;
    }
    // above: still the grid, its color running from the edge's to the
    // trail's with the distance to the line, brighter near it
    let ahead = clamp(above / (height * 0.7), 0.0, 1.0);
    let holo = rez_hologram(col, in, n, ahead, h, elapsed, style) + rez_gradient(0.0) * exp(-max(above, 0.0) / (band * 5.0)) * 0.9;
    // below: the surface, with a short trail in the gradient's end
    let trail = rez_gradient(1.0) * exp(min(above, 0.0) / (band * 8.0)) * 0.7;
    let revealed = col + trail;
    var c = mix(revealed, holo, smoothstep(-band * 0.5, band * 0.5, above));
    // the line itself: white at its core, the leading color around it
    // (softer on a level surface, which it crosses all at once)
    let core = exp(-pow(above / (band * 0.45), 2.0)) * level;
    let halo = exp(-pow(above / (band * 1.6), 2.0)) * level;
    c = c + mix(rez_gradient(0.0), vec3<f32>(1.0), 0.65) * core * 5.0 + rez_gradient(0.15) * halo * 1.6;
    if (mode == REZ_DEREZ) {
        // the fading front, in the gradient's deep end
        let hf = (in.world_pos.z - bottom) / height - rez_fade_front(rec, elapsed);
        c = c + rez_gradient(1.0) * exp(-pow(hf / 0.03, 2.0)) * 2.0 * level;
    }
    return c;
}

// How much of the line a surface of normal `n` shows: a level one (a
// floor, a table top) is crossed in one frame and would flash.
fn rez_level(n: vec3<f32>) -> f32 {
    return mix(1.0, 0.2, smoothstep(0.55, 0.95, abs(n.z)));
}

// What the effect adds to the glow pass (fs_glow): the line and, softly,
// the lines of the grid.
fn rez_glow(rec: DrawRecord, in: VsOut) -> f32 {
    if (BLEND_DIFFUSE || blend_class() != 0u) {
        return 0.0;
    }
    let mode = rec.rez.y & 0xffu;
    if (mode == 0u) {
        return 0.0;
    }
    let elapsed = f32(bitcast<i32>(frame.anim_clock.x - rec.rez.x)) * 0.001;
    let n = normalize(in.normal);
    let grid = rez_lines(in.world_pos, n, 0.25) * 0.25;
    if (mode == REZ_HOLOGRAM) {
        return grid * clamp(elapsed / REZ_INTRO, 0.0, 1.0);
    }
    if (mode == REZ_FADE) {
        return 0.0;
    }
    let lb = rez_line(rec, elapsed);
    let above = in.world_pos.z - lb.x;
    let line = exp(-pow(above / (lb.y * 1.2), 2.0)) * rez_level(n);
    if (mode == REZ_GLINT) {
        // (the line only: no grid hidden above it)
        return line * 0.8;
    }
    return max(line * 0.9, select(0.0, grid, above > 0.0));
}

fn shade(in: VsOut, front: bool) -> Shaded {
    return shade_material(in, eval_material(in, front));
}

// What a light below zero leaves of a face: its emissive, and the share `unlit`
// of its colour `base` that its emissive mask shows whatever the light, but for
// what mirrors the environment over it.
fn face_glow(emissive: vec3<f32>, base: vec3<f32>, unlit: f32, env: f32) -> vec3<f32> {
    return emissive + base * clamp(unlit, 0.0, 1.0) * (1.0 - clamp(env, 0.0, 1.0));
}

// Lighting, haze and fog of an evaluated material. Nothing here takes a
// screen-space derivative (explicit levels and comparisons only): a fragment
// may be discarded between `eval_material` and this (fs_blend).
fn shade_material(in: VsOut, m_in: Material) -> Shaded {
    var m = m_in;
    if (BLEND_DIFFUSE) {
        var linear = in.waterline.rgb;
        if (in.waterline.w <= 0.0) {
            linear = srgb_to_linear(m.color.rgb);
            if (in.waterline.w < 0.0) {
                linear *= in.waterline.rgb;
            }
        }
        m.color = vec4<f32>(linear, m.color.a);
    }
    let rec = records[in.record];
    let kind = blend_class();
    if (kind == FLAG_PBR) {
        var base = rec.base_color.rgb;
        if (rec.tex.x != 0u) {
            base = srgb_to_linear(m.color.rgb) * base;
        }
        m.color = vec4<f32>(base, m.color.a);
    } else if (kind == FLAG_LEGACY_MAT) {
        m.color = vec4<f32>(srgb_to_linear(m.color.rgb * rec.base_color.rgb), m.color.a);
        // Keep gloss unmodified even for an environment-only projector.
        var spec = rec.spec_color.rgb;
        if (m.legacy_spec.a > 0.0 && rec.tex.z != 0u) {
            spec = srgb_to_linear(m.legacy_spec.rgb) * spec;
        }
        m.legacy_spec = vec4<f32>(spec, m.legacy_spec.a);
    }
    legacy_glare = 0.0;
    legacy_nan = false;
    surface_occlusion = m.occlusion;
    // A blended face opaque to the eye (fs_depth_occlusion, from an
    // opacity of 0.88) is in the occlusion's depth when BLEND_SCREEN_DEPTH,
    // and in the depth the contact shadows read. It takes the screen-space
    // terms by its opacity from there, whole from 0.95
    // (blend_screen_share): a more transparent one would get what lies
    // behind it, and a step drew a ragged line along the texels of a glass
    // whose opacity crosses that limit.
    // A blended face not yet solid also takes them where it lies on a
    // solid surface (common.wgsl `on_occlusion_surface`): a layer fading
    // out over a skin takes the skin's occlusion and contact shadow.
    // Without that it lit the skin back up, as far as the line where its
    // opacity crosses the limit: a hard edge in every crease. The Legacy
    // Viewer has neither on its alpha pass (alphaF.glsl, materialF.glsl),
    // where a layer lights the skin back up in the same way but evenly: no
    // line.
    screen_share = 1.0;
    contact_share = 1.0;
    contact_glass = 1.0;
    traced_room_share = 1.0;
    screen_gi_weight = 1.0;
    fiber_sky = vec2<f32>(1.0);
    fiber_bounce = vec3<f32>(0.0);
    layer_sky = vec2<f32>(1.0);
    layer_bounce = vec3<f32>(0.0);
    has_layer_direct = false;
    layer_ao = 1.0;
    layer_lamps = vec3<f32>(1.0);
    layer_sun = vec4<f32>(1.0);
    fiber_direct = false;
    layer_confidence = 0.0;
    layer_lamp_share = 0.0;
    if (BLEND_DIFFUSE || kind != 0u || (rec.flags.x & FLAG_ALPHA_BLEND) != 0u) {
        let in_depth = (frame_light_mode_z() & BLEND_SCREEN_DEPTH) != 0u;
        var coverage = m.color.a;
        // A fibre guide can only reduce the alpha. Below the threshold
        // both shares are zero, and tracing alone reads the coverage again.
        // receiver_coverage leaves every alpha below 0.5 unchanged.
        if (coverage >= SCREEN_BLEND_ALPHA || (TRACE_PATH && coverage >= 0.5)) {
            coverage = receiver_coverage(rec, in.uv, coverage);
        }
        let share = blend_screen_share(coverage);
        let screen = frame_misc().x > 0.5;
        let contact = SHADOW_PATH && frame_contact().x > 0.5 && frame_contact().y > 0.5;
        var on = 0.0;
        if (SCREEN_PATH && in_depth && share < 1.0 && (screen || contact) && !in_reflection_pass()) {
            on = on_occlusion_surface(in.clip.xy, in.world_pos);
        }
        screen_share = select(0.0, max(share, on), in_depth);
        contact_share = max(select(0.0, share, frame_contact().y > 0.5), select(0.0, on, contact));
        // the depth holds the texel from SCREEN_BLEND_ALPHA: under it, the
        // traced surface is what the layer lies on
        contact_glass = select(0.0, share, in_depth);
        if (!in_reflection_pass() && (rec.flags.x & FLAG_SKINNED) != 0u && traced_mode(TRACED_INDIRECT | TRACED_BLEND_DEPTH)) {
            let mean = sample_tex_level(rec.tex.x, in.uv, 32.0).a;
            if (traced_mode(TRACED_INDIRECT)) {
                screen_gi_weight = blend_screen_share(mean);
                if (screen_gi_weight < 1.0) {
                    read_fiber_place(rec.flags.y, m.n);
                    // One that lies on the solid surface of its pixel (a
                    // gloss on the lips, a liner on an eyelid, a strand
                    // against the scalp) sees what that surface sees, as
                    // its own rays say, and no patch shows on the skin: as
                    // the layers below.
                    if (in_depth) {
                        let lies = on_occlusion_surface(in.clip.xy, in.world_pos);
                        if (lies > 0.0) {
                            fiber_sky = mix(fiber_sky, solid_sky(in.clip.xy), lies);
                            fiber_bounce = mix(fiber_bounce, textureSampleLevel(il_tex, lin_clamp, screen_uv(in.clip.xy), 0.0).rgb, lies);
                        }
                    }
                }
            }
            fiber_direct = mean < SCREEN_SOLID_ALPHA && traced_mode(TRACED_BLEND_DEPTH);
            if (fiber_direct) {
                read_layer_direct(in.clip.xy, distance(in.world_pos, frame.camera_pos.xyz));
            }
        }
        if (!fiber_direct && in_depth && screen_share < 1.0 && rec.base_color.a > SCREEN_BLEND_ALPHA && !in_reflection_pass() &&
                (traced_mode(TRACED_INDIRECT | TRACED_BLEND_DEPTH) || (TRACE_PATH && (frame_light_mode_z() & LOCAL_TRACED) != 0u))) {
            // The last mip gives the face's typical coverage, independent
            // of zoom. A tinted or uniformly translucent pane keeps the
            // room's light. A fading texel of solid fur gets its own light.
            let mean_alpha = sample_tex_level(rec.tex.x, in.uv, 32.0).a * rec.base_color.a;
            traced_room_share = room_mask_share(coverage, mean_alpha, screen_share);
            if (traced_room_share < 1.0 && traced_mode(TRACED_BLEND_DEPTH)) {
                read_layer_direct(in.clip.xy, distance(in.world_pos, frame.camera_pos.xyz));
            }
            if (traced_room_share < 1.0 && traced_mode(TRACED_INDIRECT)) {
                layer_sky = sky_at_layer(in.clip.xy, distance(in.world_pos, frame.camera_pos.xyz));
                // A layer that lies on the solid surface of its pixel (a
                // shell of fur, a layer of clothing) sees what that surface
                // sees, as its own rays say. The probes' answer for the
                // layer, metres apart, differs from it in a niche or under
                // a roof, and the layer's fading patches showed on the skin.
                let lies = on_occlusion_surface(in.clip.xy, in.world_pos);
                if (lies > 0.0) {
                    layer_sky = mix(layer_sky, solid_sky(in.clip.xy), lies);
                }
            }
        }
    }
    if (SCREEN_PATH && (BLEND_DIFFUSE || (FOLD_AVATAR_NO_WATER && FOLD_AVATAR_NO_SNOW)) && pending_ao) {
        // screen_ao reads the relief on the solid surface and on a
        // traced foreground layer. A deep translucent stack can have
        // just one such layer at a pixel.
        if (screen_terms() > 0.0 || (has_layer_direct && !fiber_direct)) {
            surface_occlusion = normal_map_occlusion_of(m.geo_n, m.n, diffuse_dx, diffuse_dy, 1.0 / in.clip.w);
        }
    }
    // What the lighting below leaves out with the same result (common.wgsl
    // `light_skip`). `plain`: a legacy face without highlights nor
    // environment, which takes the sun, the sky and the local lights on its
    // colour alone, and the sun's shadow on its sunlight alone (legacy_light
    // and legacy_local_spec return before anything else for it, legacy_local
    // adds it no highlight). `black`: such a face of no colour, where each of
    // those terms is a product by zero whatever its emissive mask (it mixes
    // black with black). Under a sky that is not classic the local lights
    // also give both a highlight, which does not take the colour (`shade_pbr`).
    let pbr_lit = !BLEND_DIFFUSE && (kind == FLAG_PBR || (kind == 0u && (rec.flags.x & FLAG_PBR) != 0u && rec.legacy.w >= 0.0));
    let plain = light_skip() && !pbr_lit && (rec.flags.x & FLAG_FULLBRIGHT) == 0u && m.legacy_spec.a <= 0.0 && m.legacy_env <= 0.0;
    let black = plain && all(m.color.rgb == vec3<f32>(0.0));
    if (SOFTBOX_PATH && softbox_counts(black, (rec.flags.x & FLAG_FULLBRIGHT) != 0u)) {
        material_softboxes(m, in.world_pos, in.clip.xy);
    }
    // the wet look's highlights from the local lights, kept by avatar_wet_on:
    // here, once the layer's own share of the lamps is set above (a wet
    // strand takes its own, not the skin's behind it)
    if (!BLEND_DIFFUSE && kind == 0u) {
        m.emissive += avatar_wet_local_light(in);
    }
    // Share this calculation across both lighting branches: duplicating its
    // wave/shadow code crashes Apple's Metal pipeline compiler.
    var caustic_light = vec3<f32>(0.0);
    if ((rec.flags.x & FLAG_FULLBRIGHT) == 0u && !black) {
        caustic_light = m.color.rgb * (1.0-m.unlit) * water_caustics(in.world_pos,m.n);
    }
    var col: vec3<f32>;
    // the share of `col` from the local lights and the emissive, which the
    // depth under the water does not dim (water_scene_lit)
    var own = m.emissive;
    let classic = is_classic_sky();
    var hazed = false;
    if ((rec.flags.x & FLAG_FULLBRIGHT) != 0u) {
        col = m.color.rgb + m.emissive;
        // opaque fullbright faces are not hazed on classic skies
        hazed = classic;
    } else if (classic) {
        let v = normalize(frame.camera_pos.xyz - in.world_pos);
        // softenLightF: scol = max(shadow, emissive)
        // (a plain face turned away from the sun, n.l as
        // ll_classic_sun_ambient works it out, or a black one: the shadow
        // has no sunlight to dim, min(n.l, shadow) x colour is zero whatever
        // it is. It is not looked up, as in water_caustics: up to 49 taps
        // of the shadow map per layer of a stack of blended faces)
        var shadow = 1.0;
        if (!(black || (plain && dot(m.n, frame.sun_dir.xyz) <= 0.0))) {
            // In ll_classic_pbr only final_sun uses this shadow. Keep
            // it for snow glints and for a traced reflection, whose
            // normal can differ from m.n at the terminator.
            let away = pbr_lit && light_skip() && !traced_mode(TRACED_REFLECTIONS) &&
                all(snow_glint == vec3<f32>(0.0)) && dot(m.n, normalize(frame.sun_dir.xyz)) < -1e-5;
            if (!away) {
                shadow = sun_shadow(in.world_pos, shadow_normal(m), in.view_depth, in.clip.xy);
            }
        }
        let sh = max(shadow, m.unlit);
        let a = ll_atmos(in.world_pos - frame.camera_pos.xyz);
        // softenLightF: (sun + sky + specular + environment + emissive) x
        // final_scale, then the local lights pass, then hazeF
        var local: vec3<f32>;
        if (pbr_lit) {
            let seen = seen_as_traced(m, in.clip, in.world_pos);
            col = ll_classic_pbr(m.color.rgb, m.metallic, m.roughness, env_roughness(m), m.ao, seen.n, seen.v, seen.at, sh, in.clip.xy, a);
            local = ll_classic_pbr_local(m.color.rgb, m.metallic, m.roughness, m.n, v, in.world_pos, in.clip.xy);
        } else if (black) {
            // the sun, the sky and each local light times a colour of zero:
            // the face keeps its emissive and the haze below
            col = vec3<f32>(0.0);
            local = vec3<f32>(0.0);
        } else {
            col = ll_classic_sun_ambient(m.color.rgb, m.n, sh, in.clip.xy, a);
            if (BLEND_DIFFUSE) {
                local = ll_local_diffuse(m.color.rgb, m.n, in.world_pos, in.clip.xy);
            } else {
                col = legacy_light(col, m.color.rgb, m.unlit, m.legacy_spec, m.legacy_env, m.n, v, in.world_pos, in.clip.xy, shadow_lift(sh), ll_sun_linear(a), 1.0);
                local = legacy_local(m.color.rgb, m.legacy_spec, m.legacy_env, m.n, v, in.world_pos, in.clip.xy);
            }
        }
        // (and the snow's glints on an avatar, in the sun only: avatar_snow_on)
        col = (col + m.emissive) * ll_final_scale() + local + snow_glint * sh + caustic_light;
        col = darkened(col, face_glow(m.emissive, m.color.rgb, m.unlit, m.legacy_env) * ll_final_scale());
        // (ll_haze scales what it is given by a.atten, then adds its glow)
        own = (local * lamps_left + m.emissive * ll_final_scale()) * a.atten;
        col = ll_haze(col, a);
        hazed = true;
    } else {
        let v = normalize(frame.camera_pos.xyz - in.world_pos);
        // (as under a classic sky, n.l as shade_pbr works it out: its legacy
        // sunlight is colour x n.l x shadow)
        var shadow = 1.0;
        if (!(black || (plain && dot(m.n, normalize(frame.sun_dir.xyz)) <= 0.0))) {
            shadow = sun_shadow(in.world_pos, shadow_normal(m), in.view_depth, in.clip.xy);
        }
        let sh = max(shadow, m.unlit);
        // a sky with a probe ambiance: softenLightF's non-classic branch, a
        // face without a PBR material lit as a legacy one
        let legacy = !pbr_lit;
        let seen = seen_as_traced(m, in.clip, in.world_pos);
        col = shade_pbr(m.color.rgb, m.metallic, m.roughness, env_roughness(m), m.ao, seen.n, seen.v, seen.at, sh, in.clip.xy, legacy) + m.emissive;
        var lamps = shade_pbr_local;
        if (!BLEND_DIFFUSE && kind != FLAG_PBR && (m.legacy_spec.a > 0.0 || m.legacy_env > 0.0 || m.unlit > 0.0)) {
            // legacy_light mixes the local lights' share toward the
            // emissive mask and the environment as the rest
            // its highlights in the sunlight (sunlit_linear) and its
            // environment at the probes' radiance (legacy_light first: both
            // add to legacy_glare, whose sum depends on the order)
            col = legacy_light(col - m.emissive, m.color.rgb, m.unlit, m.legacy_spec, m.legacy_env, m.n, v, in.world_pos, in.clip.xy, sh,
                               frame.sun_color.rgb * sun_glass / 3.0, 1.0);
            let local_spec = legacy_local_spec(m.legacy_spec, m.legacy_env, m.n, v, in.world_pos, in.clip.xy);
            col += local_spec + m.emissive;
            // (what a light below zero takes, by the share that a lamp gives)
            let share = (1.0 - clamp(m.unlit, 0.0, 1.0)) * (1.0 - clamp(m.legacy_env, 0.0, 1.0));
            lamps = lamps * share + local_spec;
            lamps_taken *= share;
        }
        // the snow's glints on an avatar, in the sun only (avatar_snow_on)
        col += snow_glint * sh + caustic_light;
        col = darkened(col, face_glow(m.emissive, m.color.rgb, m.unlit, m.legacy_env));
        own += lamps * lamps_left;
    }
    if ((rec.flags.x & FLAG_HIGHLIGHT) != 0u) {
        col = mix(col, vec3<f32>(0.55, 0.36, 0.96), 0.35);
        own *= 0.65;
    }
    if(water_fx_on(256u) && in.world_pos.z<water_level_over(in.world_pos.xy) && (rec.flags.x & FLAG_FULLBRIGHT) == 0u) {
        col = water_scene_lit(col, own, in.world_pos);
    }
    // Specialized packets have no rez effect and their base map is ready.
    if (kind == 0u) {
        col = rez_apply(rec, in, m.n, col);
    }
    let in_water = water_fogs_source(in.world_pos);
    shaded_in_water = in_water;
    if (!hazed || in_water) {
        col = apply_fog_known(col, in.world_pos, in_water);
    } else {
        // a classic sky's haze is ll_haze's: the weather's fog over it
        col = weather_fog(col, in.world_pos);
    }
    var s: Shaded;
    col = debug_view(col, in.world_pos, shadow_normal(m), in.view_depth, in.clip.xy);
    // Studio isolation leaves the live avatar and attachments in this pass.
    // Blend the final radiance, preserving material alpha/cutouts and never
    // editing their records. HUDs use fs_hud and scenery carries its own bit.
    let white = select(0.0, clamp(frame.studio_aurora[3].w, 0.0, 1.0),
        frame.studio_aurora[3].w > 0.0 && (rec.flags.w & FLAG_STUDIO_STAGE) == 0u);
    col = mix(col, vec3<f32>(1.0), white);
    // materialF.glsl (blend): al = max(diffuse alpha, glare) x vertex alpha,
    // the vertex alpha being the face color's (a fullbright face takes the
    // other branch and has no glare, as emissive_brightness 1 there)
    var alpha = m.color.a;
    let glare = select((rec.flags.x & (FLAG_LEGACY_MAT | FLAG_ALPHA_BLEND)) == (FLAG_LEGACY_MAT | FLAG_ALPHA_BLEND),
                       kind == FLAG_LEGACY_MAT, kind != 0u);
    if (!BLEND_DIFFUSE && glare) {
        alpha = max(alpha, legacy_glare_alpha(m.unlit) * rec.base_color.a);
    }
    s.color = vec4<f32>(finite_hdr(light_tiles_checked(col, in.world_pos, in.clip.xy)), alpha);
    if (DEBUG_PATH && (frame_light_mode_z() & LEGACY_NAN_CHECK) != 0u) {
        // magenta: a legacy term caught by legacy_finite; cyan: the colour
        // is still not a number, from a source the guard does not cover
        if (not_finite(col.x) || not_finite(col.y) || not_finite(col.z)) {
            s.color = vec4<f32>(0.0, 4.0, 4.0, max(alpha, 0.5));
        } else if (legacy_nan) {
            s.color = vec4<f32>(4.0, 0.0, 4.0, max(alpha, 0.5));
        }
    }
    s.n = m.n;
    // The G-buffer keeps the material's own roughness: the reflections
    // choose their rays by it (ssr.wgsl, rt_reflect.wgsl). The specular
    // anti-aliasing widens the lights' highlights where the normal turns
    // within a pixel, and on a polished rim its roughness took the pixel
    // from the mirror ray, which sees the body the rim stands against, to
    // the probes, which do not: a line of sky a pixel high along a chrome
    // moulding, thinner than the anti-aliasing can hold still.
    s.roughness = m.own_roughness;
    s.metallic = m.metallic;
    if ((rec.flags.x & FLAG_FULLBRIGHT) != 0u) {
        s.roughness = 1.0;
    }
    s.roughness = mix(s.roughness, 1.0, white);
    s.metallic *= 1.0 - white;
    g_albedo = mix(m.color.rgb, vec3<f32>(1.0), white);
    return s;
}

// Octahedral normal encoding into [0, 1]^2.
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    var e = p;
    if (n.z < 0.0) {
        e = (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    }
    return e * 0.5 + vec2<f32>(0.5);
}

fn oct_decode(e_in: vec2<f32>) -> vec3<f32> {
    let e = e_in * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

fn gbuffer(s: Shaded) -> vec4<f32> {
    return vec4<f32>(oct_encode(normalize(s.n)), s.roughness, metal_and_left(s.metallic, lamps_left));
}

// The same of a matte surface that is no metal, facing `n`.
fn gbuffer_matte(n: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(oct_encode(n), 1.0, metal_and_left(0.0, lamps_left));
}

// The alpha tests of masked faces keep every texel at or above the cutoff,
// as LL's materialF.glsl and pbropaqueF.glsl (`alpha < minimum_alpha`): a
// cutoff of 0 draws the whole face, which creators use to show opaque a
// texture whose alpha channel holds something else.
fn mask_color(rec: DrawRecord, c: vec4<f32>) -> vec4<f32> {
    let cutoff = mask_cutoff(rec);
    if (cutoff <= 0.0 || lod_fade_opaque(rec)) {
        return vec4<f32>(c.rgb, 1.0);
    }
    if (!ALPHA_TO_COVERAGE) {
        if (c.a < cutoff) {
            discard;
        }
        return vec4<f32>(c.rgb, 1.0);
    }
    // The Legacy Viewer's alphaMask compares at half an 8-bit step below
    // the cutoff. A flat texel equal to the cutoff covers every sample.
    let edge = cutoff - 1.0 / 512.0;
    let a = clamp((c.a - edge) / max(fwidth(c.a), 1e-4) + 0.5, 0.0, 1.0);
    return vec4<f32>(c.rgb, a);
}

@fragment
fn fs_opaque(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = shade(in, front);
    return vec4<f32>(c.color.rgb, 1.0);
}

@fragment
fn fs_mask(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let m = eval_material(in, front);
    // Evaluate derivatives before rejection, but do not light uncovered pixels.
    // Zero alpha-to-coverage contributes neither colour nor depth, just as discard.
    lod_fade_clip(rec, in.clip.xy);
    let alpha = mask_color(rec, m.color).a;
    if ((ALPHA_TO_COVERAGE && alpha <= 0.0) || edge_out(in.record, in.clip.xy)) { discard; }
    return vec4<f32>(shade_material(in, m).color.rgb, alpha);
}

struct GOut {
    @location(0) color: vec4<f32>,
    @location(1) gbuf: vec4<f32>,
    // the base colour, for DLSS Ray Reconstruction's albedo guides: its
    // target is there only when that asks for it (AURORA_DLSS_RR)
    @location(2) albedo: vec4<f32>,
};

// The base colour the shading took, kept for GOut.albedo.
var<private> g_albedo: vec3<f32> = vec3<f32>(0.0);

// Variants writing normal / roughness / metallic for screen-space reflections.
@fragment
fn fs_opaque_g(in: VsOut, @builtin(front_facing) front: bool) -> GOut {
    let s = shade(in, front);
    var o: GOut;
    o.color = vec4<f32>(s.color.rgb, 1.0);
    o.gbuf = gbuffer(s);
    o.albedo = vec4<f32>(g_albedo, 1.0);
    return o;
}

@fragment
fn fs_mask_g(in: VsOut, @builtin(front_facing) front: bool) -> GOut {
    let rec = records[in.record];
    let m = eval_material(in, front);
    lod_fade_clip(rec, in.clip.xy);
    let alpha = mask_color(rec, m.color).a;
    if ((ALPHA_TO_COVERAGE && alpha <= 0.0) || edge_out(in.record, in.clip.xy)) { discard; }
    let s = shade_material(in, m);
    var o: GOut;
    o.color = vec4<f32>(s.color.rgb, alpha);
    o.gbuf = gbuffer(s);
    o.albedo = vec4<f32>(g_albedo, 1.0);
    return o;
}

// Planar reflection passes (water, mirror): clip plane + alpha test.
@fragment
fn fs_reflect(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    // A mirrored view (water, mirror, the faces of a probe) flips the winding: the side facing
    // its camera is the one rasterized as a back face. Single-sided faces
    // show that side only, as in the Legacy Viewer's culled reflection and
    // hero probe passes: a mirror's own surface, a few centimetres in front
    // of its plane, would otherwise hide the whole image behind its back.
    let facing = front != mirrored_pass();
    if (!facing && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        discard;
    }
    lod_fade_clip(rec, in.clip.xy);
    // The clip plane and the alpha mask before the lights, as fs_mask
    // (#2185): a grass blade's empty texels and what lies beyond the water
    // plane were lit in full, then thrown away (#3442: the water reflection
    // took half the frame in a marsh). The mask reads the material's alpha,
    // which the lighting leaves as it is on a masked face (the glare only
    // raises a blended one's), so the same texels are kept.
    if (REFLECT_LATE_MASK) {
        let late = shade(in, facing);
        if (reflection_clip(in.world_pos) || ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && late.color.a < rec.params.w)) {
            discard;
        }
        capture_sky_through(in.world_pos);
        return vec4<f32>(late.color.rgb, capture_alpha(1.0));
    }
    if (reflection_clip(in.world_pos)) {
        discard;
    }
    let m = eval_material(in, facing);
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && m.color.a < rec.params.w) {
        discard;
    }
    let s = shade_material(in, m);
    capture_sky_through(in.world_pos);
    return vec4<f32>(s.color.rgb, capture_alpha(1.0));
}

// The mirror's blended faces (lace, sheer cloth, hair strands, lashes,
// appliers on a blended layer), drawn back to front over its solid image:
// the Legacy Viewer's hero probe renders the whole scene, its alpha pools
// included (LLHeroProbeManager::renderProbes -> display_cube_face ->
// renderGeomPostDeferred). fs_blend's rules with fs_reflect's side and clip.
@fragment
fn fs_reflect_blend(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let facing = front != mirrored_pass();
    if ((!facing && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) || reflection_clip(in.world_pos)) {
        discard;
    }
    let m = eval_material(in, facing);
    // (one way out after the material, as fs_blend: BLEND_WRITES_DEPTH)
    var c = vec4<f32>(0.0);
    var shows = (rec.flags.x & FLAG_ALPHA_MASK) == 0u || !(m.color.a < rec.params.w);
    if (shows && m.color.a < 0.004) {
        shows = legacy_may_glare(rec, m, in.world_pos, in.clip.xy);
    }
    if (shows) {
        c = shade_material(in, m).color;
        c.a = c.a * rez_alpha(rec, in);
    }
    if (c.a < 0.004) {
        if (BLEND_WRITES_DEPTH) {
            discard;
        }
        return vec4<f32>(0.0);
    }
    // premultiplied alpha
    return vec4<f32>(c.rgb * c.a, c.a);
}

// Blended faces: invisible fragments leave before the lighting, as in
// Firestorm's alphaF.glsl / pbralphaF.glsl (`final_alpha < minimum_alpha`,
// LLDrawPoolAlpha MINIMUM_ALPHA = 0.004, tested before the atmospherics, the
// probes and the lights). The empty texels of hair, lashes and lace cost
// their texture samples only. `false` lights them first, as before, for
// comparison (AURORA_BLEND_EARLY_DISCARD=0): same image.
override BLEND_EARLY_DISCARD: bool = true;

// RiggedBlendDepth::Split (#935): 1 draws only the texels at least half
// covered (writing their depth as they are drawn), 2 only the fainter ones
// (depth tested, nothing written); 0, every other use, draws them all.
override BLEND_SPLIT: u32 = 0u;

// Whether a blended pass writes the depth of what it draws (its pipeline's
// `depth_write`). A fragment that turns out to show nothing after its
// material then leaves by the one `discard` at the end of its shader; where
// no depth is written it returns zero, which the premultiplied blend leaves
// without effect.
//
// Never a `discard` under a test that comes after others have parted the
// fragments (`if (empty && !legacy_may_glare(…)) { discard; }`): AMD's
// compiler takes the inner condition as it was worked out for all of them,
// and removes every fragment of the wave it holds for, not only those that
// came to the `discard` (LLVM, SIWholeQuadMode::lowerKillI1: the lanes to
// kill are not limited to the active ones). One empty texel then took the
// 8 x 8 pixels around it: hair and leaves in squares on a Radeon (#6891,
// #7017, #6964).
override BLEND_WRITES_DEPTH: bool = true;

@fragment
fn fs_blend(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    // The batch mixes material sidedness: reject single-sided backs before
    // texture samples, keeping glTF doubleSided backs and their flipped normals.
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    let portal_aa = max(length(fwidth(in.uv)) * 2.0 * PORTAL_SURFACE_SCALE, 0.001);
    if (!BLEND_DIFFUSE && blend_class() == 0u && (rec.flags.x & FLAG_PORTAL_EFFECT) != 0u) {
        let surface = portal_surface(rec, in.uv, portal_aa);
        if (surface.alpha < 0.004) { discard; }
        let color = rain_veiled(apply_fog(surface.color * frame.sky_cloud_pd2.w, in.world_pos), in.world_pos, true);
        return vec4<f32>(color * surface.alpha, surface.alpha);
    }
    // RiggedBlendDepth::Split: the texels at least half covered, then the
    // fainter ones, by the alpha of fs_depth_contact; tested before the
    // material, which the other pass's texels then never evaluate
    // diffuse_material uses its single colour read for this test.
    if (!BLEND_DIFFUSE && BLEND_SPLIT != 0u) {
        let half = sample_tex(rec.tex.x, in.uv).a * rec.base_color.a >= 0.5;
        if ((BLEND_SPLIT == 1u) != half) {
            discard;
        }
    }
    let m = eval_material(in, front);
    var c = vec4<f32>(0.0);
    // Blended and alpha-tested: the hair, eyelashes and skirt of a system
    // avatar (LLDrawPoolAvatar::beginPostDeferredPass, minimum alpha).
    var shows = (rec.flags.x & FLAG_ALPHA_MASK) == 0u || !(m.color.a < rec.params.w);
    // a legacy material's empty texels may still glare (materialF.glsl has
    // no early test): lit first, their alpha is known after shade_material
    if (BLEND_EARLY_DISCARD && shows && m.color.a < 0.004) {
        shows = !BLEND_DIFFUSE && legacy_may_glare(rec, m, in.world_pos, in.clip.xy);
    }
    // Portals have already returned. Test the water only for surviving
    // texels, without a nested discard after the material.
    if (shows && WATER_CLIP != 0u && !water_clip_camera_under()) {
        shows = (WATER_CLIP == 1u) == water_clip_above(in.world_pos);
    }
    if (shows) {
        c = shade_material(in, m).color;
        c.a = c.a * rez_alpha(rec, in);
    }
    if (c.a < 0.004) {
        // (the only way out from here on: BLEND_WRITES_DEPTH)
        if (BLEND_WRITES_DEPTH) {
            discard;
        }
        return vec4<f32>(0.0);
    }
    // premultiplied alpha, behind the distant rain's veil in front of it
    return vec4<f32>(rain_veiled(c.rgb, in.world_pos, false) * c.a, c.a);
}

// ST_BEGIN
// ---- depth-based stochastic transparency: the passes over the blended
// faces (oit_stochastic.rs, oit_stochastic.wgsl). Everything from ST_BEGIN
// to ST_END is left out of the scene module and compiled by itself, the
// first time the method is on (oit_stochastic.rs `st_source`): Enderton,
// Sintorn, Shirley, Luebke, "Stochastic Transparency", I3D 2010, section
// 3.4, the anti-aliased depth-based form.
//
// 1. fs_st_alpha: the exact total alpha of every pixel sample, order
//    independent (the target holds the product of the transparencies,
//    blended Zero / OneMinusSrcAlpha); alpha-only shading.
// 2. fs_st_depth_*: each fragment covers a random subset of its samples,
//    R = floor(alpha S + xi) of them (stratified: one S-choose-R subset from
//    a table), depth only, into a copy of the opaque depth; alpha-only
//    shading. `_mask` writes the mask through `@builtin(sample_mask)`;
//    `_index` runs once per sample (`@builtin(sample_index)`) and discards
//    the samples off the mask.
// 3. The accumulation: fs_blend itself, blended additively into the samples
//    the stochastic depth lets through (GreaterEqual, reverse-Z: the
//    fragment is at or in front of the sample's winner).
// The seed of a fragment's mask: its pixel, its face's tie-break and its
// triangle (paper section 5: one seed per object would make the fragments
// of a curved object occlude instead of blend), so the noise is a field
// fixed in screen space while the object moves through it.
struct StParams {
    // the passes' samples (the bits of a mask)
    samples: u32,
    // bit 0: the seed changes every frame (the temporal blend)
    flags: u32,
    // added to every seed when temporal
    frame_seed: u32,
    _pad: u32,
};
// masks[R * ST_SEEDS + seed]: a random R-subset of the S sample bits; after
// the (S + 1) * ST_SEEDS subsets, the 64 x 64 tile of ranks (blue noise, a
// permutation of 0..4095) that dithers R
@group(3) @binding(30) var<storage, read> st_masks: array<u32>;
@group(3) @binding(31) var<uniform> st: StParams;
const ST_SEEDS: u32 = 2048u;
const ST_TILE: u32 = 64u;
// Whether the alpha passes test a fragment's alpha for a NaN (oit_stochastic.rs
// `with_guards` turns it off for a measurement, AURORA_ST_GUARDS=0)
const ST_GUARDS: bool = true;

fn st_hash(v: u32) -> u32 {
    var x = v * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

// The whole S-bit mask of a fragment of alpha `a`: R = floor(a S + xi) of the
// S samples, with xi in 24-bit fixed point, so that its mean over a tile is
// 1/2 to within one stratum (1/4096) and E[R] = a S.
fn st_mask(px: vec2<u32>, tie: u32, prim: u32, a: f32) -> u32 {
    // the primitive's own seed: it rotates the dither, so that layers stay
    // decorrelated, and (with the frame's when temporal) picks the subset
    let layer = st_hash(st_hash(tie * 0x9e3779b9u + 0x7f4a7c15u) ^ st_hash(prim + 0x632be5abu));
    var seed = layer;
    var frame = 0u;
    if ((st.flags & 1u) != 0u) {
        // the subset is hashed again every frame; the dither instead advances
        // by the golden ratio conjugate (frame_seed is frame * 0x9e3779b9,
        // that fraction of 2^32), so that 8 frames hold 8 well spread values
        // of xi (Enderton et al., "Stochastic Transparency", I3D 2010,
        // section 5, stratified seeds)
        seed = st_hash(layer + st.frame_seed);
        frame = st.frame_seed >> 8u;
    }
    // xi: the pixel's stratum in the blue-noise tile (section 3.1, R dithered
    // across a tile), rotated by the primitive's own offset (Cranley-Patterson)
    let rank = st_masks[(st.samples + 1u) * ST_SEEDS + (px.y & (ST_TILE - 1u)) * ST_TILE + (px.x & (ST_TILE - 1u))];
    let xi24 = ((2u * rank + 1u) * 2048u + (layer >> 8u) + frame) & 0xffffffu;
    let dither = f32(xi24) / 16777216.0;
    // the subset is hashed from the layer's seed and the pixel, whatever the
    // pixel values: two layers whose rotations met on one table index would
    // otherwise share a subset over their whole overlap and hide the back one
    let pick = f32(st_hash(seed ^ st_hash(px.x | (px.y << 16u)) ^ 0x5bd1e995u) >> 8u) / 16777216.0;
    let s = st.samples;
    let r = min(u32(floor(a * f32(s) + dither)), s);
    return st_masks[r * ST_SEEDS + min(u32(pick * f32(ST_SEEDS)), ST_SEEDS - 1u)];
}

// water_clip's decision without the discard (the stochastic passes'
// alpha-only shading, blend_alpha).
fn water_clipped(world_pos: vec3<f32>) -> bool {
    if (WATER_CLIP == 0u || water_clip_camera_under()) {
        return false;
    }
    return (WATER_CLIP == 1u) != water_clip_above(world_pos);
}

// A fragment's alpha as the alpha-only passes take it: -1 (fs_blend's
// discard) under the least alpha drawn, and for one that is not a finite
// number, which would take the pixel's total alpha, then the scene under it;
// never over 1 (a transparency under 0).
fn st_alpha(a: f32) -> f32 {
    if ((ST_GUARDS && not_finite(a)) || a < 0.004) {
        return -1.0;
    }
    return min(a, 1.0);
}

// eval_material's `color.a` alone, for the alpha-only passes: the portal
// clip, then one fetch of the base texture (none for an emissive mask, whose
// alpha is the face colour's). The normal, specular and emissive maps, the
// normal perturbation and the specular anti-aliasing are left out: alpha
// does not read them.
fn st_material_alpha(rec: DrawRecord, in: VsOut) -> f32 {
    portal_clip(rec, in.world_pos);
    if ((rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) {
        return rec.base_color.a;
    }
    // (PBR and legacy alike: the texture alpha times the face colour's)
    return sample_tex(rec.tex.x, in.uv).a * rec.base_color.a;
}

// A blended legacy material that can glare (materialF.glsl: al = max(diffuse
// alpha, glare) x vertex alpha, shade_material), as `legacy_glare` is not
// zero only with gloss or environment intensity, and not on a fullbright
// face or an emissive mask: a superset of the faces whose alpha the lighting
// raises, so that the others keep the alpha-only shortcut. Mirrored by
// `glare_possible` in oit_stochastic.rs.
fn glare_possible(rec: DrawRecord) -> bool {
    return (rec.flags.x & (FLAG_LEGACY_MAT | FLAG_ALPHA_BLEND | FLAG_FULLBRIGHT | FLAG_EMISSIVE_MASK)) == (FLAG_LEGACY_MAT | FLAG_ALPHA_BLEND)
        && (rec.legacy.z > 0.0 || rec.legacy.w > 0.0);
}

// A blended fragment's alpha, as fs_blend computes it (the shading's own
// result for a glaring legacy material: the shells of a body's wet layer are
// empty texels that glare, and would otherwise drop out of the alpha and
// depth passes while the accumulation adds their streaks); -1 where
// fs_blend discards. The diffuse alpha alone for the rest, without the
// shading (the alpha-only passes).
fn blend_alpha(in: VsOut, front: bool) -> f32 {
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        return -1.0;
    }
    let portal_aa = max(length(fwidth(in.uv)) * 2.0 * PORTAL_SURFACE_SCALE, 0.001);
    if ((records[in.record].flags.x & FLAG_PORTAL_EFFECT) != 0u) {
        return st_alpha(portal_surface(records[in.record], in.uv, portal_aa).alpha);
    }
    if (water_clipped(in.world_pos)) {
        return -1.0;
    }
    let rec = records[in.record];
    let base_a = st_material_alpha(rec, in);
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && base_a < rec.params.w) {
        return -1.0;
    }
    var alpha = base_a;
    // (the glare only raises the alpha where the texel's is under the face
    // colour's: its share is the face colour's alpha)
    if (glare_possible(rec) && base_a < rec.base_color.a) {
        alpha = shade_material(in, eval_material(in, front)).color.a;
    }
    return st_alpha(alpha * rez_alpha(rec, in));
}

@fragment
fn fs_st_alpha(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let a = blend_alpha(in, front);
    if (a < 0.0) {
        discard;
    }
    // (the target keeps the product of (1 - alpha): Zero / OneMinusSrcAlpha)
    return vec4<f32>(0.0, 0.0, 0.0, a);
}

// The fallback route: one invocation per sample, the samples off the mask
// discarded (the sample mask route's module cannot always be made).
@fragment
fn fs_st_depth_index(in: VsOut, @builtin(front_facing) front: bool, @builtin(sample_index) s: u32, /*ST_PRIM_PARAM*/) {
    let a = blend_alpha(in, front);
    if (a < 0.0) {
        discard;
    }
    let prim = /*ST_PRIM*/0u;
    let m = st_mask(vec2<u32>(in.clip.xy), records[in.record].identity.x & 0xffffffu, prim, a);
    if ((m & (1u << s)) == 0u) {
        discard;
    }
}

struct StMaskOut {
    @builtin(sample_mask) mask: u32,
};

// The default route: the mask written once per fragment (the hardware ands it with
// the fragment's coverage).
@fragment
fn fs_st_depth_mask(in: VsOut, @builtin(front_facing) front: bool, /*ST_PRIM_PARAM*/) -> StMaskOut {
    let a = blend_alpha(in, front);
    if (a < 0.0) {
        discard;
    }
    let prim = /*ST_PRIM*/0u;
    return StMaskOut(st_mask(vec2<u32>(in.clip.xy), records[in.record].identity.x & 0xffffffu, prim, a));
}

// The glow of a
// blended face accumulated like its colour, into the samples where it is
// at or in front of the stochastic depth (red of an R16Float target): on
// average its glow times the transparency of the layers in front of it,
// what fs_glow drawn after each face in order leaves in the scene alpha.
@fragment
fn fs_st_glow(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return vec4<f32>(glow_amount(in, front), 0.0, 0.0, 0.0);
}
// ST_END
// ------------------------------------------------------ exact blend order
//
// `RiggedBlendDepth::Exact` (blend_exact.rs): the blended faces composed in
// their true order at every pixel, whatever order they are drawn in. The
// colour of a pixel behind n blended fragments is
//   background x T(all) + sum of colour_i x alpha_i x T(i),
// T(i) being the share of light the fragments in front of i let through,
// the product of their (1 - alpha). Each term stands alone: a fragment is
// lit once, in any order, and the sum is made afterwards.
// - one pass over the blended faces (`fs_blend_once`): each fragment is lit
//   and files where it lies, its alpha and its light in the front of its
//   pixel;
// - one pass over the screen (`fs_blend_over`): the front of each pixel
//   sorted, each of its fragments given its T, and the sum laid over what
//   was drawn.
// Faces that cross, the triangles of one face, the layers of a hair, rigged
// faces against the others: every case is the same one. What a busy place
// is made of decides the rest: most of its blended fragments are empty
// texels, and most of the others are next to invisible. A blended face is
// therefore drawn once and no more, and an empty texel leaves on its
// texture's alpha alone.
//
// The front of a pixel is its strong fragments, two words each: where it
// lies in the high 24 bits of the first (`blend_place`) and its alpha in
// the low 8, its light in the second (`blend_pack`); and a byte for its
// glow. Each takes the slot of its rank of arrival, which the count of the
// pixel gives it as it adds itself: no fragment reads another, none is
// ever moved. The first `BLEND_SLOTS` are the pixel's own; past them the
// pixel takes pages of `BLEND_SLOTS` more from a pool the view shares
// (`blend_page`), as many as it has fragments. The pass over the screen
// then has every one of them (`blend_compose`). It composes the nearest
// `BLEND_MOST` from the nearest to the farthest: the result is that of
// their sort, whatever order they came in and however many of them the
// device lit at the same time. Those past them, in a pixel that has more,
// are its tail: one layer behind all the others in which they are mixed,
// their light summed, each for what it stops, and what they stop in all.
// Which fragments a pixel keeps is so read from all of them, one pixel at
// a time: it does not change from a view to the next.
//
// A fragment fainter than `BLEND_FAINT` (or than the view asks for, where
// it trades the order of its faintest layers for speed), with next to no
// glow (`BLEND_FAINT_GLOW`), takes no slot: the texels a lossy texture leaves
// in its empty areas, a mist, the far end of a soft edge, the rim of a
// glowing face are many, each next to nothing. They are the haze of the
// pixel, and write no word of the fronts: the blend of the pass sums their
// light, each for what it stops, and their glow in one target, and in a
// second what they stop in all, with the nearest of them and the farthest
// (the greatest of their places, and of the reverse of them). The pass
// over the screen composes the haze as one layer spread evenly between
// those two: the fragments of the front are dimmed by the part of it
// before them, and each part of it by the fragments of the front before
// it. Sums, the same in any order; what they get wrong is an alpha of the
// haze times another alpha. A strong fragment for which the pool has no
// page left is of the haze too.
//
// The cut of a pixel is to its blended fragments what the depth is to the
// opaque ones: the place under which nothing shows any more, the fragments
// before it letting less than `BLEND_CULL` through. An opaque fragment
// raises it as it comes. Between runs of faces, a pass over the screen
// (`fs_blend_cut`) raises it to where the fragments filed so far let
// nothing through, and writes it into the depth of the pass: what lies
// under it in the next runs is left out by the depth test, before its
// shader. The faces are drawn nearest first, so that most fragments come
// behind those that hide them.
//
// A pixel is sixteen words in four planes of four, so that a fragment
// reads and writes no more than it uses: its head, with the heads of all
// the pixels (the count of its strong fragments under the glows of its
// slots 4 and 5, its cut, the glows of its slots 0 to 3, a byte each, and
// its pages); the places of its slots 0 to 3; slots 4 and 5, places and
// lights; the lights of slots 0 to 3. The heads are emptied before each
// view; the slots keep what the view before left, of which the count says
// what is of this one. After the planes, the pool: a word that counts the
// pages given out, emptied before each view too, and the pages, sixteen
// words each: the places of its slots, their lights, two words of glows,
// and the pages before it. Lists::clear empties all reserved pages before
// the next view starts. No fragment clears a page another could already use.

struct BlendOrderInfo {
    // the view, in pixels
    width: u32,
    height: u32,
    // the word of the count of the pages given out, and the pages there are
    pool: u32,
    pages: u32,
    // the most strong fragments of a pixel composed each in its place
    // (`BLEND_MOST` at most)
    most: u32,
    // the places of the haze are kept without this many of their low bits,
    // where the second target of the pass holds no more (`BlendOnce`)
    shift: u32,
    // an alpha of this many 255ths or less takes no slot (`BLEND_FAINT` or
    // more: `blend_exact::Precision`)
    faint: u32,
    // Preserve the unmodified half-coverage mask of the rigged prefix.
    contact: u32,
};

// The base alpha as sampled by depth_contact, before a material, the
// arrival fade or a rez effect changes it. Live only in fs_blend_once.
var<private> blend_raw_alpha: f32;

@group(3) @binding(8) var<uniform> blend_order: BlendOrderInfo;
@group(3) @binding(9) var<storage, read_write> blend_front: array<atomic<u32>>;
// the same as the pass over the screen reads it, four words at a time: the
// planes of pixel p at p, pixels + p, 2 x pixels + p and 3 x pixels + p
@group(3) @binding(10) var<storage, read> blend_front_r: array<vec4<u32>>;
// the targets of `fs_blend_once`, as the pass over the screen reads them
@group(3) @binding(11) var blend_haze: texture_2d<f32>;
@group(3) @binding(12) var blend_range: texture_2d<f32>;

// Slots of a pixel's own, and of a page (`blend_exact::SLOTS`); and the
// most fragments of a pixel that are composed each in its place, those of
// its own slots and of `BLEND_PAGES` pages (`blend_exact::PAGES`).
const BLEND_SLOTS: u32 = 6u;
const BLEND_PAGES: u32 = 6u;
const BLEND_MOST: u32 = 42u;
// Words of a pixel's head: the count of its strong fragments, in the low
// half, under the glows of its slots 4 and 5; its 24-bit cut above the
// count at the last cut (when it fits); the glows of its
// slots 0 to 3; its pages (`BLEND_LINK_BITS`).
const BLEND_HEAD_COUNT: u32 = 0u;
const BLEND_HEAD_CUT: u32 = 1u;
const BLEND_HEAD_GLOWS: u32 = 2u;
const BLEND_HEAD_PAGE: u32 = 3u;
const BLEND_COUNT_MASK: u32 = 0xffffu;
// Words of a page (`blend_exact::PAGE_WORDS` in all), after the places of
// its slots: their lights, their glows, the pages before it.
const BLEND_PAGE_WORDS: u32 = 16u;
const BLEND_PAGE_LIGHTS: u32 = 6u;
const BLEND_PAGE_GLOWS: u32 = 12u;
const BLEND_PAGE_NEXT: u32 = 14u;
// The pages of a pixel in a word (the head's, and in each page for those
// before it): how many they are, over the newest of them, as its rank in
// the pool plus one.
const BLEND_LINK_BITS: u32 = 25u;
const BLEND_LINK_MASK: u32 = 0x01ffffffu;
// The most pages a pixel takes.
const BLEND_CHAIN: u32 = 127u;
// The times a fragment looks again for a page another is to add
// (`blend_page`), and the turns it looks for its page in all.
const BLEND_PAGE_WAITS: u32 = 8u;
const BLEND_PAGE_STEPS: u32 = 32u;
// Under this share of light a fragment is left out: 1/512, half a step of
// an 8-bit colour for a surface as bright as white.
const BLEND_CULL: f32 = 0.002;
// An alpha of this many 255ths or less takes no slot, whatever the view
// asks for (`BlendOrderInfo::faint`).
const BLEND_FAINT: u32 = 8u;
// Nor does, alone, a glow of this byte or less (`blend_glow_pack`: under a
// hundredth of a whole glow).
const BLEND_FAINT_GLOW: u32 = 16u;
// What an opaque fragment stops, in nepers: it lets 1/4096 through, under
// `BLEND_CULL`.
const BLEND_OPAQUE: f32 = 8.3;

// The pixel of `clip`.
fn blend_pixel(clip: vec4<f32>) -> u32 {
    let x = min(u32(clip.x), blend_order.width - 1u);
    let y = min(u32(clip.y), blend_order.height - 1u);
    return y * blend_order.width + x;
}

// The word of the place of slot `s` of `pixel`; the word of its light is
// `blend_slot_light` words after it.
fn blend_slot(pixel: u32, s: u32) -> u32 {
    let pixels = blend_order.width * blend_order.height;
    if (s < 4u) {
        return (pixels + pixel) * 4u + s;
    }
    return (2u * pixels + pixel) * 4u + s - 4u;
}

fn blend_slot_light(s: u32) -> u32 {
    if (s < 4u) {
        return blend_order.width * blend_order.height * 8u;
    }
    return 2u;
}

// The first word of the page that `link` names: its rank in the pool plus
// one (the words of the pool itself take the room of a page before them).
fn blend_page_at(link: u32) -> u32 {
    return blend_order.pool + link * BLEND_PAGE_WORDS;
}

// The page of rank `want` of a pixel (0: its first), taken from the pool
// if the pixel has not that many yet. Return 0 for the haze when out of
// space or when the link is still unavailable on the final attempt.
//
// The head of a pixel names its newest page and how many it has, and each
// page says the same of those before it: a fragment mostly wants the
// newest, one read away, whatever the pixel holds. A page is added by the
// fragment that has its first slot (`opens`), once the pixel has the pages
// before it; the others that want it look again until it is there. (Each
// taking one from the pool, the pixel would keep one and the others be
// lost to the view: where many small faces cover a pixel, most of the
// pool.) One that waited in vain adds it all the same, and the pages
// before it if they are still to come. The search is bounded even when
// the fragment that owns the next link has yet to run.
fn blend_page(head: u32, want: u32, opens: bool) -> u32 {
    if (want >= BLEND_CHAIN) {
        return 0u;
    }
    var spare = 0u;
    var waits = 0u;
    for (var step = 0u; step < BLEND_PAGE_STEPS; step++) {
        let word = atomicLoad(&blend_front[head + BLEND_HEAD_PAGE]);
        let have = word >> BLEND_LINK_BITS;
        if (have > want) {
            // A head can be visible before the link to its predecessor.
            // Every page starts empty and can belong to just this pixel.
            // A stale link skips at least one rank and cannot catch up.
            var link = word;
            for (var b = have - 1u; b > want; b--) {
                link = atomicLoad(&blend_front[blend_page_at(link & BLEND_LINK_MASK) + BLEND_PAGE_NEXT]);
            }
            if ((link >> BLEND_LINK_BITS) == want + 1u) {
                return blend_page_at(link & BLEND_LINK_MASK);
            }
            continue;
        }
        if (spare == 0u && atomicLoad(&blend_front[blend_order.pool]) >= blend_order.pages) {
            return 0u;
        }
        if ((have < want || !opens) && waits < BLEND_PAGE_WAITS) {
            waits++;
            continue;
        }
        if (spare == 0u) {
            let got = atomicAdd(&blend_front[blend_order.pool], 1u) + 1u;
            if (got > blend_order.pages) {
                return 0u;
            }
            spare = got;
        }
        // Publish only if the head still matches. After a successful
        // exchange the owner already knows the address of the new page.
        atomicStore(&blend_front[blend_page_at(spare) + BLEND_PAGE_NEXT], word);
        let added = atomicCompareExchangeWeak(&blend_front[head + BLEND_HEAD_PAGE], word, ((have + 1u) << BLEND_LINK_BITS) | spare);
        if (added.exchanged) {
            // Preserve the fallback on the final attempt.
            if (have == want && step + 1u < BLEND_PAGE_STEPS) {
                return blend_page_at(spare);
            }
            spare = 0u;
        }
    }
    return 0u;
}

// A glow in a byte: its square root, of 2 at most (twice the finer where
// glows are faint, as most are).
fn blend_glow_pack(glow: f32) -> u32 {
    return u32(sqrt(clamp(glow * 0.5, 0.0, 1.0)) * 255.0 + 0.5);
}

fn blend_glow_unpack(byte: u32) -> f32 {
    let root = f32(byte & 0xffu) / 255.0;
    return root * root * 2.0;
}

// Whether `x` is not a number. Tested on its bits, as `not_finite`: a
// driver may fold `x != x` to false, and what min, max and clamp make of a
// NaN is left to the card.
fn blend_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

// A light as the pass keeps it: no part of it under 0 nor over what a scene
// target holds (an infinite one is as bright as that), and none at all when
// a part of it is not a number. The lights of the haze are summed by the
// blend of the pass and those of the front by the pass over the screen: one
// that is not a number, or infinite ones of opposite signs, would take the
// whole pixel, then the image through the passes after it (#1380).
fn blend_finite(light: vec3<f32>) -> vec3<f32> {
    let bad = blend_nan(light.x) || blend_nan(light.y) || blend_nan(light.z);
    return select(clamp(light, vec3<f32>(0.0), vec3<f32>(HDR_MAX)), vec3<f32>(0.0), bad);
}

// The same for a glow, or any amount that is summed.
fn blend_finite1(amount: f32) -> f32 {
    return select(clamp(amount, 0.0, HDR_MAX), 0.0, blend_nan(amount));
}

// What a fragment that covers `cover` stops, in nepers.
fn blend_stops(cover: f32) -> f32 {
    return min(-log(max(1.0 - cover, 1.0e-6)), BLEND_OPAQUE);
}

// Where a fragment lies, in 24 bits, greater when nearer: its depth as 5
// bits of exponent and 16 of mantissa (1/65536 of its distance: 0.03 mm at
// 2 m, 0.3 mm at 20 m), then the layer rank of its face. The rank also
// moved the depth (`eye_clip`), by less than one such step: worn layers
// lying on one another keep their order, and two fragments of one rank
// within a step lie on one another, neither in front (the same surface met
// twice, a face its creator doubled): they share the light as one layer.
fn blend_place(rec: DrawRecord, z: f32) -> u32 {
    let bits = bitcast<u32>(clamp(z, 0.0, 1.0));
    // The biased exponent and high sixteen fraction bits are contiguous.
    // The 2^-31 floor also maps all smaller depths to mantissa zero.
    let depth = clamp(bits >> 7u, 96u << 16u, 127u << 16u) - (96u << 16u);
    let rank = (rec.flags.w >> LAYER_RANK_SHIFT) & LAYER_RANK_MAX;
    return (depth << 3u) | rank;
}

// A light in one word: 9 bits for each of its three parts and the 5 of the
// exponent they share (as rgb9e5ufloat): 1/512 of its brightest part.
fn blend_pack(light: vec3<f32>) -> u32 {
    let v = clamp(light, vec3<f32>(0.0), vec3<f32>(65408.0));
    let top = max(v.r, max(v.g, v.b));
    // The mantissa overflows at 511.5 * 2^(e-24). Adding half a step
    // (2^(23-9) float bits) carries into the exponent at just that point.
    // Bias 127 becomes 16. The clamp above keeps e within five bits.
    let rounded = (bitcast<u32>(abs(top)) + 0x4000u) >> 23u;
    let e = max(rounded, 111u) - 111u;
    let scale = bitcast<f32>((151u - e) << 23u); // 2^(24-e)
    let s = vec3<u32>(v * scale + 0.5);
    return s.r | (s.g << 9u) | (s.b << 18u) | (e << 27u);
}

fn blend_unpack(word: u32) -> vec3<f32> {
    let scale = bitcast<f32>((103u + (word >> 27u)) << 23u); // 2^(e-24)
    return vec3<f32>(f32(word & 0x1ffu), f32((word >> 9u) & 0x1ffu), f32((word >> 18u) & 0x1ffu)) * scale;
}

// Sort a pixel's own six slots, nearest first, with zeroes for empty
// slots. Five parallel stages of compare-exchanges (indices start at 0).
// No variable-indexed scratch arrays on the common path.
fn blend_sort_six(a: vec4<u32>, b: vec2<u32>) -> array<vec3<u32>, 2> {
    let other = vec3<u32>(b.y, a.w, b.x);
    let hi = max(a.xyz, other); // 0,1,2
    let lo = min(a.xyz, other); // 5,3,4
    let x = vec3<u32>(hi.xy, lo.y);
    let y = vec3<u32>(hi.z, lo.z, lo.x);
    let upper = max(x, y); // 0,1,3
    let lower = min(x, y); // 2,4,5
    let even = vec3<u32>(upper.x, lower.xy);
    let odd = vec3<u32>(upper.yz, lower.z);
    let e = max(even, odd); // 0,2,4
    let o = min(even, odd); // 1,3,5
    let left = max(o.xy, e.yz); // 1,3
    let right = min(o.xy, e.yz); // 2,4
    return array<vec3<u32>, 2>(
        vec3<u32>(e.x, left.x, max(right.x, left.y)),
        vec3<u32>(min(right.x, left.y), right.y, o.z));
}

// Combine the pixel's own sorted slots with one sorted page. Pairing
// opposite ranks puts the six largest in the maxima. Sort each half
// separately, then pack into vectors so indexing uses the low two bits.
fn blend_merge_six(a: array<vec3<u32>, 2>, b: array<vec3<u32>, 2>) -> array<vec4<u32>, 3> {
    let high0 = max(a[0], b[1].zyx);
    let high1 = max(a[1], b[0].zyx);
    let low0 = min(a[0], b[1].zyx);
    let low1 = min(a[1], b[0].zyx);
    let high = blend_sort_six(vec4<u32>(high0, high1.x), high1.yz);
    let low = blend_sort_six(vec4<u32>(low0, low1.x), low1.yz);
    return array<vec4<u32>, 3>(
        vec4<u32>(high[0], high[1].x),
        vec4<u32>(high[1].yz, low[0].xy),
        vec4<u32>(low[0].z, low[1]));
}

// `sample_tex` with the derivatives of `uv` given: the texture is read
// after the fragments under the cut left, and a fragment that left gives
// its neighbours no derivative.
fn blend_sample(idx: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    let loc = tex_loc.values[idx];
    let bias = exp2(frame_tex_lod_x());
    return textureSampleGrad(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, dx * bias, dy * bias);
}

// The glow of a blended fragment (`glow_amount`, which leaves where this
// gives 0).
fn blend_glow(in: VsOut, dx: vec2<f32>, dy: vec2<f32>, m: Material) -> f32 {
    let rec = records[in.record];
    let kind = blend_class();
    if (!BLEND_DIFFUSE && kind == 0u && (rec.flags.x & FLAG_PORTAL_EFFECT) != 0u) {
        let portal_aa = max(length(abs(dx) + abs(dy)) * 2.0 * PORTAL_SURFACE_SCALE, 0.001);
        return max(portal_surface(rec, in.uv, portal_aa).glow, 0.0);
    }
    var a = 0.0;
    if (rec.emissive.w > 0.0) {
        if (kind == FLAG_PBR) {
            // Dry PBR has no avatar coating, emissive mask or rez effect.
            // Its glow uses exactly the emissive colour already sampled.
            a = max(m.emissive.r, max(m.emissive.g, m.emissive.b)) * rec.emissive.w;
        } else if (!BLEND_DIFFUSE && kind == 0u && (rec.flags.x & FLAG_PBR) != 0u) {
            if (rec.legacy.w >= 0.0) {
                let e = rec.emissive.rgb * srgb_to_linear(sample_tex(rec.tex.w, in.uv_e).rgb);
                a = max(e.r, max(e.g, e.b)) * rec.emissive.w;
            }
        } else if ((rec.flags.x & FLAG_PBR) == 0u) {
            // Simplified glTF has no emissive glow, even with TE glow set.
            a = blend_sample(rec.tex.x, in.uv, dx, dy).a * rec.emissive.w;
        }
    }
    return max(max(a, rez_glow(rec, in)), 0.0);
}

// What the pass of the blended faces draws, of the fragments that take no
// slot, the haze of each pixel: their light, summed, each for what it
// stops (rgb), and their glow, summed (a); and what they stop, summed (a),
// under the nearest and the farthest of them, the greatest of their places
// and of the reverse of their places (r, g).
struct BlendOnce {
    @location(0) haze: vec4<f32>,
    @location(1) range: vec4<f32>,
};

// The one pass of the blended faces. The depth test comes first (`force`):
// only what the opaque scene leaves visible is lit and filed.
@fragment
@early_depth_test(force)
fn fs_blend_once(in: VsOut, @builtin(front_facing) front: bool) -> BlendOnce {
    // No depth write. Zero leaves both targets untouched (sums and
    // non-negative maxima). Keep any contact in range.z. At the three
    // marked exits, colour and glow are hidden or already stored. Only
    // NVIDIA Vulkan may skip both zero writes when there is no contact
    // to keep (renderer.rs, BLEND_WRITES_DEPTH).
    var out: BlendOnce;
    out.haze = vec4<f32>(0.0);
    out.range = vec4<f32>(0.0);
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    if (blend_class() == 0u) {
        rez_fw = fwidth(in.world_pos);
    }
    let rec = records[in.record];
    // (the batch mixes material sidedness)
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        discard;
        return out;
    }
    // its material and its alpha, as fs_blend: an empty texel, which most
    // are, leaves here unless it may glare or glow
    let portal = !BLEND_DIFFUSE && blend_class() == 0u && (rec.flags.x & FLAG_PORTAL_EFFECT) != 0u;
    var m: Material;
    var a: f32;
    var glare = false;
    var contact_only = false;
    let rez = rez_alpha(rec, in);
    if (portal) {
        let portal_aa = max(length(abs(dx) + abs(dy)) * 2.0 * PORTAL_SURFACE_SCALE, 0.001);
        a = portal_surface(rec, in.uv, portal_aa).alpha;
        if (blend_order.contact != 0u && !(length((in.uv * 2.0 - vec2<f32>(1.0)) * PORTAL_SURFACE_SCALE) > 1.0)) {
            out.range.z = in.clip.z;
        }
    } else {
        m = eval_material(in, front);
        if (blend_order.contact != 0u && !(blend_raw_alpha < DEPTH_CONTACT_ALPHA)) {
            out.range.z = in.clip.z;
        }
        if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && m.color.a < rec.params.w) {
            if (out.range.z == 0.0) {
                return out;
            }
            contact_only = true;
        }
        a = m.color.a * rez;
        glare = !BLEND_DIFFUSE && m.color.a < 0.004 && legacy_may_glare(rec, m, in.world_pos, in.clip.xy);
    }
    var a8 = u32(clamp(a, 0.0, 1.0) * 255.0 + 0.5);
    let shows = (a >= 0.004 && a8 != 0u) || glare;
    // its glow (LLDrawPoolAlpha's emissives): what is in front of it dims
    // it, its own alpha does not
    var glow = 0.0;
    if (!contact_only && (rec.emissive.w > 0.0 || (rec.rez.y & 0xffu) != 0u || portal)) {
        glow = blend_finite1(blend_glow(in, dx, dy, m));
    }
    let glow8 = blend_glow_pack(glow);
    if (!shows) {
        if (glow8 == 0u) {
            if (out.range.z == 0.0) {
                return out;
            }
            contact_only = true;
        }
        // (a glow alone: it stops nothing)
        a8 = 0u;
    }
    // Water hides the contact as well as glow and colour. Test it
    // before returning a contact or reading the pixel's list.
    if (!portal && WATER_CLIP != 0u && !water_clip_camera_under()) {
        if ((WATER_CLIP == 1u) != water_clip_above(in.world_pos)) {
            return BlendOnce();
        }
    }
    if (contact_only) {
        return out;
    }
    let pixel = blend_pixel(in.clip);
    let head = pixel * 4u;
    let place = blend_place(rec, in.clip.z);
    let key = place << 8u;
    // Ignore the count under the cut, including on an exact depth tie.
    let prior = atomicLoad(&blend_front[head + BLEND_HEAD_CUT]);
    // Rank zero at the depth floor writes no cut. Higher ranks in
    // this bin reject depths below 2^-31 after the first cut of one
    // of them, including on a rank tie.
    let latched = prior >= 256u && (prior & 255u) != 0u;
    if (place < (prior >> 8u) || (prior < 2048u && latched && in.clip.z < bitcast<f32>(96u << 23u))) {
        // under the cut: nothing of it shows
        // BLEND_SKIP_STORED
        return out;
    }
    // its light: its colour by the alpha its lighting gives it, which is
    // what it covers too (the glare of a legacy material adds to it)
    var light = vec3<f32>(0.0);
    if (shows) {
        if (portal) {
            let portal_aa = max(length(abs(dx) + abs(dy)) * 2.0 * PORTAL_SURFACE_SCALE, 0.001);
            let surface = portal_surface(rec, in.uv, portal_aa);
            light = rain_veiled(apply_fog(surface.color * frame.sky_cloud_pd2.w, in.world_pos), in.world_pos, true) * surface.alpha;
        } else {
            let c = shade_material(in, m).color;
            let lit = clamp(c.a * rez, 0.0, 1.0);
            light = rain_veiled(c.rgb, in.world_pos, false) * lit;
            a8 = u32(lit * 255.0 + 0.5);
        }
    }
    light = blend_finite(light);
    let cover = f32(a8) / 255.0;
    if (shows && 1.0 - cover < BLEND_CULL && atomicLoad(&blend_front[head + BLEND_HEAD_CUT]) < key) {
        // opaque: it hides all that lies under it
        // An opaque contact can publish its depth at the next cut:
        // zero marks it until then. Otherwise memoise one. With one
        // slot no stack can raise this cut. In the first depth bin
        // carry only whether the floor already rejected fragments.
        let memo = select(latched, !(out.range.z > 0.0), key >= 2048u);
        atomicMax(&blend_front[head + BLEND_HEAD_CUT], key | u32(memo));
    }
    // of the front: one that shows enough or glows (a halo is a glow with
    // next to no alpha). Its slot is that of its rank of arrival: one of
    // the pixel's own, then of its pages.
    if ((shows && a8 > max(blend_order.faint, BLEND_FAINT)) || glow8 > BLEND_FAINT_GLOW) {
        let rank = atomicAdd(&blend_front[head + BLEND_HEAD_COUNT], 1u) & BLEND_COUNT_MASK;
        // (a place of 0 is a slot of a page that no fragment took)
        let filed = max(key | a8, 1u);
        if (rank < BLEND_SLOTS) {
            let at = blend_slot(pixel, rank);
            if (glow8 != 0u) {
                if (rank < 4u) {
                    atomicOr(&blend_front[head + BLEND_HEAD_GLOWS], glow8 << (8u * rank));
                } else {
                    atomicOr(&blend_front[head + BLEND_HEAD_COUNT], glow8 << (8u * rank - 16u));
                }
            }
            atomicStore(&blend_front[at + blend_slot_light(rank)], blend_pack(light));
            atomicStore(&blend_front[at], filed);
            // BLEND_SKIP_STORED
            return out;
        }
        let page = blend_page(head, rank / BLEND_SLOTS - 1u, rank % BLEND_SLOTS == 0u);
        if (page != 0u) {
            let slot = rank % BLEND_SLOTS;
            if (glow8 != 0u) {
                atomicOr(&blend_front[page + BLEND_PAGE_GLOWS + (slot >> 2u)], glow8 << (8u * (slot & 3u)));
            }
            atomicStore(&blend_front[page + BLEND_PAGE_LIGHTS + slot], blend_pack(light));
            atomicStore(&blend_front[page + slot], filed);
            // BLEND_SKIP_STORED
            return out;
        }
        // (no page was left for it: of the haze, as the faint ones)
    }
    // of the haze: its light for what it stops (the pass over the screen
    // dims it by the front), its glow; what it stops, and where it lies
    // and the reverse of it, of which the blend keeps the greatest
    let stops = blend_stops(cover);
    // (one that covers nothing adds its light as it is)
    var share = 1.0;
    if (a8 != 0u) {
        share = stops / cover;
    }
    // (no more than the target holds: past it the sum would be infinite)
    out.haze = vec4<f32>(min(light * share, vec3<f32>(HDR_MAX)), select(0.0, glow, glow8 != 0u));
    out.range = vec4<f32>(f32(place >> blend_order.shift), f32((0x00ffffffu - place) >> blend_order.shift), out.range.z, stops);
    return out;
}

// Keep the multiplication order of the scalar walk, including across
// pages: rounding at BLEND_CULL can change the depth we write.
fn blend_through_six(t: f32, a: vec4<u32>, b: vec2<u32>) -> f32 {
    let ta = 1.0 - vec4<f32>(a & vec4<u32>(255u)) / 255.0;
    let tb = 1.0 - vec2<f32>(b & vec2<u32>(255u)) / 255.0;
    return t * ta.x * ta.y * ta.z * ta.w * tb.x * tb.y;
}

// The cut of a pixel with pages, raised from `cut` to where its fragments
// let nothing through (`fs_blend_cut`): those of its own slots and of its
// newest pages. (Of a pixel with more pages than that, some of its
// fragments only: its cut is then no nearer than it should be.)
fn blend_cut_deep(pixel: u32, head: u32, cut: u32) -> u32 {
    // the places of its fragments, and what they let through together
    // Seven sorted runs of six. Keep each run's leader in a vector,
    // the other five keys and a zero terminator in consecutive words.
    var keys: array<u32, 42>;
    var lower = vec4<u32>(0u);
    var upper = vec4<u32>(0u);
    var word = atomicLoad(&blend_front[head + BLEND_HEAD_PAGE]);
    let have = min(word >> BLEND_LINK_BITS, BLEND_PAGES);
    let n = (have + 1u) * BLEND_SLOTS;
    var through = 1.0;
    // Issue all six loads and the link together. Empty page slots have
    // key zero: they transmit one and sort after every real fragment.
    for (var b = 0u; b <= have; b++) {
        var at = blend_slot(pixel, 0u);
        var extra = blend_slot(pixel, 4u);
        if (b != 0u) {
            // A concurrent deposit can publish the head before its next link.
            // Keep the earlier cut instead of treating the pool count as a key.
            if (word == 0u) { return cut; }
            at = blend_page_at(word & BLEND_LINK_MASK);
            extra = at + 4u;
            word = atomicLoad(&blend_front[at + BLEND_PAGE_NEXT]);
        }
        let a = vec4<u32>(atomicLoad(&blend_front[at]), atomicLoad(&blend_front[at + 1u]),
                          atomicLoad(&blend_front[at + 2u]), atomicLoad(&blend_front[at + 3u]));
        let z = vec2<u32>(atomicLoad(&blend_front[extra]), atomicLoad(&blend_front[extra + 1u]));
        let six = blend_sort_six(a, z);
        if (b < 4u) {
            lower[b] = six[0].x;
        } else {
            upper[b - 4u] = six[0].x;
        }
        let offset = b * BLEND_SLOTS;
        keys[offset] = six[0].y;
        keys[offset + 1u] = six[0].z;
        keys[offset + 2u] = six[1].x;
        keys[offset + 3u] = six[1].y;
        keys[offset + 4u] = six[1].z;
        keys[offset + 5u] = 0u;
        through = blend_through_six(through, a, z);
    }
    if (through >= BLEND_CULL) {
        return cut;
    }
    var t = 1.0;
    // Three bits per run index the next key (at most six removals).
    var cursors = 0u;
    for (var left = n; left > 0u; left--) {
        let lanes = max(lower, upper);
        let pair = max(lanes.xy, lanes.zw);
        let best = max(pair.x, pair.y);
        if ((best & 0xffffff00u) <= cut) { return cut; }
        // Equal keys can head several runs. Advance only one of them.
        let side = select(1u, 0u, pair.x == best);
        let lane = select(side + 2u, side, lanes[side] == best);
        let run = select(lane + 4u, lane, lower[lane] == best);
        let shift = run * 3u;
        let next = keys[run * BLEND_SLOTS + ((cursors >> shift) & 7u)];
        cursors += 1u << shift;
        lower = select(lower, vec4<u32>(next), vec4<u32>(run) == vec4<u32>(0u, 1u, 2u, 3u));
        upper = select(upper, vec4<u32>(next), vec4<u32>(run) == vec4<u32>(4u, 5u, 6u, 7u));
        t *= 1.0 - f32(best & 0xffu) / 255.0;
        if (t < BLEND_CULL) {
            return best & 0xffffff00u;
        }
    }
    return cut;
}

// The far end of a place (`blend_place`), also for a deferred cut.
fn blend_cut_depth(cut: u32) -> f32 {
    return bitcast<f32>((((cut >> 19u) + 96u) << 23u) | (((cut >> 3u) & 0xffffu) << 7u));
}

// The cut of each pixel into the depth of the pass, between runs of blended
// faces: raised to where the fragments filed so far let nothing through,
// then written as a depth, so that the fragments of the next runs that lie
// under it are left out by the depth test, before their shader. (A
// fragment that leaves in its shader keeps its place among those the
// device lights together; one the depth test leaves out gives it up.) No
// fragment of a face is lit meanwhile: the slots of a pixel are all
// written.
@fragment
fn fs_blend_cut(@builtin(position) clip: vec4<f32>) -> @builtin(frag_depth) f32 {
    let pixel = blend_pixel(clip);
    let head = pixel * 4u;
    let count = atomicLoad(&blend_front[head + BLEND_HEAD_COUNT]) & BLEND_COUNT_MASK;
    if (count == 0u) {
        discard;
        return 0.0;
    }
    let previous = atomicLoad(&blend_front[head + BLEND_HEAD_CUT]);
    // The full memo byte is needed even on a very deep stack.
    // After the prefix restore any deferred cut. Greater ignores
    // a duplicate depth already written by a previous cut.
    if (count == (previous & 255u) || (count <= 1u && previous == 0u)) {
        if (blend_order.contact == 0u && previous >= 256u) {
            return blend_cut_depth(previous >> 8u);
        }
        discard;
        return 0.0;
    }
    let was = previous & 0xffffff00u;
    var cut = was;
    var link = 0u;
    if (count > BLEND_SLOTS) {
        link = atomicLoad(&blend_front[head + BLEND_HEAD_PAGE]);
    }
    if ((link >> BLEND_LINK_BITS) > 1u) {
        cut = blend_cut_deep(pixel, head, cut);
    } else if (count > 1u) {
        // the places of its fragments, and what they let through together
        let at = blend_slot(pixel, 0u);
        var a = vec4<u32>(atomicLoad(&blend_front[at]), atomicLoad(&blend_front[at + 1u]), 0u, 0u);
        var b = vec2<u32>(0u);
        if (count > 2u) { a.z = atomicLoad(&blend_front[at + 2u]); }
        if (count > 3u) { a.w = atomicLoad(&blend_front[at + 3u]); }
        if (count > 4u) {
            let extra = blend_slot(pixel, 4u);
            b.x = atomicLoad(&blend_front[extra]);
            if (count > 5u) { b.y = atomicLoad(&blend_front[extra + 1u]); }
        }
        var through = blend_through_six(1.0, a, b);
        var slots = min(count, BLEND_SLOTS);
        var x = vec4<u32>(0u);
        var y = vec2<u32>(0u);
        if ((link >> BLEND_LINK_BITS) != 0u) {
            let page = blend_page_at(link & BLEND_LINK_MASK);
            x = vec4<u32>(atomicLoad(&blend_front[page]), atomicLoad(&blend_front[page + 1u]),
                          atomicLoad(&blend_front[page + 2u]), atomicLoad(&blend_front[page + 3u]));
            y = vec2<u32>(atomicLoad(&blend_front[page + 4u]), atomicLoad(&blend_front[page + 5u]));
            through = blend_through_six(through, x, y);
            slots = 2u * BLEND_SLOTS;
        }
        if (through < BLEND_CULL) {
            // from the nearest, until they let nothing through: all that
            // lies under the last of them is hidden
            let sorted = blend_sort_six(a, b);
            var top = vec4<u32>(sorted[0], sorted[1].x);
            var mid = vec4<u32>(sorted[1].yz, 0u, 0u);
            var low = vec4<u32>(0u);
            if ((link >> BLEND_LINK_BITS) != 0u) {
                let twelve = blend_merge_six(sorted, blend_sort_six(x, y));
                top = twelve[0];
                mid = twelve[1];
                low = twelve[2];
            }
            var t = 1.0;
            for (var step = 0u; step < slots; step++) {
                let best = top.x;
                if ((best & 0xffffff00u) <= cut) { break; }
                top = vec4<u32>(top.yzw, mid.x);
                mid = vec4<u32>(mid.yzw, low.x);
                low = vec4<u32>(low.yzw, 0u);
                t *= 1.0 - f32(best & 0xffu) / 255.0;
                if (t < BLEND_CULL) {
                    cut = max(cut, best & 0xffffff00u);
                    break;
                }
            }
        }
    }
    // Saturate, never wrap: a longer stack always gets a fresh scan.
    // A stack can extinguish all light with every alpha below 1/2.
    // Keep the colour cut in full. Until the last rigged face, only a
    // proven contact can raise hardware depth, and only to its far edge.
    let hardware = select(0u, was, (previous & 255u) == 0u && was >= 2048u);
    let saved = cut | min(count, 255u);
    if (saved != previous) {
        atomicMax(&blend_front[head + BLEND_HEAD_CUT], saved);
    }
    cut = select(cut, hardware, blend_order.contact != 0u) >> 8u;
    if (cut == 0u) {
        discard;
        return 0.0;
    }
    return blend_cut_depth(cut);
}

// What a layer that stops `stops` in all lets out of the part of its depth
// from `x0` to `x1` (of 0 to 1), for each neper it stops: the sum of
// exp(-stops x) over it.
fn blend_slab(stops: f32, x0: f32, x1: f32) -> f32 {
    if (stops > 1.0e-4) {
        return (exp(-stops * x0) - exp(-stops * x1)) / stops;
    }
    return x1 - x0;
}

// The blended fragments of a pixel, composed: the light of its front and
// of its haze, each dimmed by what is before it; their glow, dimmed the
// same; and what they let through together.
struct BlendPixel {
    light: vec3<f32>,
    glow: f32,
    through: f32,
};

// A word of the fronts.
fn blend_word(at: u32) -> u32 {
    return blend_front_r[at >> 2u][at & 3u];
}

// A fragment of a pixel by its code: the slot it has of the pixel's own
// (under `BLEND_SLOTS`), or the word of its place in a page. Its place and
// alpha, its light (`lit`), the byte of its glow.
fn blend_kept(pixel: u32, code: u32, lit: bool) -> vec3<u32> {
    var at = code;
    var light_at = 0u;
    var glow_at = 0u;
    var shift = 0u;
    if (code < BLEND_SLOTS) {
        at = blend_slot(pixel, code);
        light_at = at + blend_slot_light(code);
        glow_at = pixel * 4u + BLEND_HEAD_GLOWS;
        shift = 8u * code;
        if (code >= 4u) {
            glow_at = pixel * 4u + BLEND_HEAD_COUNT;
            shift = 8u * code - 16u;
        }
    } else {
        let slot = (code - blend_order.pool) & (BLEND_PAGE_WORDS - 1u);
        let page = code - slot;
        light_at = page + BLEND_PAGE_LIGHTS + slot;
        glow_at = page + BLEND_PAGE_GLOWS + (slot >> 2u);
        shift = 8u * (slot & 3u);
    }
    var packed = 0u;
    if (lit) {
        packed = blend_word(light_at);
    }
    return vec3<u32>(blend_word(at), packed, (blend_word(glow_at) >> shift) & 0xffu);
}

// The fragments of a pixel that has some, composed with its haze `mixed`
// (`blend_compose`, with the `range` of the haze). The nearest of them, as
// many as the view keeps
// (`most`), each in its place; the others are the tail of the pixel, one
// layer behind those and the haze in which they are mixed: their light,
// each for what it stops, and what they stop in all. Which are kept is
// read here, a pixel at a time, from all of them: the same whatever order
// they came in. Only fronts that may need pages or a tail take this path.
fn blend_walk(pixel: u32, head: vec4<u32>, mixed: vec4<f32>, range: vec4<f32>, lit: bool) -> BlendPixel {
    let pixels = blend_order.width * blend_order.height;
    let most = clamp(blend_order.most, 1u, BLEND_MOST);
    // With no tail, each run is a page, with one base address per run.
    // Otherwise keep the selected keys in fixed slots. Each run tracks
    // its farthest key. Only the run that lost a key needs a new minimum.
    // Every replacement reuses the evicted key's index. On a depth tie
    // that index still breaks ties in exactly the insertion sort's order.
    var sorted: array<u32, 42>;
    var codes: array<u32, 42>;
    var n = 0u;
    var tail_light = vec3<f32>(0.0);
    var tail_glow = 0.0;
    var tail_stops = 0.0;
    // the cut of the pixel: a fragment under it is hidden
    let under = head.y >> 8u;
    let own = min(head.x & BLEND_COUNT_MASK, BLEND_SLOTS);
    let k = blend_front_r[pixels + pixel];
    var l = vec4<u32>(0u);
    if (lit) {
        l = blend_front_r[3u * pixels + pixel];
    }
    var more = vec4<u32>(0u);
    if (own > 4u) {
        more = blend_front_r[2u * pixels + pixel];
    }
    // Only the covers survive the sort. Keep their six bytes in two
    // words rather than keeping all the original places live.
    let alpha = vec2<u32>((k.x & 255u) | ((k.y & 255u) << 8u) |
                          ((k.z & 255u) << 16u) | (k.w << 24u),
                          (more.x & 255u) | (more.y << 8u));
    let glows = vec2<u32>(head.z, head.x >> 16u);
    // its own slots, then its pages from the newest
    var link = head.w;
    let have = link >> BLEND_LINK_BITS;
    let merge_runs = have != 0u && (have + 1u) * BLEND_SLOTS <= most;
    var lower = vec4<u32>(0u);
    var upper = vec4<u32>(0u);
    for (var g = 0u; g <= have; g++) {
        var a = k;
        var b = more.xy;
        var base = 0u;
        var slots = own;
        if (g != 0u) {
            let page = blend_page_at(link & BLEND_LINK_MASK);
            let p0 = blend_front_r[page >> 2u];
            let p1 = blend_front_r[(page >> 2u) + 1u];
            a = p0;
            b = p1.xy;
            base = page;
            slots = BLEND_SLOTS;
            link = blend_front_r[(page >> 2u) + 3u].z;
        }
        if (merge_runs) {
            // The run index above a one-based slot breaks ties in
            // reverse visit order. A hole sorts after any actual key.
            let prefix = g << 3u;
            let x = (a & vec4<u32>(0xffffff00u)) | vec4<u32>(prefix) | vec4<u32>(1u, 2u, 3u, 4u);
            let y = (b & vec2<u32>(0xffffff00u)) | vec2<u32>(prefix) | vec2<u32>(5u, 6u);
            let six = blend_sort_six(select(vec4<u32>(0u), x, a != vec4<u32>(0u)),
                                     select(vec2<u32>(0u), y, b != vec2<u32>(0u)));
            codes[g] = base;
            if (g < 4u) {
                lower[g] = six[0].x;
            } else {
                upper[g - 4u] = six[0].x;
            }
            sorted[n] = six[0].y;
            sorted[n + 1u] = six[0].z;
            sorted[n + 2u] = six[1].x;
            sorted[n + 3u] = six[1].y;
            sorted[n + 4u] = six[1].z;
            sorted[n + 5u] = 0u;
            n += BLEND_SLOTS;
            continue;
        }
        var keys = array<u32, 6>(a.x, a.y, a.z, a.w, b.x, b.y);
        for (var i = 0u; i < slots; i++) {
            let key = keys[i];
            let place = key >> 8u;
            // (a slot no fragment took has no place)
            if (key == 0u || place < under) {
                continue;
            }
            var j = n;
            if (n == most) {
                // one more than are kept: the farthest of them all is of
                // the tail, this one or the last of those kept
                var left = base + i;
                j = 64u;
                let lanes = max(lower, upper);
                let pair = max(lanes.xy, lanes.zw);
                let farthest = 0u - max(pair.x, pair.y);
                if (place > (farthest >> 8u)) {
                    j = ((farthest >> 3u) & 7u) * BLEND_SLOTS + (farthest & 7u) - 1u;
                    left = codes[j];
                }
                let f = blend_kept(pixel, left, lit);
                let cover = f32(f.x & 0xffu) / 255.0;
                var share = 1.0;
                if (cover > 0.0) {
                    let stops = blend_stops(cover);
                    tail_stops += stops;
                    share = stops / cover;
                }
                tail_light += blend_unpack(f.y) * share;
                tail_glow += blend_glow_unpack(f.z);
                if (j == 64u) {
                    continue;
                }
            }
            codes[j] = base + i;
            // The one-based slot suffix increases with j, even across runs.
            let run = j / BLEND_SLOTS;
            let word = (place << 8u) | (run << 3u) | (1u + j % BLEND_SLOTS);
            sorted[j] = word;
            if (n < most) {
                n++;
                if (n != most && n % BLEND_SLOTS != 0u) { continue; }
            }
            // Negating each unsigned key reverses the order of the non-zero
            // keys. Zero stays zero, so a missing slot is never the minimum.
            let r = run * BLEND_SLOTS;
            let x = vec3<u32>(sorted[r], sorted[r + 1u], sorted[r + 2u]);
            let y = vec3<u32>(sorted[r + 3u], sorted[r + 4u], sorted[r + 5u]);
            let pair = max(vec3<u32>(0u) - x, vec3<u32>(0u) - y);
            let least = max(pair.x, max(pair.y, pair.z));
            if (run < 4u) {
                lower[run] = least;
            } else {
                upper[run - 4u] = least;
            }
        }
    }
    if (!merge_runs) {
        // The tail was mixed in visit order. Sort the survivors once,
        // reusing the two minimum vectors for the leaders of the runs.
        lower = vec4<u32>(0u);
        upper = lower;
        for (var base_slot = 0u; base_slot < n; base_slot += BLEND_SLOTS) {
            let run = base_slot / BLEND_SLOTS;
            let x = vec4<u32>(sorted[base_slot], sorted[base_slot + 1u], sorted[base_slot + 2u], sorted[base_slot + 3u]);
            let y = vec2<u32>(sorted[base_slot + 4u], sorted[base_slot + 5u]);
            let six = blend_sort_six(x, y);
            if (run < 4u) {
                lower[run] = six[0].x;
            } else {
                upper[run - 4u] = six[0].x;
            }
            sorted[base_slot] = six[0].y;
            sorted[base_slot + 1u] = six[0].z;
            sorted[base_slot + 2u] = six[1].x;
            sorted[base_slot + 3u] = six[1].y;
            sorted[base_slot + 4u] = six[1].z;
            sorted[base_slot + 5u] = 0u;
        }
    }
    // the haze: a layer from its nearest fragment to its farthest, in which
    // its fragments are mixed; it lets light out of its depth x as exp(-x)
    // (places: whole numbers under 2^24, which a float holds)
    // (the range of a pixel without a haze is all of them: it stops
    // nothing)
    let stops = range.w;
    let step = f32(1u << blend_order.shift);
    let near = (range.x + 1.0) * step - 1.0;
    let far = 16777216.0 - (range.y + 1.0) * step;
    let width = max(near - far, 1.0);
    var out: BlendPixel;
    out.light = vec3<f32>(0.0);
    out.glow = 0.0;
    var t = 1.0;
    // what the haze lets out of itself: the sum, over its depth x from 0
    // to 1, of exp(-stops x) by what the front before x lets through
    var shown = 0.0;
    var done = 0.0;
    // the fragments lying at one place, one or several on one another:
    // together they let `tie_t` through, their alphas sum to `tie_a`; they
    // share the light they stop together
    var tie_t = 1.0;
    var tie_a = 0.0;
    var sum = vec3<f32>(0.0);
    var glow = 0.0;
    // Three bits per run index the next key. The terminator replaces
    // the last leader, so there is no seventh read of any run.
    var cursors = 0u;
    let first = max(lower, upper);
    let front = max(first.xy, first.zw);
    var word = max(front.x, front.y);
    for (var i = 0u; i < n; i++) {
        let place = word >> 8u;
        if (word == 0u || place < under) { break; }
        let run = (word >> 3u) & 7u;
        let slot = (word & 7u) - 1u;
        let ix = select(run * BLEND_SLOTS + slot, run, merge_runs);
        let code = codes[ix] + select(0u, slot, merge_runs);
        let shift = run * 3u;
        let next = sorted[run * BLEND_SLOTS + ((cursors >> shift) & 7u)];
        cursors += 1u << shift;
        lower = select(lower, vec4<u32>(next), lower == vec4<u32>(word));
        upper = select(upper, vec4<u32>(next), upper == vec4<u32>(word));
        // the fragment: its alpha, its light, its glow
        var f: vec3<u32>;
        if (code < BLEND_SLOTS) {
            let lane = code & 3u;
            let block = code >> 2u;
            let light = select(l[lane], more.zw[code & 1u], block != 0u);
            f = vec3<u32>(alpha[block] >> (8u * lane), light, glows[block] >> (8u * lane));
        } else {
            f = blend_kept(pixel, code, lit);
        }
        let a = f32(f.x & 0xffu) / 255.0;
        tie_t *= 1.0 - a;
        tie_a += a;
        sum += blend_unpack(f.y);
        glow += blend_glow_unpack(f.z);
        // The next leader ends this depth if it is absent or at
        // another place. Stop at a cut before popping a further slot.
        let lanes = max(lower, upper);
        let pair = max(lanes.xy, lanes.zw);
        word = max(pair.x, pair.y);
        if (word == 0u || (word >> 8u) != place) {
            let upto = clamp((near - f32(place)) / width, 0.0, 1.0);
            shown += t * blend_slab(stops, done, upto);
            done = upto;
            let before = t * exp(-stops * upto);
            out.light += sum * (before * (1.0 - tie_t) / max(tie_a, 1.0e-6));
            out.glow += glow * before;
            t *= tie_t;
            if (t < BLEND_CULL) {
                // (nothing shows of what lies under them: the cut)
                break;
            }
            tie_t = 1.0;
            tie_a = 0.0;
            sum = vec3<f32>(0.0);
            glow = 0.0;
        }
    }
    shown += t * blend_slab(stops, done, 1.0);
    out.light += mixed.rgb * shown;
    // (the glows mixed with the haze: each dimmed by what is before it)
    out.glow += mixed.a * shown;
    // the tail: one layer behind all of them
    let through = t * exp(-stops);
    let tail_shown = through * blend_slab(tail_stops, 0.0, 1.0);
    out.light += tail_light * tail_shown;
    out.glow += tail_glow * tail_shown;
    out.through = through * exp(-tail_stops);
    return out;
}

// With at most one page the whole front fits in registers. The low
// bits break depth ties in the same order as blend_walk (last slot first).
// Use one-based indices so even place zero sorts above the stale slots.
fn blend_local(pixel: u32, head: vec4<u32>, count: u32, lit: bool, mixed: vec4<f32>, range: vec4<f32>, page: u32) -> BlendPixel {
    let pixels = blend_order.width * blend_order.height;
    let k = blend_front_r[pixels + pixel];
    var l = vec4<u32>(0u);
    if (lit) {
        l = blend_front_r[3u * pixels + pixel];
    }
    var more = vec4<u32>(0u);
    if (count > 4u) {
        more = blend_front_r[2u * pixels + pixel];
    }
    let first = vec4<u32>(1u, 2u, 3u, 4u);
    let last = vec2<u32>(5u, 6u);
    let a = select(vec4<u32>(0u), (k & vec4<u32>(0xffffff00u)) | first, first <= vec4<u32>(count));
    let b = select(vec2<u32>(0u), (more.xy & vec2<u32>(0xffffff00u)) | last, last <= vec2<u32>(count));
    let six = blend_sort_six(a, b);
    var top = vec4<u32>(six[0], six[1].x);
    var mid = vec4<u32>(six[1].yz, 0u, 0u);
    var low = vec4<u32>(0u);
    // A sorted word retains the index of its original slot. Keep
    // just the covers and glows, four bytes to a word, and the lights.
    // The middle group spans the pixel and the beginning of the page.
    var alpha = vec3<u32>((k.x & 255u) | ((k.y & 255u) << 8u) |
                          ((k.z & 255u) << 16u) | (k.w << 24u),
                          (more.x & 255u) | ((more.y & 255u) << 8u), 0u);
    var glows = vec3<u32>(head.z, head.x >> 16u, 0u);
    var center = vec4<u32>(more.zw, 0u, 0u);
    var end = vec4<u32>(0u);
    if (page != 0u) {
        let at = page >> 2u;
        let p0 = blend_front_r[at];
        let p1 = blend_front_r[at + 1u];
        let p2 = blend_front_r[at + 2u];
        let p3 = blend_front_r[at + 3u];
        alpha.y |= ((p0.x & 255u) << 16u) | (p0.y << 24u);
        alpha.z = (p0.z & 255u) | ((p0.w & 255u) << 8u) |
                  ((p1.x & 255u) << 16u) | (p1.y << 24u);
        glows.y |= p3.x << 16u;
        glows.z = (p3.x >> 16u) | (p3.y << 16u);
        center = vec4<u32>(more.zw, p1.zw);
        end = p2;
        // An empty slot has key zero even in a partly filed page.
        let x = select(vec4<u32>(0u), (p0 & vec4<u32>(0xffffff00u)) | vec4<u32>(7u, 8u, 9u, 10u), p0 != vec4<u32>(0u));
        let y = select(vec2<u32>(0u), (p1.xy & vec2<u32>(0xffffff00u)) | vec2<u32>(11u, 12u), p1.xy != vec2<u32>(0u));
        let twelve = blend_merge_six(six, blend_sort_six(x, y));
        top = twelve[0];
        mid = twelve[1];
        low = twelve[2];
    }
    let hazy = range.x + range.y != 0.0;
    let step = f32(1u << blend_order.shift);
    let near = (range.x + 1.0) * step - 1.0;
    let far = 16777216.0 - (range.y + 1.0) * step;
    let width = max(near - far, 1.0);
    var shown = 0.0;
    var done = 0.0;
    var out = BlendPixel(vec3<f32>(0.0), 0.0, 1.0);
    var tie_t = 1.0;
    var tie_a = 0.0;
    var sum = vec3<f32>(0.0);
    var glow = 0.0;
    for (var i = 0u; i < count; i++) {
        let word = top.x;
        if (word == 0u || (word >> 8u) < (head.y >> 8u)) { break; }
        let code = (word & 15u) - 1u;
        let block = code >> 2u;
        let lane = code & 3u;
        let light = select(select(l, center, block != 0u), end, block == 2u);
        let f = vec3<u32>(alpha[block] >> (8u * lane), light[lane], glows[block] >> (8u * lane));
        let cover = f32(f.x & 0xffu) / 255.0;
        tie_t *= 1.0 - cover;
        tie_a += cover;
        sum += blend_unpack(f.y);
        glow += blend_glow_unpack(f.z);
        top = vec4<u32>(top.yzw, mid.x);
        mid = vec4<u32>(mid.yzw, low.x);
        low = vec4<u32>(low.yzw, 0u);
        if (top.x == 0u || (top.x >> 8u) != (word >> 8u)) {
            var before = out.through;
            if (hazy) {
                let upto = clamp((near - f32(word >> 8u)) / width, 0.0, 1.0);
                shown += out.through * blend_slab(range.w, done, upto);
                done = upto;
                before *= exp(-range.w * upto);
            }
            out.light += sum * (before * (1.0 - tie_t) / max(tie_a, 1.0e-6));
            out.glow += glow * before;
            out.through *= tie_t;
            if (out.through < BLEND_CULL) { break; }
            tie_t = 1.0;
            tie_a = 0.0;
            sum = vec3<f32>(0.0);
            glow = 0.0;
        }
    }
    if (hazy) {
        shown += out.through * blend_slab(range.w, done, 1.0);
        out.light += mixed.rgb * shown;
        out.glow += mixed.a * shown;
        out.through *= exp(-range.w);
    }
    return out;
}

// The blended fragments of the pixel of `clip`, composed. `lit`: with their
// light (their glow alone otherwise).
fn blend_compose(clip: vec4<f32>, lit: bool) -> BlendPixel {
    let pixel = blend_pixel(clip);
    let head = blend_front_r[pixel];
    var out: BlendPixel;
    out.light = vec3<f32>(0.0);
    out.glow = 0.0;
    out.through = 1.0;
    // its haze: what it stops, between its nearest and its farthest
    // fragment (a pixel has one or the other, never the place 0 and the
    // nearest place at once)
    let range = textureLoad(blend_range, vec2<i32>(clip.xy), 0);
    let hazy = (range.x + range.y) != 0.0;
    let count = head.x & BLEND_COUNT_MASK;
    if (count == 0u && !hazy) {
        // no fragment in its front nor in its haze
        return out;
    }
    if (!lit && !hazy && (head.x >> 16u) == 0u && head.z == 0u && count <= BLEND_SLOTS) {
        // (nothing of it glows)
        return out;
    }
    // (the sums of many bright fragments may be more than their target
    // holds: infinite, which times nothing is not a number)
    var mixed = vec4<f32>(0.0);
    if (hazy) {
        let summed = textureLoad(blend_haze, vec2<i32>(clip.xy), 0);
        mixed = vec4<f32>(blend_finite(summed.rgb), blend_finite1(summed.a));
    }
    let stops = blend_finite1(range.w);
    let no_pages = head.w == 0u;
    let one_page = (head.w >> BLEND_LINK_BITS) == 1u;
    if (count == 0u && no_pages) {
        // Only haze: integrate it once, without fetching any slots.
        let shown = blend_slab(stops, 0.0, 1.0);
        out.light = mixed.rgb * shown;
        out.glow = mixed.a * shown;
        out.through = exp(-stops);
    } else if ((no_pages && min(count, BLEND_SLOTS) <= blend_order.most) ||
               (one_page && 2u * BLEND_SLOTS <= blend_order.most)) {
        // Even when the pool ran out, the page link says exactly how
        // many slots can be present. The rest are already in the haze.
        let page = select(0u, blend_page_at(head.w & BLEND_LINK_MASK), one_page);
        let slots = select(min(count, BLEND_SLOTS), 2u * BLEND_SLOTS, one_page);
        out = blend_local(pixel, head, slots, lit, mixed, vec4<f32>(range.xyz, stops), page);
    } else {
        out = blend_walk(pixel, head, mixed, vec4<f32>(range.xyz, stops), lit);
    }
    out.light = blend_finite(out.light);
    out.glow = blend_finite1(out.glow);
    out.through = select(clamp(out.through, 0.0, 1.0), 1.0, blend_nan(out.through));
    return out;
}

// The pass over the screen: the light of the blended fragments of a pixel
// over what is drawn so far, colour and glow, scaled by what they let
// through together (the pipeline's blend, from 1 - that in the alpha).
@fragment
fn fs_blend_over(@builtin(position) clip: vec4<f32>) -> @location(0) vec4<f32> {
    let composed = blend_compose(clip, true);
    if (composed.through >= 1.0 && all(composed.light <= vec3<f32>(0.0))) {
        discard;
    }
    return vec4<f32>(composed.light, 1.0 - composed.through);
}

// The glow of the blended fragments, added to that of the scene.
@fragment
fn fs_blend_glow(@builtin(position) clip: vec4<f32>) -> @location(0) vec4<f32> {
    let glow = blend_compose(clip, false).glow;
    if (glow <= 0.0) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, glow);
}

// Only the wide range stores depth at its native precision. The other
// formats and multisampled depth retain the geometry pass.
@fragment
fn fs_blend_contact(@builtin(position) clip: vec4<f32>) -> @builtin(frag_depth) f32 {
    let z = textureLoad(blend_range, vec2<i32>(clip.xy), 0).z;
    if (z <= 0.0) {
        discard;
        return 0.0;
    }
    return z;
}

// Glow amount into the scene alpha (additive, alpha channel only), drawn
// for faces with glow after the scene: emissiveF.glsl (texture alpha x TE
// glow, the face alpha is ignored: invisible faces still glow) and
// pbrglowF.glsl (max emissive component x glow). LL draws them with its
// usual culling: a face seen from behind adds nothing, or the far side of a
// translucent shell (hair, fur, an aura) would glow through its near side
// without being dimmed by it.
@fragment
fn fs_glow(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, glow_amount(in, front));
}

fn glow_amount(in: VsOut, front: bool) -> f32 {
    let portal_aa = max(length(fwidth(in.uv)) * 2.0 * PORTAL_SURFACE_SCALE, 0.001);
    if ((records[in.record].flags.x & FLAG_PORTAL_EFFECT) != 0u) {
        let surface = portal_surface(records[in.record], in.uv, portal_aa);
        if (surface.glow <= 0.0) { discard; }
        return surface.glow;
    }
    rez_fw = fwidth(in.world_pos);
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    if (edge_out(in.record, in.clip.xy)) { discard; }
    // a change of level of detail: each level glows over the pixels its
    // fade keeps, as its colour does (the scene lists the old level's
    // glowing faces too), so a lamp's glow holds steady through it. A
    // blended face shows its new level at once, and its glow with it.
    if ((rec.flags.x & FLAG_ALPHA_BLEND) == 0u) {
        lod_fade_clip(rec, in.clip.xy);
    }
    water_clip(in.world_pos);
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        discard;
    }
    let base = sample_tex(rec.tex.x, in.uv);
    var a: f32;
    if ((rec.flags.x & FLAG_PBR) != 0u) {
        if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && base.a * rec.base_color.a < rec.params.w) {
            discard;
        }
        a = 0.0;
        if (rec.legacy.w >= 0.0) {
            let e = rec.emissive.rgb * srgb_to_linear(sample_tex(rec.tex.w, in.uv_e).rgb);
            a = max(e.r, max(e.g, e.b)) * rec.emissive.w;
        }
    } else {
        a = base.a * rec.emissive.w;
    }
    a = max(a, rez_glow(rec, in));
    if (a <= 0.0) {
        discard;
    }
    return a;
}

// The light the face is here, into the mask the discs of the lens are drawn from
// (bokeh.wgsl). Only the faces that are lights are drawn (glowing, full bright,
// emissive, of a light prim: `DrawLists::lens_lights`). Red: how much of one it
// is, by what its texture lets through. Green, of an emissive one: how bright its
// own light is, since the sun on its edge is no light of its own. Blue, 1 over its
// distance along the view (m), which the lens focuses by: the depth of the image
// does not tell, a lamp of blended glass writes none and would be as far as what is
// behind it. Alpha, the same for a faint one in place of the blue: a lamp seen
// through it is where it is itself. (The nearest of each: `Max`.)
@fragment
fn fs_lens_light(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    if ((rec.flags.x & FLAG_PORTAL_EFFECT) != 0u) { discard; }
    portal_clip(rec, in.world_pos);
    if (edge_out(in.record, in.clip.xy)) { discard; }
    let blended = (rec.flags.x & FLAG_ALPHA_BLEND) != 0u;
    if (!blended) {
        lod_fade_clip(rec, in.clip.xy);
    }
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    let base = sample_tex(rec.tex.x, in.uv);
    let alpha = base.a * rec.base_color.a;
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && alpha < mask_cutoff(rec)) { discard; }
    let through = select(1.0, alpha, blended);
    var light = vec2<f32>(through, 0.0);
    if (rec.emissive.w <= 0.0 && (rec.flags.x & FLAG_FULLBRIGHT) == 0u) {
        // (a lamp post of one material shines by its bulb alone)
        var own = vec3<f32>(-1.0);
        if ((rec.flags.x & FLAG_PBR) != 0u) {
            if (rec.legacy.w >= 0.0 && any(rec.emissive.rgb > vec3<f32>(0.0))) {
                own = rec.emissive.rgb * srgb_to_linear(sample_tex(rec.tex.w, in.uv_e).rgb) * through;
            }
        } else if ((rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) {
            own = srgb_to_linear(base.rgb * rec.base_color.rgb) * base.a;
        }
        let most = max(own.r, max(own.g, own.b));
        if (most >= 0.0) {
            light = vec2<f32>(0.0, most);
        }
    }
    if (light.x + light.y <= 0.0) { discard; }
    let solid = through >= 0.5;
    return vec4<f32>(light, select(0.0, in.clip.w, solid), select(in.clip.w, 0.0, solid));
}

// Debug overlays ("Show transparency", wireframe): one flat
// translucent color per pipeline.
override debug_r: f32 = 1.0;
override debug_g: f32 = 0.0;
override debug_b: f32 = 0.0;
override debug_a: f32 = 0.35;

fn debug_flat_color(in: VsOut) -> vec4<f32> {
    portal_clip(records[in.record], in.world_pos);
    return vec4<f32>(debug_r, debug_g, debug_b, debug_a);
}

@fragment
fn fs_debug_flat(in: VsOut) -> @location(0) vec4<f32> {
    return debug_flat_color(in);
}

@fragment
fn fs_hud_debug(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    portal_clip(records[in.record], in.world_pos);
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    return vec4<f32>(debug_r, debug_g, debug_b, debug_a);
}

// One texel per 4 m ParcelOverlay cell. Explicit LOD and texel centres
// preserve ownership and the west/south boundary flags at any distance.
fn parcel_cell(rec: DrawRecord, cell: vec2<f32>) -> vec4<f32> {
    let clamped = clamp(cell, vec2<f32>(0.0), rec.uv_st.xy - vec2<f32>(1.0));
    return sample_tex_level(rec.tex.x, (clamped + vec2<f32>(0.5)) / rec.uv_st.xy, 0.0);
}

@fragment
fn fs_land_overlay(in: VsOut) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let local = (in.world_pos.xy - rec.model[3].xy) / 4.0;
    let width = max(vec2<f32>(0.0625 / 4.0), fwidth(local) * 0.6);
    let cell = min(floor(local), rec.uv_st.xy - vec2<f32>(1.0));
    let sample = parcel_cell(rec, cell);
    let byte = u32(round(sample.a * 255.0));
    if (rec.params.x < 0.5) {
        return vec4<f32>(sample.rgb, 0.3);
    }
    let owner = byte & 7u;
    if (owner == 0u || owner > 5u) { discard; }
    let within = local - cell;
    let east = u32(round(parcel_cell(rec, cell + vec2<f32>(1.0, 0.0)).a * 255.0));
    let north = u32(round(parcel_cell(rec, cell + vec2<f32>(0.0, 1.0)).a * 255.0));
    // LINE_WIDTH = 0.0625 m, on the inside of each parcel's boundary.
    let west_line = (byte & 64u) != 0u && within.x < width.x;
    let south_line = (byte & 128u) != 0u && within.y < width.y;
    let east_line = ((east & 64u) != 0u || cell.x >= rec.uv_st.x - 1.0) && within.x > 1.0 - width.x;
    let north_line = ((north & 128u) != 0u || cell.y >= rec.uv_st.y - 1.0) && within.y > 1.0 - width.y;
    if (!(west_line || south_line || east_line || north_line)) { discard; }
    return vec4<f32>(sample.rgb, 0.9);
}

// Selection coverage is a separate mask (the halo and the pulse). Keep
// masked texture holes but retain invisible faces for editing their TE.
fn selection_coverage(in: VsOut, keep_invisible: bool) {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u) {
        let alpha = sample_tex(rec.tex.x, in.uv).a * rec.base_color.a;
        if ((!keep_invisible || rec.base_color.a >= 0.004) && alpha < rec.params.w) { discard; }
    }
}

@fragment
fn fs_selection_mask(in: VsOut) -> @location(0) vec4<f32> {
    selection_coverage(in, true);
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

fn prim_outline_coverage(in: VsOut, front: bool, keep_invisible: bool) {
    if (!front && (records[in.record].flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    selection_coverage(in, keep_invisible);
}

@fragment
fn fs_prim_outline_root(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) u32 {
    prim_outline_coverage(in, front, false);
    return records[in.record].identity.y;
}

@fragment
fn fs_prim_outline_child(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) u32 {
    prim_outline_coverage(in, front, false);
    return records[in.record].identity.y | 0x80000000u;
}

@fragment
fn fs_prim_outline_transparent_root(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<u32> {
    prim_outline_coverage(in, front, true);
    return vec4<u32>(1u);
}

@fragment
fn fs_prim_outline_transparent_child(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<u32> {
    prim_outline_coverage(in, front, true);
    return vec4<u32>(2u);
}

// ------------------------------------------------- face-select pattern
// Port of LLPipeline::renderSelectedFaces / LLFace::renderSelected
// (indra/newview/pipeline.cpp, llface.cpp, originally LGPL 2.1) with the
// highlight shader (app_settings/shaders/class1/interface/highlightF.glsl):
// a face picked in Select face mode is drawn again with the face-select
// texture IMG_FACE_SELECT times (1, 1, 1, 0.5), alpha blended, at the
// face's own texture coordinates. `in.uv` is what the diffuse map reads
// (PBR: the base color map): repeats, offset and rotation of the texture
// entry or the base color's KHR transform, planar mapping and texture
// animation included, so the pattern is an alignment aid that moves with
// the Texture tab's values. The whole face is drawn, holes of an alpha
// mask and invisible faces included, as LL draws the face's triangles.
//
// Where it is blended: the world's pattern goes into the HDR scene with the
// debug overlays (`fs_selection_pattern_hdr`), before exposure, tone mapping
// and gamma, as LL's renderHighlights runs in renderGeomPostDeferred before
// renderFinalize; the HUDs' over the finished HUD image (`fs_selection_pattern`),
// as LL's HUDs are drawn after renderFinalize.
//
// Two visible differences, kept on purpose (better for the user):
// - rigged faces get the pattern too; LL draws nothing on them (the rigged
//   branch of LLFace::renderSelected is `#if 0`);
// - it follows texture animation on every face; LL's stays still on faces
//   large enough to animate through the texture matrix (MIN_TEX_ANIM_SIZE in
//   LLFace::getGeometryVolume), since renderSelected sets no texture matrix.
//
// The asset is fetched from the grid; frame.features[FEATURE_FACE_SELECT_SLOT] is its slot once
// loaded, 0 while it loads and offline. Meanwhile `face_select_standin`
// draws the pattern LL describes for it ("white squares with the rounded
// cross at the center", llface.cpp): per texture repeat, a white square
// frame along the tile's edges and a cross with rounded ends at its
// center, transparent elsewhere. It is drawn here, the asset is not
// bundled.

// Distance (tile units) from a capsule from -a to a of radius r.
fn capsule_distance(p: vec2<f32>, a: vec2<f32>, r: f32) -> f32 {
    let h = clamp(dot(p + a, 2.0 * a) / dot(2.0 * a, 2.0 * a), 0.0, 1.0);
    return length(p + a - 2.0 * a * h) - r;
}

// Coverage of the stand-in pattern at `uv`, one tile per texture repeat;
// `px` is the size of a pixel in tiles, for anti-aliasing and for fading
// to the pattern's mean coverage where the tiles shrink to a few pixels
// (what the texture's mip maps do).
fn face_select_standin(uv: vec2<f32>, px: f32) -> f32 {
    let p = fract(uv) - vec2<f32>(0.5);
    // the frame: a band of 0.035 tile along each edge (two at a seam)
    let edge = 0.5 - max(abs(p.x), abs(p.y));
    let frame_d = edge - 0.035;
    // the cross: two capsules 0.36 tile long, 0.06 thick
    let cross_d = min(capsule_distance(p, vec2<f32>(0.15, 0.0), 0.03), capsule_distance(p, vec2<f32>(0.0, 0.15), 0.03));
    let d = min(frame_d, cross_d);
    let w = max(px, 1e-5);
    let shape = clamp(0.5 - d / w, 0.0, 1.0);
    // (frame 4 x 0.035 x 0.93 + cross ~ 2 x 0.36 x 0.06: about 0.17)
    return mix(shape, 0.17, smoothstep(0.15, 0.5, px));
}

// The pattern's color and alpha: the loaded texture's sample, or the
// stand-in's coverage while no texture is loaded.
fn face_select_color(loaded: bool, texel: vec4<f32>, standin: f32) -> vec4<f32> {
    // highlight_selected_color (pipeline.cpp renderHighlights) times the
    // highlight program's diffuse color: white, half alpha
    let c = select(vec4<f32>(1.0, 1.0, 1.0, standin), texel, loaded);
    return vec4<f32>(c.rgb, c.a * 0.5);
}

// The pattern in linear color, straight alpha.
fn selection_pattern(in: VsOut, front: bool) -> vec4<f32> {
    // (sampled and differentiated before any discard)
    let slot = frame.features[FEATURE_FACE_SELECT_SLOT];
    let texel = sample_tex(slot, in.uv);
    let px = max(length(dpdx(in.uv)), length(dpdy(in.uv)));
    let standin = face_select_standin(in.uv, px);
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    // LL draws it with back faces culled (renderGeomPostDeferred's
    // LLGLEnable cull); a double-sided face shows it on both sides
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    let c = face_select_color(slot != 0u, texel, standin);
    if (c.a <= 0.002) { discard; }
    return c;
}

// The world's faces: blended into the HDR scene, before the post pass.
@fragment
fn fs_selection_pattern_hdr(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return selection_pattern(in, front);
}

// The HUDs' faces: blended over the finished HUD image.
@fragment
fn fs_selection_pattern(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = selection_pattern(in, front);
    var rgb = c.rgb;
    if (!HUD_SRGB_TARGET) { rgb = ll_linear_to_srgb(rgb); }
    return vec4<f32>(rgb, c.a);
}

// The poser's hovered part on the subject's skinned faces (Aurora's own):
// each vertex's share of skinning weight on the part's palette joints
// (`frame.part_joints`), graded across the mesh where the weights turn from
// one part to the next. The position is vs_main's, so the depth test
// against the scene matches.
struct PoserPartOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) part: f32,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) record: u32,
};

// The diffuse coordinates as vs_main gives them, texture animation included,
// for the part's alpha test.
fn poser_part_uv(rec: DrawRecord, in: VsIn) -> vec2<f32> {
    var st = face_st(in, rec);
    let animated = has_tex_anim(rec);
    if (animated) {
        st = tex_anim_st(st, rec, frame.anim_clock.zw);
    }
    if (animated && (rec.flags.x & FLAG_PBR) == 0u) {
        return vec2<f32>(st.x, 1.0 - st.y);
    }
    return te_uv(st, rec);
}

// What of a face the part shows and picks: an alpha-masked face as it is
// cut out; a blended one where it can be seen (a hair card's or a fishnet's
// clear texels are not the avatar); others whole.
const POSER_PART_BLEND_ALPHA: f32 = 0.1;
fn poser_part_texel_shown(rec: DrawRecord, uv: vec2<f32>, front: bool) -> bool {
    // Match the colour/depth passes: only double-sided materials show backs.
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { return false; }
    let masked = (rec.flags.x & FLAG_ALPHA_MASK) != 0u;
    let blended = (rec.flags.x & FLAG_ALPHA_BLEND) != 0u;
    if (!masked && !blended) {
        return true;
    }
    let alpha = sample_tex(rec.tex.x, uv).a * rec.base_color.a;
    if (masked && rec.base_color.a >= 0.004 && alpha < rec.params.w) {
        return false;
    }
    return !(blended && alpha < POSER_PART_BLEND_ALPHA);
}

fn in_poser_part(joint: u32) -> bool {
    let word = frame.part_joints[(joint >> 7u) & 1u][(joint >> 5u) & 3u];
    return joint < 256u && ((word >> (joint & 31u)) & 1u) != 0u;
}

@vertex
fn vs_part_mask(in: VsIn) -> PoserPartOut {
    let rec = records[in.instance];
    let model = eye_model(rec, in);
    let ep = model * vec4<f32>(vertex_position(rec, in), 1.0);
    var out: PoserPartOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.uv = poser_part_uv(rec, in);
    out.record = in.instance;
    out.part = 0.0;
    if ((rec.flags.x & FLAG_SKINNED) != 0u) {
        let w = in.weights;
        var share = 0.0;
        for (var k = 0u; k < 4u; k++) {
            if (w[k] > 0.0 && in_poser_part(source_joint(skin_binds[rec.flags.z + in.joints[k]].joint))) {
                share += w[k];
            }
        }
        out.part = share / max(w.x + w.y + w.z + w.w, 1e-4);
    }
    return out;
}

@fragment
fn fs_part_mask(in: PoserPartOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    portal_clip(records[in.record], in.world_pos);
    if (!poser_part_texel_shown(records[in.record], in.uv, front)) { discard; }
    // the part's share, eased so the tint fades where the weights pass to
    // the next part (Overlay::new_part); green: the subject is here
    return vec4<f32>(smoothstep(0.15, 0.85, in.part), 1.0, 0.0, 1.0);
}

// LiveMesh's Fit lab (fit_clip.rs), on vs_part_mask's posed vertices: the
// garment's outer surface (the front faces of a single-sided material, both
// sides of a double-sided one) as a depth of its own, and the
// body's visible pixels as a mask.
@fragment
fn fs_fit_garment(in: PoserPartOut, @builtin(front_facing) front: bool) {
    portal_clip(records[in.record], in.world_pos);
    // (a double-sided garment keeps both sides: its normals may face in)
    if (!poser_part_texel_shown(records[in.record], in.uv, front)) { discard; }
}

@fragment
fn fs_fit_body(in: PoserPartOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    portal_clip(records[in.record], in.world_pos);
    if (!poser_part_texel_shown(records[in.record], in.uv, front)) { discard; }
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

// The pick interpolates each part's summed skinning weights, as the mask
// interpolates its share. A flat joint ID makes the first vertex decide
// for the entire triangle and changes when a mesh reorders its indices.
struct PoserPickOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) parts_lo: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) record: u32,
    @location(4) parts_hi: vec4<f32>,
};

fn poser_pick_class(joint: u32) -> u32 {
    if (joint >= 256u) { return 0u; }
    let word = joint >> 3u;
    return (frame.part_classes[word >> 2u][word & 3u] >> ((joint & 7u) * 4u)) & 15u;
}

@vertex
fn vs_part_pick(in: VsIn) -> PoserPickOut {
    let rec = records[in.instance];
    let model = eye_model(rec, in);
    let ep = model * vec4<f32>(vertex_position(rec, in), 1.0);
    var out: PoserPickOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.world_pos = ep.xyz + frame.eye.xyz;
    out.uv = poser_part_uv(rec, in);
    out.record = in.instance;
    out.parts_lo = vec4<f32>(0.0);
    out.parts_hi = vec4<f32>(0.0);
    let total = dot(in.weights, vec4<f32>(1.0));
    if ((rec.flags.x & FLAG_SKINNED) != 0u && total > 1e-4) {
        for (var k = 0u; k < 4u; k++) {
            if (in.weights[k] <= 0.0) { continue; }
            let part_id = poser_pick_class(source_joint(skin_binds[rec.flags.z + in.joints[k]].joint));
            let part = select(0u, part_id, part_id <= 6u);
            let weight = in.weights[k] / total;
            // FXC cannot address a dynamic component of an output struct's
            // vector. Whole-vector additions keep the same per-part sums.
            out.parts_lo += select(vec4<f32>(0.0), vec4<f32>(weight), vec4<u32>(part) == vec4<u32>(0u, 1u, 2u, 3u));
            out.parts_hi += select(vec4<f32>(0.0), vec4<f32>(weight), vec4<u32>(part) == vec4<u32>(4u, 5u, 6u, 7u));
        }
    } else {
        // Unrigged accessories still win depth and occlude the body.
        out.parts_lo.x = 1.0;
    }
    return out;
}

@fragment
fn fs_part_pick(in: PoserPickOut, @builtin(front_facing) front: bool) -> @location(0) vec4<u32> {
    portal_clip(records[in.record], in.world_pos);
    if (!poser_part_texel_shown(records[in.record], in.uv, front)) { discard; }
    var best = 0u;
    var weight = in.parts_lo.x;
    for (var part = 1u; part <= 6u; part++) {
        var share = 0.0;
        if (part < 4u) { share = in.parts_lo[part]; }
        else { share = in.parts_hi[part - 4u]; }
        if (share > weight) { best = part; weight = share; }
    }
    return vec4<u32>(best, 0u, 0u, 0u);
}

// Glow suppression of a face LL draws in its alpha pool: the glow under it
// is scaled by (1 - its alpha) before it adds its own (fs_glow).
@fragment
fn fs_glow_suppress(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    portal_clip(records[in.record], in.world_pos);
    let rec = records[in.record];
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        discard;
    }
    let a = sample_tex(rec.tex.x, in.uv).a * rec.base_color.a;
    if (a <= 0.0) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, a);
}

// ---------------------------------------------- what is drawn under a pixel

// The faces of the view drawn once more through a camera narrowed to a
// clicked pixel (drawn_pick.rs): placed and posed by the same code as the
// scene, so a rigged mesh is found where it is shown.
struct PickOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // surface coordinates before the texture transform (a touch's ST)
    @location(1) st: vec2<f32>,
    @location(2) @interpolate(flat) record: u32,
    @location(3) world_pos: vec3<f32>,
    // depth and w of the surface itself: `clip` has the face's leads, which
    // say what is in front, not where it is (`pick_depth`)
    @location(4) surface: vec2<f32>,
};

// The depth of the point clicked (drawn_pick.rs places it from it).
fn pick_depth(in: PickOut) -> u32 {
    return bitcast<u32>(in.surface.x / in.surface.y);
}

@vertex
fn vs_pick(in: VsIn) -> PickOut {
    let rec = records[in.instance];
    let model = eye_model(rec, in);
    let ep = eye_vertex(rec, in, model, vec4<f32>(vertex_position(rec, in), 1.0));
    var out: PickOut;
    out.clip = eye_clip(rec, in, model, ep);
    out.surface = (frame.eye_view_proj * curve_eye(ep)).zw;
    let st = face_st(in, rec);
    out.st = st;
    out.uv = diffuse_uv(st, rec, frame.anim_clock.zw);
    out.record = in.instance;
    out.world_pos = ep.xyz + frame.eye.xyz;
    return out;
}

// Only fragments covering the 2 x 2 pick target need this test.
fn pick_clip(rec: DrawRecord, world_pos: vec3<f32>) {
    if (frame_soft().w != 0.0 && (rec.flags.w & FLAG_IGNORE_OBJECT_PICK) != 0u) {
        discard;
    }
    portal_clip(rec, world_pos);
}

// The transparency overlay shows full triangles, independent of alpha.
// LLViewerWindow::pickAsync / pickImmediate include them while debug alpha
// is shown, so camera focus must stop at that displayed surface too.
@fragment
fn fs_pick_overlay(in: PickOut) -> @location(0) vec4<u32> {
    pick_clip(records[in.record], in.world_pos);
    return vec4<u32>(in.record + 1u, pick_depth(in), bitcast<u32>(in.st.x), bitcast<u32>(in.st.y));
}

// LLToolPie::handleMouseDown's transparent pick includes object Mask holes.
// System avatar alpha layers keep their displayed cutouts: their hidden
// body triangles must not occlude a worn clicker.
@fragment
fn fs_pick_mask(in: PickOut) -> @location(0) vec4<u32> {
    let rec = records[in.record];
    if ((rec.flags.w & FLAG_OBJECT_MASK_PICK) == 0u) {
        discard;
    }
    pick_clip(rec, in.world_pos);
    return vec4<u32>(in.record + 1u, pick_depth(in), bitcast<u32>(in.st.x), bitcast<u32>(in.st.y));
}

// LLImageGL::updatePickMask (indra/llrender/llimagegl.cpp, LGPL 2.1).
const PICK_ALPHA_CUTOFF: f32 = 32.0 / 255.0;

// Mask keeps its displayed cutout. World Blend left picks use the legacy
// texture threshold; worn objects and right clicks keep their alpha policy.
@fragment
fn fs_pick(in: PickOut) -> @location(0) vec4<u32> {
    let rec = records[in.record];
    pick_clip(rec, in.world_pos);
    let world_left = WORLD_LEFT_PICK && (rec.flags.w & FLAG_WORLD_BLEND_PICK) != 0u;
    if (world_left && sample_tex(rec.tex.x, in.uv).a <= PICK_ALPHA_CUTOFF) {
        discard;
    }
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && !world_left) {
        // (the level the scene samples: each texel of the target is a
        // pixel of the screen)
        let a = sample_tex(rec.tex.x, in.uv).a * rec.base_color.a;
        if (a < rec.params.w) {
            discard;
        }
    }
    return vec4<u32>(in.record + 1u, pick_depth(in), bitcast<u32>(in.st.x), bitcast<u32>(in.st.y));
}

// LLToolCamera::handleMouseDown / LLImageGL::updatePickMask (LGPL 2.1):
// Alt-focus skips transparent texture holes, even on a scripted attachment.
// Test the texture's alpha, not its tint: a faint but solid glass pane is
// still a surface. Invisible TE faces are already absent from the draw lists.
@fragment
fn fs_pick_visible(in: PickOut) -> @location(0) vec4<u32> {
    let rec = records[in.record];
    pick_clip(rec, in.world_pos);
    // A legacy material in emissive mask mode stays a camera target on its
    // clear texels, whatever the face's alpha: LLVOVolume::
    // lineSegmentIntersect ignores texture alpha there, even on a
    // transparent face that is drawn blended (types.rs PICK_IGNORES_ALPHA).
    let terrain_pbr = (rec.flags.x & (FLAG_TERRAIN | FLAG_PBR)) == (FLAG_TERRAIN | FLAG_PBR);
    let hidden_texel = (rec.flags.w & FLAG_PICK_IGNORES_ALPHA) == 0u && sample_tex(select(rec.tex.x, 0u, terrain_pbr), in.uv).a <= PICK_ALPHA_CUTOFF;
    // An opaque glTF material ignores its base color alpha (FaceDraw::
    // fully_transparent): drawn, it stays a target.
    let gltf_opaque = (rec.flags.x & FLAG_PBR) != 0u && (rec.flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) == 0u;
    if (hidden_texel || (rec.base_color.a < 0.004 && !gltf_opaque)) {
        discard;
    }
    return vec4<u32>(in.record + 1u, pick_depth(in), bitcast<u32>(in.st.x), bitcast<u32>(in.st.y));
}

// ------------------------------------------------------------- shadow pass

struct ShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) record: u32,
    @location(2) world_pos: vec3<f32>,
};

struct ShadowParams {
    vp: mat4x4<f32>,
    anim_clock: vec4<u32>,  // the animation clocks, as Frame's
    // x: 1 for the rain prototype's shelter map; y: the shore map's lowest
    // height (f32 bits, fs_shore); z: 1 where a one-sided face casts from
    // its side turned to the light only (shadow_cull::path::SIDES); w: how
    // far a face with alpha is pushed away from the light, as a depth (f32
    // bits; 0 but in the sun's cascades: `layer_push`)
    kind: vec4<u32>,
};

@group(3) @binding(0) var<uniform> shadow_params: ShadowParams;
@group(3) @binding(1) var shadow_clamp: sampler;

// The opaque bins of the cascades need only a position (Second Life
// viewer, LLPipeline::renderShadow and shadowV.glsl). With no fragment
// stage a driver can drop the UV output, but it cannot know layer_push
// is always zero. Keep the world-space skin products, live morphs and
// matrix order of vs_shadow, even high above the region.
@vertex
fn vs_shadow_depth(
    @location(0) pos: vec3<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @builtin(instance_index) instance: u32,
    @builtin(vertex_index) vertex: u32,
) -> @builtin(position) vec4<f32> {
    let rec = records[instance];
    let in = VsIn(pos, vec4<f32>(), vec2<f32>(), joints, weights, instance, vertex);
    let model = skinned_model(rec, in);
    let wp = model * vec4<f32>(vertex_position(rec, in), 1.0);
    return shadow_params.vp * wp;
}

// How far, as a depth, a masked or blended face is drawn behind its place in
// the sun's cascades: the margins the shadow lookup had for every surface
// before it knew the receiver's plane (shadow_cull.rs `layer_push`), wider
// where the light comes in along the face. A thin layer lying on a surface,
// the foam of a sea on its sand or a lace on the skin, so casts nothing on
// what it lies on, as in the Second Life viewer (RenderShadowOffset and
// RenderShadowBias) and as the traced sun's rays leave it out (rt_view.wgsl
// `lying_on`).
fn layer_push(rec: DrawRecord, in: VsIn, model: mat4x4<f32>) -> f32 {
    if (shadow_params.kind.w == 0u || (rec.flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) == 0u) {
        return 0.0;
    }
    let vp = shadow_params.vp;
    let along = vec3<f32>(vp[0].z, vp[1].z, vp[2].z);
    let n = cofactor(model) * vertex_normal(rec, in, vec3<f32>(0.0));
    let facing = abs(dot(n, along)) * inverseSqrt(max(dot(n, n) * dot(along, along), 1e-30));
    return bitcast<f32>(shadow_params.kind.w) / max(facing, 0.1);
}

@vertex
fn vs_shadow(in: VsIn) -> ShadowOut {
    let rec = records[in.instance];
    let model = skinned_model(rec, in);
    let wp = world_vertex(rec, in);
    var out: ShadowOut;
    out.clip = shadow_params.vp * wp;
    out.clip.z += layer_push(rec, in, model);
    out.uv = diffuse_uv(face_st(in, rec), rec, shadow_params.anim_clock.zw);
    out.record = in.instance;
    out.world_pos = wp.xyz;
    return out;
}

// Whether a texel of a blended face casts in the shadow maps (a blended face
// that is also alpha-tested casts like a blended one): `tex_alpha` its
// texture's opacity, `alpha` that times the face's, `hole` where the
// chessboard of `fs_shadow` leaves a semi-transparent texel out. As
// LLPipeline::renderAlphaObjects (pipeline.cpp, LGPL 2.1) draws them, rigged
// or not:
// - shadowAlphaMaskF.glsl with ALPHA_BLEND_CUTOFF, the texture alpha first (a
//   pane under 0.598 casts nothing, its opaque frame does; nor do the nearly
//   clear parts of a hair's cards, which drew their whole shape on the face,
//   AV-2880), then times the face alpha: none under 0.05, dithered under 0.88;
// - glTF: pbrShadowAlphaBlendF.glsl, the same without the texture test;
// - the system avatar's own parts, the only skinned faces that are no
//   object's: dithered under 0.598, as avatarAlphaShadowF.glsl
//   (LLDrawPoolAvatar::renderShadow).
fn blend_casts(flags: vec4<u32>, tex_alpha: f32, alpha: f32, hole: bool) -> bool {
    let pbr = (flags.x & FLAG_PBR) != 0u;
    let system_avatar = (flags.x & FLAG_SKINNED) != 0u && (flags.w & FLAG_OBJECT_MASK_PICK) == 0u;
    if (!pbr && !system_avatar && tex_alpha < 0.598) { return false; }
    if (alpha < 0.05) { return false; }
    let cutoff = select(0.88, 0.598, system_avatar);
    return !hole || alpha >= cutoff;
}

// Transparent texels cast no shadow; semi-transparent texels take one texel
// of the shadow map in two, as the squares of a chessboard. The Second Life
// viewer takes one column in two and blurs its shadows on the screen; the
// filter of `cascade_shadow` leaves a quarter of such columns, seen as
// stripes in the shadow of a glass railing, and next to nothing of the
// squares. Opaque material modes ignore the texture alpha; blended faces
// follow `blend_casts`.
@fragment
fn fs_shadow(in: ShadowOut, @builtin(front_facing) front: bool) {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    // a change of level fades the shadow too, its dither still (the shadow
    // map's texels are filtered anyway)
    if (lod_fade_hides(rec, in.clip.xy, shadow_params.anim_clock.x, false)) { discard; }
    // the rain's shelter map, seen from straight above (+Y up on the map,
    // as on the ground: a face turned up keeps its winding, `front`): it
    // holds what is seen from above, so a face turned down that the scene
    // culls is left out. A ceiling whose roof is fully transparent (a
    // skybox's painted sky, its top not drawn at all) lets the snow fall
    // through it, as people asked; a visible roof, glass too, still keeps
    // it off (its top faces up). Kept both ways: a two-sided face (seen
    // from above whichever way it was modelled), and the faces with alpha,
    // masked or blended (the usual mode of a texture with alpha): a tree's
    // leaves are one-sided cards, half of them facing down, and without
    // them the cover under a tree broke into bare texels
    let both_ways = (rec.flags.x & (FLAG_DOUBLE_SIDED | FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) != 0u;
    if (shadow_params.kind.x == 1u && !both_ways && !front) { discard; }
    // the sun's, the moon's and the projectors' maps: a one-sided face
    // seen from behind casts nothing, as LLPipeline::renderShadow culls it
    // (GL_CULL_FACE; a double-sided material turns it off,
    // LLRenderPass::pushGLTFBatch): the light comes in through a dome or a
    // backdrop whose faces look inwards (#3895). `front` is the winding
    // the map sees, a mirrored face's included, as the rasterizer's cull
    // of the depth-only casters.
    if (shadow_params.kind.x == 0u && shadow_params.kind.z == 1u && !front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) { discard; }
    let tex_alpha = sample_tex_unbiased(rec.tex.x, in.uv).a;
    let alpha = tex_alpha * rec.base_color.a;
    // the rain's shelter map: any blended texel that is there at all keeps
    // the rain off (glass); masked ones as they cast
    if (shadow_params.kind.x == 1u && (rec.flags.x & FLAG_ALPHA_BLEND) != 0u) {
        if (alpha < 0.02) { discard; }
        return;
    }
    if ((rec.flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) != 0u) {
        if ((rec.flags.x & FLAG_ALPHA_BLEND) == 0u) {
            if (alpha < rec.params.w) { discard; }
        } else {
            let hole = ((u32(in.clip.x) + u32(in.clip.y)) % 2u) == 0u;
            if (!blend_casts(rec.flags, tex_alpha, alpha, hole)) { discard; }
        }
    }
}

// ------------------------------------------------------------- shore map
// The sea grid's shore map (water_shore.rs): the meshes standing in the
// water seen from straight below, through vs_shadow with the map's view.
// The view's near plane lies just under the water, so a solid that crosses
// the water is seen from inside: its first face is its top, turned up.
// Anything else is first seen by its underside, turned down. On the map's
// xy (+Y up, as the rain's shelter map) a face turned up keeps its
// winding: `front`. x the face's height over the map's lowest
// (`shadow_params.kind.y`, as bits), y 1 turned up (inside), 0 down.
// (Both faces drawn: a single-sided deck modelled facing up reads as
// inside a solid there, which holds the sea and calms it all the same.)
@fragment
fn fs_shore(in: ShadowOut, @builtin(front_facing) front: bool) -> @location(0) vec2<f32> {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    // what is not there stands for nothing: a masked texel under its cutoff,
    // a blended one nearly clear (glass stands in the water as any wall)
    if ((rec.flags.x & (FLAG_ALPHA_MASK | FLAG_ALPHA_BLEND)) != 0u) {
        let alpha = sample_tex_unbiased(rec.tex.x, in.uv).a * rec.base_color.a;
        let cutoff = select(0.02, rec.params.w, (rec.flags.x & FLAG_ALPHA_BLEND) == 0u);
        if (alpha < cutoff) { discard; }
    }
    return vec2<f32>(in.world_pos.z - bitcast<f32>(shadow_params.kind.y), select(0.0, 1.0, front));
}

// ------------------------------------------------------ the fog's walls
// Aurora Weather's fog flows (fog.rs `Flow`): the solid cells of a grid
// around the camera, drawn with `vs_shadow` from above and from two sides
// (each face is seen edge on from one of them at most): every texel of a
// face marks its cell with this drawing's stamp (times two, plus 1 for an
// opaque face: what stops the local lights' light in the fog too), so that
// no clear is needed between two of them. A texel transparent enough to let
// the light through lets the fog through; glass does not, but lets the
// light through.
struct FogVoxelGrid {
    origin: vec4<f32>,  // xyz the grid's corner (m), w a cell's side (m)
    dims: vec4<u32>,    // cells x, y, z; w this drawing's stamp
};

@group(3) @binding(2) var fog_voxels: texture_storage_3d<r32uint, write>;
@group(3) @binding(3) var<uniform> fog_voxel_grid: FogVoxelGrid;

@fragment
fn fs_fog_voxel(in: ShadowOut) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    let alpha = sample_tex_unbiased(rec.tex.x, in.uv).a * rec.base_color.a;
    if ((rec.flags.x & FLAG_ALPHA_BLEND) != 0u && alpha < 0.02) { discard; }
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && alpha < rec.params.w) { discard; }
    let c = (in.world_pos - fog_voxel_grid.origin.xyz) / fog_voxel_grid.origin.w;
    let dims = vec3<f32>(fog_voxel_grid.dims.xyz);
    if (any(c < vec3<f32>(0.0)) || any(c >= dims)) { discard; }
    let opaque = (rec.flags.x & FLAG_ALPHA_BLEND) == 0u || alpha >= 0.9;
    textureStore(fog_voxels, vec3<i32>(floor(c)), vec4<u32>(fog_voxel_grid.dims.w * 2u + select(0u, 1u, opaque), 0u, 0u, 0u));
    // (the target is a stand-in, discarded with the pass)
    return vec4<f32>(0.0);
}

// ---------------------------------------------------------- the canopy map
// Aurora Weather's debris (debris.rs): the shelter map's foliage (a foliage
// texture or a Linden tree, never a worn object) drawn from above again
// into a small target with a depth of its own, so that each texel keeps
// the top of the foliage over it: x 1 where there is foliage, y its top.
// Leaves start just under it, and fall through it to the floor below.
@fragment
fn fs_canopy(in: ShadowOut) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    if (!canopy_leafy(rec)) { discard; }
    let alpha = sample_tex_unbiased(rec.tex.x, in.uv).a * rec.base_color.a;
    if ((rec.flags.x & FLAG_ALPHA_BLEND) != 0u && alpha < 0.02) { discard; }
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && alpha < rec.params.w) { discard; }
    return vec4<f32>(1.0, in.world_pos.z, 0.0, 0.0);
}

// Foliage for the canopy map: the flag, never on a worn object nor a
// rigged mesh (hair on a mannequin).
fn canopy_leafy(rec: DrawRecord) -> bool {
    return (rec.identity.z & FOLIAGE_MARK) != 0u && (rec.flags.x & (FLAG_ANCHORED | FLAG_SKINNED)) == 0u;
}

// The floor under the foliage (debris_sim.wgsl `debris_floor`): the same
// casters without the foliage, depth only (the terrain with the shelter's
// own pipeline), the topmost of what is left.
@fragment
fn fs_canopy_floor(in: ShadowOut) {
    let rec = records[in.record];
    portal_clip(rec, in.world_pos);
    if (canopy_leafy(rec)) { discard; }
    let alpha = sample_tex_unbiased(rec.tex.x, in.uv).a * rec.base_color.a;
    if ((rec.flags.x & FLAG_ALPHA_BLEND) != 0u && alpha < 0.02) { discard; }
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && alpha < rec.params.w) { discard; }
}

// --------------------------------------------------------------- particles

const PART_EMISSIVE: u32 = 1u;
const PART_ADDITIVE: u32 = 2u;
const PART_AXIS: u32 = 4u;
const PART_FOLLOW_VELOCITY: u32 = 8u;
const PART_LINE: u32 = 16u;
const PART_RIBBON: u32 = 32u;
const PART_PILLAR: u32 = 64u;
const PART_DOT: u32 = 256u;

struct PartIn {
    @location(0) pos: vec3<f32>,
    @location(1) texture: u32,
    @location(2) size: vec2<f32>,
    @location(3) flags: u32,
    @location(4) color: vec4<f32>,
    @location(5) axis: vec3<f32>,
    @location(6) glow: f32,
    // PART_RIBBON: the parent's end of the segment
    @location(7) prev_pos: vec3<f32>,
    @location(8) prev_glow: f32,
    @location(9) prev_axis: vec3<f32>,
    @location(10) prev_color: vec4<f32>,
    @builtin(vertex_index) vi: u32,
};

struct PartOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) texture: u32,
    @location(3) @interpolate(flat) flags: u32,
    @location(4) world_pos: vec3<f32>,
};

@vertex
fn vs_particle(in: PartIn) -> PartOut {
    // two triangles: corners (-1,-1) (1,-1) (1,1) / (-1,-1) (1,1) (-1,1)
    let cx = array<f32, 6>(-1.0, 1.0, 1.0, -1.0, 1.0, -1.0);
    let cy = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let c = vec2<f32>(cx[in.vi % 6u], cy[in.vi % 6u]);
    var right = frame.cam_right.xyz;
    var up = frame.cam_up.xyz;
    var offset: vec3<f32>;
    var uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    var color = in.color;
    var glow = in.glow;
    if ((in.flags & PART_RIBBON) != 0u) {
        // LLVOPartGroup::getGeometry: a ribbon's segment is flat in the
        // world, from its particle (c.y = -1) to the parent (c.y = 1), each
        // end as wide as its own axis says, with its own colour and glow. It
        // does not turn to the camera: skid marks lie on the road, a blade's
        // trail follows the blade. The corners are mirrored across the width
        // so that the two triangles share the diagonal LL's do (the parent's
        // - corner to the particle's + corner), which shows on a twisted
        // segment. The texture runs along the segment as in LL: u from the
        // parent's end to the particle's, v across the width (#1924).
        let parent = c.y > 0.0;
        let side = -c.x;
        offset = select(vec3<f32>(0.0), in.prev_pos - in.pos, parent)
               + select(in.axis, in.prev_axis, parent) * side * 0.5;
        uv = vec2<f32>(select(1.0, 0.0, parent), 0.5 - side * 0.5);
        color = select(in.color, in.prev_color, parent);
        glow = select(in.glow, in.prev_glow, parent);
    } else if ((in.flags & PART_FOLLOW_VELOCITY) != 0u) {
        // LLVOPartGroup::getGeometry projects velocity into the billboard
        // plane, then rotates it without shortening the requested scale.
        // A world-space velocity axis can otherwise turn a long, thin
        // particle edge-on to the camera and make it disappear.
        let to_cam = normalize(frame.camera_pos.xyz - in.pos);
        let view_right = cross(vec3<f32>(0.0, 0.0, 1.0), to_cam);
        if (dot(view_right, view_right) > 1e-8) {
            right = normalize(view_right);
            up = normalize(cross(to_cam, right));
        }
        let projected = vec2<f32>(dot(in.axis, right), dot(in.axis, up));
        if (dot(projected, projected) > 1e-8) {
            let direction = normalize(projected);
            let old_right = right;
            right = right * direction.y - up * direction.x;
            up = old_right * direction.x + up * direction.y;
        }
        offset = right * c.x * in.size.x * 0.5 + up * c.y * in.size.y * 0.5;
    } else if ((in.flags & PART_AXIS) != 0u && dot(in.axis, in.axis) > 1e-8) {
        // A line's segment retains its world-space endpoints, and turns
        // its width to the camera.
        let to_cam = normalize(frame.camera_pos.xyz - in.pos);
        up = in.axis * 0.5;
        let side = cross(to_cam, normalize(in.axis));
        right = select(frame.cam_right.xyz, normalize(side), dot(side, side) > 1e-6);
        offset = right * c.x * in.size.x * 0.5 + up * c.y;
        uv = vec2<f32>(0.5 - c.y * 0.5, 0.5 - c.x * 0.5);
    } else {
        offset = right * c.x * in.size.x * 0.5 + up * c.y * in.size.y * 0.5;
    }
    let wp = in.pos + offset;
    var out: PartOut;
    out.clip = world_clip(wp);
    out.uv = uv;
    out.color = vec4<f32>(srgb_to_linear(color.rgb), color.a);
    // glow brightens the particle (no bloom pass)
    out.color = vec4<f32>(out.color.rgb * (1.0 + glow * 2.0), out.color.a);
    out.texture = in.texture;
    out.flags = in.flags;
    out.world_pos = wp;
    return out;
}

@fragment
fn fs_particle(in: PartOut) -> @location(0) vec4<f32> {
    let ts = sample_tex(in.texture, in.uv);
    var tex = vec4<f32>(srgb_to_linear(ts.rgb), ts.a);
    var opacity = in.color.a;
    if ((in.flags & PART_LINE) != 0u) {
        // a line's segment: soft across, even along (its neighbours carry
        // on). Lines are axis (AXIS) quads, whose v runs across and u
        // along (vs_particle); faded by u, each segment was a bead.
        let a = clamp(1.0 - abs(in.uv.y * 2.0 - 1.0), 0.0, 1.0);
        tex = vec4<f32>(1.0, 1.0, 1.0, a * a);
    } else if ((in.flags & PART_PILLAR) != 0u) {
        // Aurora Weather's light pillar, an axis quad too: u runs from its
        // top (0) to the lamp (1), v across. A soft core in a wide
        // halo; it comes in over the lamp's own light, or higher up (its
        // colour's alpha says where on its height), the softer the higher,
        // then fades all the way up.
        let a = clamp(1.0 - abs(in.uv.y * 2.0 - 1.0), 0.0, 1.0);
        let a2 = a * a;
        let across = 0.5 * a2 + 0.5 * a2 * a2;
        let up = clamp(1.0 - in.uv.x, 0.0, 1.0);
        let start = min(in.color.a, 0.9);
        let left = 1.0 - clamp((up - start) / (1.0 - start), 0.0, 1.0);
        let along = smoothstep(start * 0.4, start * 1.2 + 0.04, up) * left * left;
        tex = vec4<f32>(1.0, 1.0, 1.0, across * along);
        opacity = 1.0;
    } else if ((in.flags & PART_DOT) != 0u) {
        // the default particle, a soft round dot (pixiesmall.j2c in the
        // Second Life viewer). Slot 0 does not mean it: a "Blank" particle
        // is that white, solid to its edges, and as a dot per link its
        // ribbon was a row of dashes instead of a line.
        let d = length(in.uv * 2.0 - vec2<f32>(1.0));
        let a = clamp(1.0 - d, 0.0, 1.0);
        tex = vec4<f32>(1.0, 1.0, 1.0, a * a);
    }
    var col = tex.rgb * in.color.rgb;
    var alpha = tex.a * opacity;
    if ((in.flags & PART_EMISSIVE) == 0u) {
        // lit by the environment: ambient plus a share of the sun
        let light = frame.sky_zenith.rgb * 0.6 + frame.sky_horizon.rgb * 0.4
                  + frame.sun_color.rgb * max(frame.sun_dir.z, 0.0) * 0.25;
        col *= light;
    }
    // No soft fade where a particle cuts into the scene: the Legacy Viewer
    // has none (LLVOPartGroup and its particle shaders clip particles hard
    // against the depth buffer), and creators build for that. Effects worn
    // close to an avatar (a dash's ring and swirl, an aura) lay their
    // particles within centimetres of the body and the ground, where the
    // old 0.5 m fade left them almost invisible.
    let additive = (in.flags & PART_ADDITIVE) != 0u;
    let in_water = water_fogs_source(in.world_pos);
    if (additive) {
        col = apply_fog_additive(col, in.world_pos, in_water);
    } else {
        col = apply_fog_known(col, in.world_pos, in_water);
    }
    if (alpha < 0.002) {
        discard;
    }
    if (additive) {
        // premultiplied blend with zero alpha = additive
        return vec4<f32>(col * alpha, 0.0);
    }
    return vec4<f32>(col * alpha, alpha);
}

// ------------------------------------------------------------- impostors
// Avatars beyond RenderAvatarMaxNonImpostors are drawn as a card showing
// their picture, refreshed now and then (LLVOAvatar impostors). The pictures
// live in an atlas of square tiles.

@group(3) @binding(4) var impostor_atlas: texture_2d_array<f32>;
@group(3) @binding(5) var impostor_sampler: sampler;

override impostor_tiles_per_row: f32 = 4.0;

struct SpriteIn {
    @location(0) center: vec3<f32>,
    @location(1) tile: u32,
    @location(2) right: vec3<f32>,
    @location(3) up: vec3<f32>,
    @location(4) record: u32,
    @builtin(vertex_index) vid: u32,
};

// High bit of a card's tile: its picture is all fullbright (the silhouette
// of an avatar over the complexity limit).
const IMPOSTOR_FULLBRIGHT: u32 = 0x80000000u;
const IMPOSTOR_PENDING: u32 = 0x40000000u;

struct SpriteOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_pos: vec3<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) @interpolate(flat) fullbright: u32,
    @location(4) @interpolate(flat) tile: u32,
    @location(5) @interpolate(flat) record: u32,
};

@vertex
fn vs_impostor(in: SpriteIn) -> SpriteOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[in.vid % 6u];
    let p = in.center + in.right * c.x + in.up * c.y;
    let per = u32(impostor_tiles_per_row);
    let tile = (in.tile & ~(IMPOSTOR_FULLBRIGHT | IMPOSTOR_PENDING)) % (per * per);
    let origin = vec2<f32>(f32(tile % per), f32(tile / per));
    var out: SpriteOut;
    out.clip = world_clip(p);
    out.uv = (origin + vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5)) / impostor_tiles_per_row;
    out.world_pos = p;
    out.normal = normalize(cross(in.right, in.up));
    out.fullbright = in.tile & IMPOSTOR_FULLBRIGHT;
    out.tile = in.tile;
    out.record = in.record;
    return out;
}

// Bounded capture work and memory must never make a resident disappear.
// A neutral silhouette card costs no skeleton or attachment draws while waiting.
fn impostor_sample(in: SpriteOut) -> vec4<f32> {
    if ((in.tile & IMPOSTOR_PENDING) != 0u) {
        let p = fract(in.uv * impostor_tiles_per_row) * 2.0 - 1.0;
        let head = length((p - vec2<f32>(0.0, -0.48)) / vec2<f32>(0.14, 0.16));
        let body = length((p - vec2<f32>(0.0, 0.10)) / vec2<f32>(0.23, 0.45));
        return vec4<f32>(vec3<f32>(0.35), select(0.0, 1.0, min(head, body) < 1.0));
    }
    let per = u32(impostor_tiles_per_row);
    let layer = i32((in.tile & ~IMPOSTOR_FULLBRIGHT) / (per * per));
    return textureSampleLevel(impostor_atlas, impostor_sampler, in.uv, layer, 0.0);
}

fn impostor_color(in: SpriteOut) -> vec4<f32> {
    let t = impostor_sample(in);
    if (t.a < 0.5) {
        discard;
    }
    // the picture was taken lit, without haze or fog: the card takes those
    // of its real distance, as `shade` gives them to the avatar drawn in
    // full (the haze of a classic sky, which a fullbright face does not
    // take; the fog of the others)
    var col = t.rgb / max(t.a, 1e-3);
    if (is_classic_sky()) {
        if (in.fullbright == 0u) {
            col = ll_haze(col, ll_atmos(in.world_pos - frame.camera_pos.xyz));
        }
    }
    // (the picture's own local lights cannot be told from its sunlight:
    // the whole card takes the depth's dimming)
    col*=select(vec3<f32>(1.0),water_scene_light(in.world_pos),in.fullbright==0u);
    let in_water=water_fogs_source(in.world_pos);
    if(!is_classic_sky() || in_water){col=apply_fog_known(col,in.world_pos,in_water);}
    else{col=weather_fog(col,in.world_pos);}
    return vec4<f32>(col, 1.0);
}

// The card's depth alone (contact shadows, TAA): where its picture is covered.
@fragment
fn fs_impostor_depth(in: SpriteOut) {
    if (impostor_sample(in).a < 0.5) {
        discard;
    }
}

// Camera focus sees the same texels as the main view. The surface belongs
// to the wearer, with the card's depth and no mesh texture coordinates.
@fragment
fn fs_pick_impostor(in: SpriteOut) -> @location(0) vec4<u32> {
    if (in.record == 0xffffffffu || impostor_sample(in).a < 0.5) {
        discard;
    }
    return vec4<u32>(in.record + 1u, bitcast<u32>(in.clip.z), 0u, 0u);
}

// No motion and no normal of its own where the card is drawn (Ray
// Reconstruction's copy of the motion): the pixel reads as one the prepass
// left, which is moved by the camera through the card's depth
// (dlss_motion.wgsl), not by the motion of what lies behind the card.
@fragment
fn fs_impostor_still(in: SpriteOut) -> @location(0) vec4<f32> {
    if (impostor_sample(in).a < 0.5) {
        discard;
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_impostor(in: SpriteOut) -> @location(0) vec4<f32> {
    return impostor_color(in);
}

@fragment
fn fs_impostor_g(in: SpriteOut) -> GOut {
    var o: GOut;
    o.color = impostor_color(in);
    // matte, not metallic: no screen-space reflection on the card
    o.gbuf = gbuffer_matte(in.normal);
    // (the picture was taken lit: its colour stands for the albedo)
    o.albedo = vec4<f32>(min(o.color.rgb, vec3<f32>(1.0)), 1.0);
    return o;
}

// Picture of an impostor: opaque and alpha-masked faces (alpha 1 = covered).
@fragment
fn fs_impostor_capture(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let s = shade(in, front);
    if ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && s.color.a < rec.params.w) {
        discard;
    }
    return vec4<f32>(s.color.rgb, 1.0);
}

// The lowest alpha of a blended face's texel in an impostor's picture: the
// Second Life viewer's (MINIMUM_IMPOSTOR_ALPHA, lldrawpoolalpha.cpp, which
// alphaF.glsl discards under with FOR_IMPOSTOR).
const IMPOSTOR_MIN_ALPHA: f32 = 0.1;
// From here a blended texel is drawn solid, with its depth.
const IMPOSTOR_SOLID_ALPHA: f32 = 0.5;

// Blended faces (hair, lace), where mostly opaque: solid, with their depth.
// By the tests fs_blend makes before its lighting, neither the back of a
// single-sided face nor a texel under its mask's cutoff is in the picture,
// as on the avatar drawn in full. The rest leaves before the lighting,
// unless the lighting can raise its alpha (the rule of fs_blend's invisible
// fragments): the empty texels of a hair cost their texture samples only.
@fragment
fn fs_impostor_capture_blend(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        discard;
    }
    let m = eval_material(in, front);
    // (one `discard` after the material, as fs_blend: BLEND_WRITES_DEPTH)
    var c = vec4<f32>(0.0);
    var shows = (rec.flags.x & FLAG_ALPHA_MASK) == 0u || !(m.color.a < rec.params.w);
    if (shows && m.color.a < IMPOSTOR_SOLID_ALPHA) {
        shows = legacy_may_glare(rec, m, in.world_pos, in.clip.xy);
    }
    if (shows) {
        c = shade_material(in, m).color;
    }
    if (c.a < IMPOSTOR_SOLID_ALPHA) {
        discard;
    }
    return vec4<f32>(c.rgb, 1.0);
}

// Their fainter texels (thin and layered hair, lace), drawn after the solid
// ones: blended over the picture behind no depth of their own, so that the
// layers of a hair add up to what they cover together, and the card shows a
// pixel from half covered (impostor_color). The Second Life viewer blends
// them over a black picture and takes the card's shape from every texel it
// kept (LLPipeline::generateImpostor's depth pass, pipeline.cpp): one thin
// layer there is a dark solid patch. Here its colour is its own (the
// picture is premultiplied) and one layer under half is left out. Without
// this pass every texel under half was, and a layered hair, each layer
// faint, was missing from its impostor.
@fragment
fn fs_impostor_capture_faint(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    if (!front && (rec.flags.x & FLAG_DOUBLE_SIDED) == 0u) {
        discard;
    }
    let m = eval_material(in, front);
    // (the lighting only raises an alpha: a solid texel stays the other
    // pass's, an empty one stays empty unless it may glare)
    var c = vec4<f32>(0.0);
    var shows = ((rec.flags.x & FLAG_ALPHA_MASK) == 0u || !(m.color.a < rec.params.w)) && !(m.color.a >= IMPOSTOR_SOLID_ALPHA);
    if (shows && m.color.a < IMPOSTOR_MIN_ALPHA) {
        shows = legacy_may_glare(rec, m, in.world_pos, in.clip.xy);
    }
    if (shows) {
        c = shade_material(in, m).color;
    }
    if (c.a < IMPOSTOR_MIN_ALPHA || c.a >= IMPOSTOR_SOLID_ALPHA) {
        // (no depth is written here, and the blend adds nothing of a zero:
        // BLEND_WRITES_DEPTH says why not `discard`)
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb * c.a, c.a);
}

// ------------------------------------------------------ the shade-once pass
// (AURORA_SHADE_ONCE) A card shades by groups of two by two pixels: a
// triangle that covers one pixel of a group pays for four. The avatars' and
// meshes' triangles are a few pixels wide, so the lighting of `fs_opaque` runs
// several times for each pixel seen. Here the geometry pass that makes the
// depth also writes what the lighting needs of the surface (`fs_thin`:
// coordinates and their derivatives, normal, tangent, draw record), a few
// instructions a fragment, and one full-screen pass lights each pixel once
// (`fs_once`), with the same functions as the forward pass.

// The draw record of a pixel, in the first word of `ThinOut::b` (renderer.rs
// THIN_RECORDS); then the side it shows, the hand of its tangent
// (ONCE_HAND_*) and, in the last eight bits, how much the smooth normal turns
// across it (`once_turn_pack`).
const ONCE_RECORD: u32 = 0x1fffffu;
const ONCE_FRONT: u32 = 0x200000u;
const ONCE_HAND_SHIFT: u32 = 22u;
const ONCE_HAND_RIGHT: u32 = 1u;
const ONCE_HAND_LEFT: u32 = 2u;
// from the vertices to `thin_out` only: a normal map whose face has no
// tangent, its frame derived by the pixel
const ONCE_HAND_PIXEL: u32 = 3u;
const ONCE_COMPOSITION: u32 = 0x1000000u;
// from the vertices too: a face with water or snow on an avatar, which the
// pass does not light. It writes its depth and no record: the forward pass
// draws it over (renderer.rs, the bins of BIN_WEATHER).
const ONCE_WEATHER: u32 = 0x2000000u;
const ONCE_NONE: u32 = 0xffffffffu;
// cull.wgsl's
const MASK_WEATHER: u32 = 0x80000000u;

fn once_weather(record: u32) -> u32 {
    if ((u32(frame.tex_lod.y) & 2u) == 0u || record >= arrayLength(&edge_fades)) { return 0u; }
    return select(0u, ONCE_WEATHER, (edge_fades[record].x & MASK_WEATHER) != 0u);
}

struct ThinVs {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    // the vertices' tangent; for ONCE_HAND_PIXEL, the coordinates the pixel
    // derives its frame from
    @location(1) tangent: vec3<f32>,
    // the coordinates before each map's own transform (`face_st`, animated)
    @location(2) st: vec2<f32>,
    // record, hand, ONCE_COMPOSITION
    @location(3) @interpolate(flat) word: u32,
};

struct ThinPlaced {
    out: ThinVs,
    ep: vec4<f32>,
    rest: vec4<f32>,
};

// Keep material fields out of the pose calculation. In particular a
// rigged attachment gets its placement from the skeleton, so there is
// no model matrix to fetch from its own record. Previous placement
// reads prev_models rather than this frame's model.
fn thin_pose(slot: u32, flags: vec4<u32>, skin_info: u32) -> DrawRecord {
    var pose: DrawRecord;
    pose.flags = flags;
    let bits = pose.flags.x;
    if ((bits & SIMPLE_RIG) != SIMPLE_RIG) {
        pose.model = records[slot].model;
    }
    pose.identity.z = skin_info;
    // Both rigid and rigged hair can use the thin pass. Keep the card
    // mapping and soft contact exclusion for current and previous poses.
    if ((bits & FLAG_ANCHORED) != 0u) {
        pose.hair = records[slot].hair;
    }
    if ((bits & (FLAG_LIP_SYNC | FLAG_TEX_ANIM)) != 0u) {
        pose.anim = records[slot].anim;
    }
    return pose;
}

fn thin_vertex(in: VsIn, pose: DrawRecord, normal_mapped: bool) -> ThinPlaced {
    let model = eye_model(pose, in);
    let morph = lip_delta(pose, in);
    return thin_at(in, pose, model, morph, normal_mapped);
}

fn thin_at(in: VsIn, rec: DrawRecord, model: mat4x4<f32>, morph: mat2x3<f32>, normal_mapped: bool) -> ThinPlaced {
    let rest = vec4<f32>(in.pos + morph[0], 1.0);
    let ep = eye_vertex(rec, in, model, rest);
    var out: ThinVs;
    out.clip = eye_clip(rec, in, model, ep);
    out.normal = eye_normal(rec, in, model, vertex_normal(rec, in, morph[1]));
    return ThinPlaced(thin_surface(in, rec, model, normal_mapped, out), ep, rest);
}

// The shared skin pass has already placed its vertices. Texture and
// tangent handling must not read the previous frame's pose buffers.
fn thin_surface(in: VsIn, rec: DrawRecord, model: mat4x4<f32>, normal_mapped: bool, placed: ThinVs) -> ThinVs {
    var out = placed;
    // No normal map, planar mapping or animation. The diffuse transform
    // and mask are evaluated from the original record in the fragment.
    if ((rec.flags.x & (FLAG_PLANAR | FLAG_TEX_ANIM)) == 0u && !normal_mapped) {
        out.st = in.uv;
        out.word = in.instance & ONCE_RECORD;
        return out;
    }
    // Use the original record for planar coordinates and animation.
    // The pose of a rigged attachment can omit the model matrix.
    var st = in.uv;
    let animated = has_tex_anim(rec);
    if ((rec.flags.x & FLAG_PLANAR) != 0u) {
        st = face_st(in, records[in.instance]);
    }
    let pbr = (rec.flags.x & FLAG_PBR) != 0u;
    if (animated) {
        st = tex_anim_st(st, records[in.instance], frame.anim_clock.zw);
    }
    out.st = st;
    out.tangent = vec3<f32>(0.0);
    var hand = 0u;
    if (normal_mapped) {
        hand = ONCE_HAND_PIXEL;
        if ((frame_light_mode_z() & TANGENT_VERTEX) != 0u && !(pbr && animated)) {
            let vt = vertex_tangent(in);
            if (vt.w != 0.0) {
                let t = eye_tangent(rec, model, vt.xyz, out.normal);
                var tw = vec4<f32>(t, vt.w);
                if (pbr) {
                    tw = tangent_space_transform(
                        t, vt.w, normalize(out.normal),
                        records[in.instance].mat_uv.xy, records[in.instance].legacy.x);
                }
                if (dot(tw.xyz, tw.xyz) > 1e-20) {
                    out.tangent = normalize(tw.xyz);
                    hand = select(ONCE_HAND_LEFT, ONCE_HAND_RIGHT, tw.w >= 0.0);
                }
            }
        }
        if (hand == ONCE_HAND_PIXEL) {
            // (vs_main's uv_t)
            var uv_t = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
            if (pbr) {
                // once_uv on a PBR face uses the base color transform.
                uv_t = select(
                    pbr_uv(st, records[in.instance].uv_st, records[in.instance].params.x),
                    pbr_uv(st, records[in.instance].mat_uv, records[in.instance].legacy.x),
                    records[in.instance].legacy.w >= 0.0);
            }
            out.tangent = vec3<f32>(uv_t, 0.0);
        }
    }
    out.word = (in.instance & ONCE_RECORD) | (hand << ONCE_HAND_SHIFT);
    return out;
}

// A translucent static surface still needs sheet_lead in eye_clip.
const THIN_STATIC_EXCLUDE: u32 = DEPTH_STATIC_EXCLUDE | FLAG_TEX_ANIM | FLAG_PLANAR;

// Keep the rigged, static and general calls separate in both entry points.
// Each mask restates bits already checked, so the compiler can discard
// unrelated pose, tangent and UV work inside thin_vertex and motion_clips.
// The other bits (including PBR and the layer rank) pass through unchanged.

fn thin_scene_vertex(in: VsIn) -> ThinVs {
    let normal_mapped = records[in.instance].tex.y != 1u;
    let flags = records[in.instance].flags;
    let skin_info = records[in.instance].identity.z;
    if (plain_rig(flags.x)) {
        let bits = (flags.x & ~COMPLEX_POSE) | SIMPLE_RIG;
        let pose = thin_pose(in.instance, vec4<u32>(bits, flags.yzw), skin_info);
        if (!normal_mapped) {
            return thin_vertex(in, pose, false).out;
        }
        return thin_vertex(in, pose, true).out;
    }
    if ((flags.x & THIN_STATIC_EXCLUDE) == 0u) {
        let pose = thin_pose(in.instance, vec4<u32>(flags.x & ~THIN_STATIC_EXCLUDE, flags.yzw), skin_info);
        return thin_vertex(in, pose, normal_mapped).out;
    }
    return thin_vertex(in, thin_pose(in.instance, flags, skin_info), normal_mapped).out;
}

@vertex
fn vs_thin(in: VsIn) -> ThinVs {
    return thin_scene_vertex(in);
}

// The same where the vertices may read what the culling said of each face
// (renderer.rs `weather_vertices`).
@vertex
fn vs_thin_weather(in: VsIn) -> ThinVs {
    var out = thin_scene_vertex(in);
    out.word |= once_weather(in.instance);
    return out;
}

// The same beside the mesh normals and the motion (`vs_depth_normal`).
struct ThinNormalVs {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) tangent: vec3<f32>,
    @location(2) st: vec2<f32>,
    // `motion_clips`: x and y of this frame's place (its w is the pixel's
    // own), x, y and w of the last one's
    @location(3) motion_cur: vec2<f32>,
    @location(4) motion_prev: vec3<f32>,
    @location(5) @interpolate(flat) word: u32,
};

fn thin_motion(in: VsIn, rec: DrawRecord, normal_mapped: bool) -> ThinNormalVs {
    let placed = thin_vertex(in, rec, normal_mapped);
    let t = placed.out;
    let motion = motion_clips(rec, in, placed.rest, placed.ep);
    let word = t.word | select(0u, ONCE_COMPOSITION, normal_composition(rec) != 0.0);
    return ThinNormalVs(t.clip, t.normal, t.tangent, t.st, motion[0].xy, motion[1].xyw, word);
}

fn thin_normal_vertex(in: VsIn) -> ThinNormalVs {
    let normal_mapped = records[in.instance].tex.y != 1u;
    let flags = records[in.instance].flags;
    let skin_info = records[in.instance].identity.z;
    if (plain_rig(flags.x)) {
        let bits = (flags.x & ~COMPLEX_POSE) | SIMPLE_RIG;
        let pose = thin_pose(in.instance, vec4<u32>(bits, flags.yzw), skin_info);
        if (!normal_mapped) {
            return thin_motion(in, pose, false);
        }
        return thin_motion(in, pose, true);
    }
    if ((flags.x & THIN_STATIC_EXCLUDE) == 0u) {
        let pose = thin_pose(in.instance, vec4<u32>(flags.x & ~THIN_STATIC_EXCLUDE, flags.yzw), skin_info);
        return thin_motion(in, pose, normal_mapped);
    }
    return thin_motion(in, thin_pose(in.instance, flags, skin_info), normal_mapped);
}

@vertex
fn vs_thin_n(in: VsIn) -> ThinNormalVs {
    return thin_normal_vertex(in);
}

@vertex
fn vs_thin_n_weather(in: VsIn) -> ThinNormalVs {
    var out = thin_normal_vertex(in);
    out.word |= once_weather(in.instance);
    return out;
}

// The diffuse coordinates of a face from `face_st`'s, animated (vs_main).
fn once_uv(st: vec2<f32>, rec: DrawRecord) -> vec2<f32> {
    if (has_tex_anim(rec) && (rec.flags.x & FLAG_PBR) == 0u) {
        return vec2<f32>(st.x, 1.0 - st.y);
    }
    return te_uv(st, rec);
}

// The derivatives of `ll_uv` and `pbr_uv` from those of their coordinates:
// both are affine.
fn ll_uv_step(d: vec2<f32>, scale: vec2<f32>, rot: f32) -> vec2<f32> {
    let ca = cos(rot);
    let sa = sin(rot);
    return vec2<f32>((d.x * ca + d.y * sa) * scale.x, (d.x * sa - d.y * ca) * scale.y);
}

fn pbr_uv_step(d: vec2<f32>, scale: vec2<f32>, rot: f32) -> vec2<f32> {
    let c = cos(rot);
    let s = sin(rot);
    let v = vec2<f32>(d.x, -d.y) * scale;
    return vec2<f32>(c * v.x + s * v.y, -s * v.x + c * v.y);
}

fn once_uv_step(d: vec2<f32>, rec: DrawRecord) -> vec2<f32> {
    if ((rec.flags.x & FLAG_PBR) != 0u) {
        return pbr_uv_step(d, rec.uv_st.xy, rec.params.x);
    }
    if (has_tex_anim(rec)) {
        return vec2<f32>(d.x, -d.y);
    }
    return ll_uv_step(d, rec.uv_st.xy, rec.params.x);
}

fn once_oct_decode(e: vec2<f32>) -> vec3<f32> {
    let p = e * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// A smooth normal on 2 x 16 bits (octahedral, signed). Signed, so that the
// normal of a face along the axes is exact: a flat wall one step off would
// change side of a grazing light or of its own shadow.
//
// The rounding of `pack2x16snorm`, written out: on a Mac (seen on Apple's
// virtual GPU) that function gave 0 for every pixel of the prepass, so that
// each face was lit as if it looked straight up, flat and too bright. The
// same call is right there in a compute pass, and so is `unpack2x16snorm`
// in the lighting pass.
fn once_normal_bits(n: vec3<f32>) -> u32 {
    let e = clamp(oct_encode(n) * 2.0 - vec2<f32>(1.0), vec2<f32>(-1.0), vec2<f32>(1.0));
    let i = vec2<i32>(floor(e * 32767.0 + vec2<f32>(0.5)));
    return (bitcast<u32>(i.x) & 0xffffu) | (bitcast<u32>(i.y) << 16u);
}

fn once_normal(bits: u32) -> vec3<f32> {
    let e = round(unpack2x16snorm(bits) * 32767.0);
    return once_oct_decode(e / 65534.0 + vec2<f32>(0.5));
}

// A direction on 2 x 12 bits (octahedral), exact along the axes too.
fn once_axis_bits(v: vec3<f32>) -> u32 {
    let e = vec2<u32>(oct_encode(v) * 4094.0 + vec2<f32>(0.5));
    return e.x | (e.y << 12u);
}

fn once_axis(bits: u32) -> vec3<f32> {
    return once_oct_decode(vec2<f32>(f32(bits & 0xfffu), f32((bits >> 12u) & 0xfffu)) / 4094.0);
}

struct ThinOut {
    // the coordinates, then their derivatives across and down (halves)
    @location(0) a: vec4<u32>,
    // ONCE_RECORD and what follows it | normal | tangent (two 12-bit
    // octahedral, 8 bits of length) | one over clip w
    @location(1) b: vec4<u32>,
};

// How much the smooth normal turns across a pixel (`normal_variance` of the
// vertices'), on a scale of 254 steps from 2^-11 to 2^-3: under it the
// specular anti-aliasing changes nothing (SPECULAR_AA_FLOOR), over it the
// highlight is at its widest (SPECULAR_AA_THRESHOLD).
fn once_turn_pack(v: f32) -> u32 {
    if (v < 0.00048828125) { return 0u; }
    return u32(clamp((log2(v) + 11.0) * 31.75 + 1.5, 1.0, 255.0));
}

fn once_turn(code: u32) -> f32 {
    return select(exp2((f32(code) - 1.0) / 31.75 - 11.0), 0.0, code == 0u);
}

// The place of a fragment, from the eye's own (`inv_view_proj_rot`): enough
// for its derivatives.
fn thin_place(clip: vec4<f32>) -> vec3<f32> {
    let w = 1.0 / clip.w;
    let ndc = vec2<f32>(clip.x * frame.screen.z * 2.0 - 1.0, 1.0 - clip.y * frame.screen.w * 2.0);
    let p = frame.inv_view_proj_rot * vec4<f32>(ndc * w, clip.z * w, w);
    return p.xyz;
}

fn thin_out(clip: vec4<f32>, normal: vec3<f32>, tangent: vec3<f32>, st: vec2<f32>, vertex_word: u32, front: bool) -> ThinOut {
    var o: ThinOut;
    o.a = vec4<u32>(bitcast<u32>(st.x), bitcast<u32>(st.y), pack2x16float(dpdx(st)), pack2x16float(dpdy(st)));
    let n = normalize(normal);
    var t = tangent;
    var hand = (vertex_word >> ONCE_HAND_SHIFT) & 3u;
    if (hand == ONCE_HAND_PIXEL) {
        // (perturb_normal's frame of the pixel, TANGENT_UNIT's, as the
        // vertices' form of the same function reads it)
        let at = thin_place(clip);
        let dp1 = dpdx(at);
        let dp2 = dpdy(at);
        let duv1 = dpdx(tangent.xy);
        let duv2 = dpdy(tangent.xy);
        let f = select(-1.0, 1.0, front);
        let det_uv = duv1.x * duv2.y - duv2.x * duv1.y;
        hand = 0u;
        t = vec3<f32>(0.0);
        if (abs(det_uv) > 1e-20) {
            let dpdu = (dp1 * duv2.y - dp2 * duv1.y) / det_uv;
            let dpdv = (dp2 * duv1.x - dp1 * duv2.x) / det_uv;
            let tp = dpdu - n * dot(n, dpdu);
            if (dot(tp, tp) > 1e-20) {
                let tu = normalize(tp);
                hand = select(ONCE_HAND_RIGHT, ONCE_HAND_LEFT, (dot(cross(n * f, tu), dpdv) >= 0.0) == front);
                t = tu * f;
            }
        }
    }
    var word = (vertex_word & ONCE_RECORD) | select(0u, ONCE_FRONT, front) | (hand << ONCE_HAND_SHIFT);
    if ((frame_light_mode_z() & SPECULAR_AA) != 0u) {
        word |= once_turn_pack(normal_variance(n)) << 24u;
    }
    var packed_t = 0u;
    if (hand != 0u) {
        packed_t = once_axis_bits(t) | (u32(clamp(length(t), 0.0, 1.0) * 255.0 + 0.5) << 24u);
    }
    if ((vertex_word & ONCE_WEATHER) != 0u) { word = ONCE_NONE; }
    o.b = vec4<u32>(word, once_normal_bits(n), packed_t, bitcast<u32>(clip.w));
    return o;
}

fn thin_mask(clip: vec4<f32>, st: vec2<f32>, vertex_word: u32) {
    let record = vertex_word & ONCE_RECORD;
    let rec = records[record];
    let a = prepass_mask_alpha(rec, once_uv(st, rec));
    lod_fade_clip(rec, clip.xy);
    if (a < mask_cutoff(rec) || edge_out(record, clip.xy)) {
        discard;
    }
}

@fragment
fn fs_thin(in: ThinVs, @builtin(front_facing) front: bool) -> ThinOut {
    return thin_out(in.clip, in.normal, in.tangent, in.st, in.word, front);
}

@fragment
fn fs_thin_mask(in: ThinVs, @builtin(front_facing) front: bool) -> ThinOut {
    let o = thin_out(in.clip, in.normal, in.tangent, in.st, in.word, front);
    thin_mask(in.clip, in.st, in.word);
    return o;
}

struct ThinNormalOut {
    @location(0) a: vec4<u32>,
    @location(1) b: vec4<u32>,
    @location(2) normal: vec4<f32>,
    // the face's plane for its shadow (`set_shadow_surface`): its normal (two
    // 12-bit octahedral), how flat it is (1 to 255; 0: no plane)
    @location(3) c: u32,
};

fn thin_normal_out(v: ThinNormalVs, front: bool) -> ThinNormalOut {
    let t = thin_out(v.clip, v.normal, v.tangent, v.st, v.word, front);
    set_shadow_surface(v.clip, thin_place(v.clip), v.normal);
    var plane = 0u;
    if (dot(shadow_face, shadow_face) > 0.5) {
        plane = once_axis_bits(shadow_face) | (u32(shadow_flat * 254.0 + 1.5) << 24u);
    }
    let w = 1.0 / v.clip.w;
    let composition = select(0.0, NORMAL_COMPOSITION, (v.word & ONCE_COMPOSITION) != 0u);
    let motion_prev = vec4<f32>(v.motion_prev.xy, 0.0, v.motion_prev.z);
    return ThinNormalOut(t.a, t.b, depth_normal(v.normal, front, vec4<f32>(v.motion_cur, 0.0, w), motion_prev, composition), plane);
}

@fragment
fn fs_thin_n(in: ThinNormalVs, @builtin(front_facing) front: bool) -> ThinNormalOut {
    return thin_normal_out(in, front);
}

@fragment
fn fs_thin_mask_n(in: ThinNormalVs, @builtin(front_facing) front: bool) -> ThinNormalOut {
    let o = thin_normal_out(in, front);
    thin_mask(in.clip, in.st, in.word);
    return o;
}

@fragment
fn fs_thin_none_n(in: DepthNormalOut, @builtin(front_facing) front: bool) -> ThinNormalOut {
    let n = depth_normal(in.normal, front, in.motion_cur, in.motion_prev, in.composition);
    return ThinNormalOut(vec4<u32>(0u), vec4<u32>(0xffffffffu, 0u, 0u, 0u), n, 0u);
}

// What the forward pass still lights (the terrain): no record.
@fragment
fn fs_thin_none(in: DepthOut) -> ThinOut {
    var o: ThinOut;
    o.a = vec4<u32>(0u);
    o.b = vec4<u32>(0xffffffffu, 0u, 0u, 0u);
    return o;
}

@group(3) @binding(40) var thin_a: texture_2d<u32>;
@group(3) @binding(41) var thin_b: texture_2d<u32>;
@group(3) @binding(42) var thin_c: texture_2d<u32>;
// Deep snow's mark (env.wgsl `snow_mask`), one black texel without it.
@group(3) @binding(43) var once_snow: texture_2d<f32>;
// The pass read `ThinNormalOut`'s, with the faces' planes.
override ONCE_PLANES: bool = false;

struct OnceVs {
    @builtin(position) clip: vec4<f32>,
    // clip x, y, w to the position from the eye
    @location(0) @interpolate(flat) x: vec3<f32>,
    @location(1) @interpolate(flat) y: vec3<f32>,
    @location(2) @interpolate(flat) z: vec3<f32>,
    @location(3) @interpolate(flat) t: vec3<f32>,
};

// One triangle over the whole view at depth 0, tested `Less`: the pixels
// without geometry never run.
@vertex
fn vs_once(@builtin(vertex_index) i: u32) -> OnceVs {
    var out: OnceVs;
    out.clip = vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
    let m = frame.eye_view_proj;
    let a = vec3<f32>(m[0].x, m[0].y, m[0].w);
    let b = vec3<f32>(m[1].x, m[1].y, m[1].w);
    let c = vec3<f32>(m[2].x, m[2].y, m[2].w);
    let det = dot(a, cross(b, c));
    out.x = cross(b, c) / det;
    out.y = cross(c, a) / det;
    out.z = cross(a, b) / det;
    out.t = vec3<f32>(m[3].x, m[3].y, m[3].w);
    return out;
}

fn once_tex(idx: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {
    return sample_tex_grad(idx, uv, gx, gy);
}

// The normal `n` turned by a normal map's texel (`perturb_normal` with the
// vertices' tangents).
fn once_relief(in: VsOut, n: vec3<f32>, front: bool, map: vec3<f32>) -> vec3<f32> {
    let f = select(-1.0, 1.0, front);
    let vn = n * f;
    let mv = map * 2.0 - vec3<f32>(1.0);
    let rv = normalize(mv.x * in.tangent + mv.y * (in.tangent_sign * cross(vn, in.tangent)) + mv.z * vn) * f;
    return select(n, rv, dot(rv, rv) > 0.5);
}

// The surface's offsets of one pixel right and of one pixel down, on the plane
// of its smooth normal (`once_offset`): the pixels of a group of four may lie
// on several surfaces, so no derivative of the position gives them.
var<private> once_across: vec3<f32>;
var<private> once_down: vec3<f32>;

// How far the point of a plane of normal `n` moves along with its pixel: `step`
// at the same depth, then along `ray` back to the plane. A plane seen edge-on
// keeps the first.
fn once_offset(step: vec3<f32>, ray: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let facing = dot(ray, n);
    if (abs(facing) < 1e-3 * length(ray)) {
        return step;
    }
    return step - ray * (dot(step, n) / facing);
}

// `eval_material_base` with the derivatives given.
fn once_material(in: VsOut, rec: DrawRecord, word: u32, front: bool, gx: vec2<f32>, gy: vec2<f32>) -> Material {
    var m: Material;
    let pbr = (rec.flags.x & FLAG_PBR) != 0u;
    let own = (rec.flags.x & FLAG_LEGACY_MAT) != 0u && !has_tex_anim(rec);
    let pbr_own = pbr && rec.legacy.w >= 0.0;
    let ux = once_uv_step(gx, rec);
    let uy = once_uv_step(gy, rec);
    let base_s = once_tex(rec.tex.x, in.uv, ux, uy);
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
        mr_s = once_tex(rec.tex.z, in.uv_s, vx, vy);
    }
    if (rec.tex.w != 0u) {
        var vx = ux;
        var vy = uy;
        if (pbr_own) {
            vx = pbr_uv_step(gx, rec.spec_color.xy, rec.legacy.z);
            vy = pbr_uv_step(gy, rec.spec_color.xy, rec.legacy.z);
        }
        em_s = once_tex(rec.tex.w, in.uv_e, vx, vy);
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
    let n_var = turn + toksvig_variance(select(length(nrm_s.xyz * 2.0 - 1.0), 1.0, rec.tex.y == 1u));
    m.own_roughness = m.roughness;
    if (rec.tex.y != 1u && (rec.flags.x & FLAG_LEGACY_MAT) == 0u && traced_mode(TRACED_REFLECTIONS) && (frame_light_mode_w() & GRAIN_OWN_OFF) == 0u) {
        m.own_roughness = grain_roughness(rec, m.roughness, in.uv_n, nx, ny);
    }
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

fn once_shade(in: OnceVs) -> Shaded {
    let px = vec2<i32>(in.clip.xy);
    let a = textureLoad(thin_a, px, 0);
    let b = textureLoad(thin_b, px, 0);
    // (what deep snow buries is not lit: its colour comes over it)
    let snow = textureLoad(once_snow, min(px, vec2<i32>(textureDimensions(once_snow)) - 1), 0).r;
    if (b.x == ONCE_NONE || snow > 0.5) { discard; }
    let record = b.x & ONCE_RECORD;
    let rec = records[record];
    let front = (b.x & ONCE_FRONT) != 0u;
    let hand = (b.x >> ONCE_HAND_SHIFT) & 3u;
    var vo: VsOut;
    let w = 1.0 / bitcast<f32>(b.w);
    let ndc = vec2<f32>(in.clip.x * frame.screen.z * 2.0 - 1.0, 1.0 - in.clip.y * frame.screen.w * 2.0);
    let c = vec3<f32>(ndc * w, w) - in.t;
    var ep = vec3<f32>(dot(in.x, c), dot(in.y, c), dot(in.z, c));
    // (the depth the prepass wrote there, with its layer's lead (`eye_clip`):
    // `seen_as_traced` finds the point again from it, as the traced
    // reflections do)
    let m4 = frame.eye_view_proj;
    let rank = f32((rec.flags.w >> LAYER_RANK_SHIFT) & LAYER_RANK_MAX);
    let depth = (m4[0].z * ep.x + m4[1].z * ep.y + m4[2].z * ep.z + m4[3].z) * bitcast<f32>(b.w) * (1.0 + rank * LAYER_DEPTH_STEP);
    // (back from the curved planet the clip position is on: `curve_eye`)
    let d = ep.xy + (frame.eye.xy - frame.curvature.xy);
    ep.z += dot(d, d) * frame.curvature.z;
    vo.clip = vec4<f32>(in.clip.xy, depth, bitcast<f32>(b.w));
    vo.world_pos = ep + frame.eye.xyz;
    vo.view_depth = distance(ep, frame.camera_pos.xyz - frame.eye.xyz);
    var plane = 0u;
    if (ONCE_PLANES) {
        plane = textureLoad(thin_c, px, 0).x;
    }
    let n = once_normal(b.y);
    vo.normal = select(-n, n, front);
    let ray = vec3<f32>(dot(in.x, vec3<f32>(ndc, 1.0)), dot(in.y, vec3<f32>(ndc, 1.0)), dot(in.z, vec3<f32>(ndc, 1.0)));
    once_across = once_offset(vec3<f32>(in.x.x, in.y.x, in.z.x) * (2.0 * w * frame.screen.z), ray, n);
    once_down = once_offset(vec3<f32>(in.x.y, in.y.y, in.z.y) * (-2.0 * w * frame.screen.w), ray, n);
    vo.record = record;
    vo.tangent_sign = select(-1.0, 1.0, hand == ONCE_HAND_RIGHT);
    if (hand != 0u) {
        vo.tangent = once_axis(b.z) * (f32(b.z >> 24u) / 255.0);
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
    if (plane != 0u) {
        shadow_face = once_axis(plane);
        shadow_flat = f32((plane >> 24u) - 1u) / 254.0;
        shadow_smooth = n;
    }
    rez_fw = fwidth(vo.world_pos);
    // (the frame's mip bias, as `sample_tex` takes it)
    let bias = exp2(frame_tex_lod_x());
    let m = once_material(vo, rec, b.x, front, unpack2x16float(a.z) * bias, unpack2x16float(a.w) * bias);
    return shade_material(vo, m);
}

@fragment
fn fs_once(in: OnceVs) -> @location(0) vec4<f32> {
    return vec4<f32>(once_shade(in).color.rgb, 1.0);
}

// The same with the G-buffer, as `fs_opaque_g`.
@fragment
fn fs_once_g(in: OnceVs) -> GOut {
    let s = once_shade(in);
    var o: GOut;
    o.color = vec4<f32>(s.color.rgb, 1.0);
    o.gbuf = gbuffer(s);
    o.albedo = vec4<f32>(g_albedo, 1.0);
    return o;
}
