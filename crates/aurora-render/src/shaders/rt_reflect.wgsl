// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl
//     Copyright (C) 2007-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Ray-traced reflections of the main view (rt_shadows.rs `Reflect`): one
// mirror ray per pixel close to a mirror (`TRACED_ROUGH_MAX`), through
// the scene's and the posed faces' acceleration structures, nearest hit;
// and for the rougher ones, to a roughness of `GLOSS_ROUGH_MAX`, a ray
// spread as their roughness spreads the light, kept from frame to frame and
// filtered (`cs_gloss`, below).
// A hit the view sees takes its lit colour from the scene copy; one it does
// not see is shaded here (`hit_view`), and the two are mixed where the view
// half sees it: at the screen's edges and where the depth there leaves the
// hit, so that no line runs between them. ssr.wgsl's `fs_ssr_rt` blends the
// result with SSR's weights; a miss (alpha 0) leaves the probes' reflection.
// The hit shaded here takes the point lights too (rt_light.wgsl `hit_direct`:
// a shadow ray to each that counts, where the view traces their shadows),
// and where it is itself a mirror the ray goes on from it once (`hit_sent`,
// `BOUNCES`).
// Not yet: the projectors, and the materials' maps past the base colour
// and a PBR face's packed one (`pbr_orm`).

// After rt_common.wgsl, rt_view.wgsl, rt_light.wgsl, rt_probes.wgsl,
// rt_history.wgsl and wgpu_ray_query's enable (rt_shadows.rs `source`).

struct Params {
    // This frame's projection, with the jitter the depth prepass was drawn
    // with, and its inverse.
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    // xyz the eye, w 1 when `motion_tex` is the prepass's and not a black
    // stand-in, 2 when its motion is not read (a photo).
    camera: vec4<f32>,
    lit: HitLight,
    // width, height, 1 / width, 1 / height
    screen: vec4<f32>,
    // x: the rays' reach (m), y: 1 when the avatars' top level is traced,
    // z: the point lights (`lights`), w: 1 when their shadows are traced.
    mode: vec4<f32>,
    // `cs_gloss`: last frame's projection and eye; w: 0 when no hit takes
    // the scene copy's colour (AURORA_RT_REFLECT_OWN: `seen`), 1 otherwise.
    prev_clip_from_world: mat4x4<f32>,
    // This frame's clip space to last frame's, each with its jitter
    // (rt_shadows.rs `prev_clip_from_clip`): where the glossy history is
    // read (rt_history.wgsl `prev_pixel_through`).
    prev_clip_from_clip: mat4x4<f32>,
    // The same without either frame's jitter (as rt_gi.wgsl's): where the
    // mirror rays' memory is read (`mirror_kept`). A still view reads its
    // own pixel there, whose frames then add up to the mean over the
    // pixel's width; read as last frame was drawn, a fraction of a pixel
    // aside at each frame, it would spread over its neighbours.
    still_clip_from_clip: mat4x4<f32>,
    // x: 1 for the history read at its old place (rt_shadows.rs `ab_off`:
    // the diagnosis `AURORA_RT_AB`), y: 1 for the mirror rays without their
    // memory (`ab_steady_off`), z: 1 when Ray Reconstruction reads how far
    // the rays went (`tell`), w: 1 when a surface that moves keeps a still
    // one's frames while its last few agree with them (`settled_frames`)
    ab: vec4<f32>,
    prev_camera: vec4<f32>,
    // half resolution: width, height; z: the frame's number, w: the frames
    // the glossy history averages at most.
    half: vec4<f32>,
    // x: 1 when last frame's glossy history is valid, y: the rays of a
    // glossy pixel this frame, z: 1 when a PBR face's occlusion counts
    // (AURORA_PBR_OCCLUSION, as the frame's `sky_ll.z`), w: the most frames
    // the history may average whatever else says, 0 for no such cap
    // (AURORA_RT_RAW, rt_shadows.rs `history_cap`).
    gloss: vec4<f32>,
    // (rt_history.wgsl `light_changed`, which the glossy history does not
    // ask: a reflection shows the light of what it meets, not the pixel's)
    changed: array<vec4<f32>, 8>,
    changes: vec4<f32>,
    // x: the indirect light's strength, as the view's pixels take it
    // (Indirect light intensity: rt_gi.wgsl `half.z`); y: the rays of a
    // glossy pixel that lost its history (`cs_gloss`), 0 for the frame's;
    // z: 1 when a glossy reflection's history is read where its image was
    // (`image_back`), w: how many things move (`movers`).
    indirect: vec4<f32>,
    // Last frame's clip space from a place told from this frame's eye
    // (rt_shadows.rs `clip_from_eye`), and last frame's eye from this
    // frame's (xyz): what `image_back` places a reflection by, neither
    // rounded to a float's steps in the region as `prev_camera` is.
    prev_clip_from_eye: mat4x4<f32>,
    moved: vec4<f32>,
    // The things that moved since the last frame, three vectors each, as
    // rt_gi.wgsl has them (`indirect.w` of them): `movers_frames`.
    movers: array<vec4<f32>, 3u * MOVERS>,
};
// rt_movers.rs `MAX_MOVERS`.
const MOVERS: u32 = 8u;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
// oct normal xy, roughness, metallic (the G-buffer ssr.wgsl reads)
@group(0) @binding(2) var gbuf_tex: texture_2d<f32>;
// the lit scene before its blended faces (the scene copy)
@group(0) @binding(3) var scene_tex: texture_2d<f32>;
@group(0) @binding(4) var scene_tlas: acceleration_structure;
@group(0) @binding(5) var posed_tlas: acceleration_structure;
@group(0) @binding(6) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<storage, read> lights: array<Light>;
// the depth prepass's normals and motion (rt_history.wgsl): xy the mesh's
// smooth normal (rt_view.wgsl `mesh_normal`)
@group(0) @binding(8) var motion_tex: texture_2d<f32>;
// `cs_reflect`: the base colour of a metal pixel (`base_under`)
@group(0) @binding(9) var out_base: texture_storage_2d<rgba8unorm, write>;
// `cs_gloss`, at half resolution: last frame's glossy history (a its
// frames; rgb its mean, which `prev_fed` has once filtered), its guide
// (rt_denoise.wgsl) and the share of its rays that met something, and this
// frame's
@group(0) @binding(10) var prev_color: texture_2d<f32>;
@group(0) @binding(11) var prev_guide: texture_2d<f32>;
@group(0) @binding(12) var out_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var out_guide: texture_storage_2d<rgba16float, write>;
@group(0) @binding(14) var prev_fed: texture_2d<f32>;
@group(0) @binding(15) var prev_cover: texture_2d<f32>;
@group(0) @binding(16) var out_cover: texture_storage_2d<r32float, write>;
// `cs_gloss_filter`: the history filtered (rt_denoise.wgsl), its guide and
// its cover, and the full resolution result (rgb, and the cover in a)
@group(0) @binding(17) var gloss_color: texture_2d<f32>;
@group(0) @binding(18) var gloss_guide: texture_2d<f32>;
@group(0) @binding(19) var gloss_cover: texture_2d<f32>;
@group(0) @binding(20) var out_gloss: texture_storage_2d<rgba16float, write>;
// the reflection probes, for the hits the view does not show (rt_probes.wgsl)
@group(0) @binding(21) var<storage, read> probe_set: ProbeSet;
@group(0) @binding(22) var probe_tex: texture_cube_array<f32>;
@group(0) @binding(23) var probe_sampler: sampler;
@group(0) @binding(24) var probe_irr_tex: texture_cube_array<f32>;
// the weather's memory, for the snow lying where a ray lands (rt_snow.wgsl)
@group(0) @binding(25) var snow_memory: texture_2d<f32>;
// `cs_reflect`: last frame's mirror reflection (`out_tex` then), rgb, and in
// a its surface's distance from that frame's eye plus 1, 0 without a hit
@group(0) @binding(26) var kept_tex: texture_2d<f32>;
// How far each pixel's reflection ray went (m, in r), for DLSS Ray
// Reconstruction (dlss.rs `Inputs::spec_hit`): it keeps a reflection through
// a move of the view as an image that far behind its surface, where it kept
// it as a print on the surface (Streamline's guide, 4.1.9). `cs_reflect`
// writes every pixel, 0 where it sends no ray; `cs_gloss_filter` then the
// glossy ones. Written only where it is read (`tell`).
@group(0) @binding(27) var out_hit: texture_storage_2d<r32float, write>;
// `cs_gloss`, at half resolution: how far the glossy rays went, as the mean
// of one over each one's distance (1/m: how far behind its face a
// reflection's image stands follows it, `image_back`, and one ray in ten
// that meets nothing does not send the image of the nine others away),
// kept as their cover is; `cs_gloss_filter` reads this frame's
@group(0) @binding(28) var prev_reach: texture_2d<f32>;
@group(0) @binding(29) var out_reach: texture_storage_2d<r32float, write>;
@group(0) @binding(30) var gloss_reach: texture_2d<f32>;
// `cs_gloss`: the mean luminance of each glossy pixel's last
// `GLOSS_HISTORY_MOVING` frames (in r), beside its history: what
// rt_history.wgsl `settled_frames` holds a moving surface's long history
// against. A still pixel stores its history's.
@group(0) @binding(31) var prev_fast: texture_2d<f32>;
@group(0) @binding(32) var out_fast: texture_storage_2d<r32float, write>;

fn oct_decode(e_in: vec2<f32>) -> vec3<f32> {
    let e = e_in * 2.0 - vec2<f32>(1.0);
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// The scene copy's colour where the view sees `p`, a point of a surface
// facing `n` (rgb), and how surely it sees it (a): 0 off screen or behind
// something else, 1 on it, between the two over the screen's last twentieth
// and where the depth leaves `p`. The four pixels around `p` are weighed as
// a texture filter would, each by whether its depth is `p`'s: the eye's
// distance to within 5 cm and 1 %, more on a face seen at a slant, where
// a pixel's step along the face is as much deeper. The nearest of them
// alone makes the view sure of `p`: beside an outline, the pixels of the
// face in front leave the colour and take nothing from the sureness (the
// rim of a glossy face mirrors what is right behind it, and came in specks
// of the hit's own shading).
fn seen(p: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    if (params.prev_camera.w < 0.5) {
        return vec4<f32>(0.0);
    }
    let clip = params.clip_from_world * vec4<f32>(p, 1.0);
    if (clip.w <= 0.0) {
        return vec4<f32>(0.0);
    }
    let ndc = clip.xyz / clip.w;
    let edge = 1.0 - max(abs(ndc.x), abs(ndc.y));
    if (edge <= 0.0) {
        return vec4<f32>(0.0);
    }
    let size = vec2<i32>(params.screen.xy);
    let at = (ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * params.screen.xy - vec2<f32>(0.5);
    let corner = vec2<i32>(floor(at));
    let f = at - floor(at);
    let to_p = p - params.camera.xyz;
    let dist = length(to_p);
    let facing = abs(dot(n, to_p / dist));
    // a pixel's width at `p`, and how much farther the face is a pixel on
    let across = pixel_width(corner, ndc.z);
    let slope = across * sqrt(max(1.0 - facing * facing, 0.0)) / max(facing, 0.05);
    let near = 0.05 + 0.01 * dist + slope;
    var sum = vec4<f32>(0.0);
    var sure = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let px = corner + o;
        if (any(px < vec2<i32>(0)) || any(px >= size)) {
            continue;
        }
        let d = textureLoad(depth_tex, px, 0);
        if (d <= 0.0) {
            continue;
        }
        let off = abs(distance(unproject(px, d), params.camera.xyz) - dist);
        let share = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        let same = 1.0 - smoothstep(near, 1.5 * near, off);
        sum += vec4<f32>(textureLoad(scene_tex, px, 0).rgb, 1.0) * (share * same);
        // the nearest pixel has a quarter of the filter at least
        sure = max(sure, same * min(4.0 * share, 1.0));
    }
    if (sum.a <= 1e-4) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(sum.rgb / sum.a, sure * smoothstep(0.0, 0.1, edge));
}

// What a hit the view does not show sends back along the ray that met it
// (`dir`): its own light, and the share of what it mirrors, which the ray
// goes on to find along `reflect(dir, normal)`.
struct Sent {
    body: vec3<f32>,
    mirror: vec3<f32>,
};

// The hits of a ray: a mirror met off the screen sends it on once.
const BOUNCES: u32 = 2u;
// What a ray that meets nothing tells Ray Reconstruction of how far it went:
// the furthest a half float holds, as NVIDIA's Vulkan sample has it
// (nvpro-samples/vk_denoise_dlssrr, `DLSS_INF_DISTANCE`).
const HIT_FAR: f32 = 65504.0;

// How far the reflection ray of `pixel` went, for Ray Reconstruction: stored
// only when it reads it (`params.ab.z`, rt_shadows.rs `ReflectTargets::told`;
// `out_hit` is one pixel otherwise).
fn tell(pixel: vec2<i32>, far: f32) {
    if (params.ab.z > 0.5) {
        textureStore(out_hit, pixel, vec4<f32>(far, 0.0, 0.0, 0.0));
    }
}
// The share of a pixel's reflection under which what a hit mirrors is the
// sky's own colour (rt_light.wgsl `sky_along`), no ray.
const MIRROR_MIN: f32 = 0.02;
// The roughness from which a surface takes no traced reflection, and the one
// from which its share fades (ssr.wgsl `traced_share`): a rougher surface
// keeps the probes' blurred image, which one mirror ray cannot give.
const TRACED_ROUGH_MAX: f32 = 0.15;
const TRACED_ROUGH_FADE: f32 = 0.1;
// The roughness to which a surface takes a traced reflection at all: the
// mirror's, then the glossy one, which ssr.wgsl `gloss_share` fades into
// the probes' towards it.
const GLOSS_ROUGH_MAX: f32 = 0.6;
// The brightest a glossy ray's light counts (`gloss_capped`): one ray in
// many that meets a lamp would stay a bright spot for as long as its
// history.
const GLOSS_SAMPLE_MAX: f32 = 8.0;
// Frames the glossy history averages at most on a surface that moved on its
// own, and at least on any.
const GLOSS_HISTORY_MOVING: f32 = 6.0;
const GLOSS_HISTORY_MIN: f32 = 2.0;
// The frames it averages at most for the narrowest spread, and the GGX
// roughness (the roughness squared) from which it is as long as it may: a
// narrow spread has less noise to average, and shows what moves in it
// sharply enough for a long history to trail it.
const GLOSS_HISTORY_NARROW: f32 = 8.0;
const GLOSS_HISTORY_ALPHA: f32 = 0.25;
// How many spreads' worth the reflection may turn over a history: what a
// glossy face shows moves across it as the eye does, and a history longer
// than that trails it.
const GLOSS_DRIFT: f32 = 2.0;

// A PBR face's occlusion, roughness and metallic at `uv` (x, y, z):
// rt_common.wgsl `pbr_packed`, its occlusion where the pass takes it.
fn pbr_orm(record: u32, uv: vec2<f32>, lod: f32) -> vec3<f32> {
    let packed = pbr_packed(record, uv, lod);
    return vec3<f32>(select(1.0, packed.x, params.gloss.z > 0.5), packed.yz);
}

// A fullbright face sends its colour, unlit (object.wgsl `fs_main`); the
// others rt_light.wgsl's diffuse and what they mirror. A PBR face, by its
// packed map (`pbr_orm`): less a metal's diffuse, which has none, and the
// Fresnel share of common.wgsl `shade_pbr`, a mirror's as far as ssr.wgsl
// `reflection_weight` and `traced_share` make it one, the rest of it the
// probes' reflection there; the material's occlusion dims its ambient and
// what it mirrors, as `shade_pbr`'s `mat_ao`. The ambient is the probes'
// too (rt_probes.wgsl), as the shading's: inside a room neither is the open
// sky's. A legacy material, by its factors without its maps: object.wgsl
// `legacy_light`'s glossy environment and its environment (applyGlossEnv,
// applyLegacyEnv), which dims the face as it covers it; a face with neither
// mirrors nothing, as it is drawn.
// The diffuse colour a hit sends back, lit as the view's pixels are
// (rt_light.wgsl `hit_diffuse`): a reflected face the view does not show
// must look as the same face does once it shows, or its reflection changes
// as it leaves the screen (a band on a glossy floor before a pillar, moving
// as the view turns). Its sky ambient is the probes' or the sky's
// (rt_probes.wgsl `ambient_at`), darkened as the screen's where the traced
// global illumination's probes do not see the sky (gi_sample.wgsl
// `gi_sky_share`; common.wgsl `screen_sky`): a reflected room is as dark as
// the room. The light the faces around bounce onto it is the volume's
// (gi_hit.wgsl `gi_bounced`), which the screen's pixels take from the
// traced indirect light (common.wgsl `screen_indirect`), at the strength
// the user gives that light. `occlusion`: the
// material's, on its ambient (`shade_pbr`'s `mat_ao`).
// `ray`: from where the reflected ray left to the hit.
fn hit_color(s: Surface, base: vec3<f32>, metallic: f32, pbr: bool, occlusion: f32, hit: vec3<f32>, ray: vec3<f32>, offset: f32, lamps: Lamps) -> vec3<f32> {
    let r = gi_read(hit, s.normal, -ray, 0.0);
    let open = gi_sky_share(r) * occlusion;
    let direct = hit_direct(params.lit, s, hit, offset, params.mode.x, params.mode.y > 0.5, lamps);
    return hit_diffuse(params.lit, base, metallic, pbr, s.normal, -normalize(ray), direct,
                       ambient_at(params.lit, hit, s.normal) * open, open, gi_bounced(r) * (occlusion * params.indirect.x));
}

// `t`: how far the ray went from where it left to the hit.
// The snow lying on the hit (rt_snow.wgsl) is drawn over it as the view
// draws it over its pixels: its colour, no mirror, no metal, no glow, and
// lit where the surface is fullbright.
// `snow`: how much of it the snow covers (rt_snow.wgsl `snow_on_hit`).
fn hit_sent(s: Surface, hit: vec3<f32>, dir: vec3<f32>, t: f32, lod: f32, offset: f32, snow: f32) -> Sent {
    let flags = record_vec(s.record, RECORD_FLAGS).x;
    let bare = base_color(s.record, s.uv, lod).rgb;
    let base = mix(bare, snow_hit_albedo(params.lit), snow);
    let glow = emissive_color(s.record, s.uv, lod, params.lit.ground_color.w > 0.5) * (1.0 - snow);
    let lamps = Lamps(u32(params.mode.z), params.mode.w > 0.5, -1.0);
    if ((flags & FLAG_FULLBRIGHT) != 0u) {
        var shown = (bare + glow) * (1.0 - snow);
        if (snow > 0.0) {
            shown += snow * hit_color(s, snow_hit_albedo(params.lit), 0.0, false, 1.0, hit, dir * t, offset, lamps);
        }
        return Sent(shown, vec3<f32>(0.0));
    }
    // (softenLightF's final scale, on a classic sky: common.wgsl
    // `ll_final_scale`)
    let glow_lit = glow * select(1.0, 1.1, params.lit.sunlit.w > 0.5 && params.lit.sunlit.w < 1.5);
    let grazing = 1.0 - max(dot(s.normal, -dir), 0.0);
    if (hit_uses_pbr(s.record, flags)) {
        let orm = pbr_orm(s.record, s.uv, lod);
        let occlusion = orm.x;
        let roughness = mix(orm.y, SNOW_HIT_ROUGHNESS, snow);
        let metallic = orm.z * (1.0 - snow);
        // (a metal has no diffuse: no light to find for it)
        var diffuse = vec3<f32>(0.0);
        if (metallic < 0.999) {
            diffuse = hit_color(s, base, metallic, true, occlusion, hit, dir * t, offset, lamps);
        }
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let fresnel = (f0 + (vec3<f32>(1.0) - f0) * pow(grazing, 5.0)) * occlusion;
        let gloss = clamp(1.0 - 2.0 * roughness, 0.0, 1.0);
        let sharp = gloss * gloss * (1.0 - smoothstep(TRACED_ROUGH_FADE, TRACED_ROUGH_MAX, roughness));
        let blurred = fresnel * (1.0 - sharp) * mirrored_at(params.lit, hit, reflect(dir, s.normal), roughness);
        return Sent(diffuse + blurred + glow_lit, fresnel * sharp);
    }
    var lit = hit_color(s, base, 0.0, false, 1.0, hit, dir * t, offset, lamps);
    var mirror = vec3<f32>(0.0);
    if ((flags & FLAG_LEGACY_MAT) != 0u && snow < 1.0) {
        let m = legacy_mirror(s.record, grazing, lit);
        mirror = m.xyz * (1.0 - snow);
        lit *= mix(m.w, 1.0, snow);
    }
    return Sent(lit + glow_lit, mirror);
}

// The smooth normal of the surface at `pixel` for this pass, or `flat`, the
// triangle's from depth, where the prepass's is more than 45° from it
// (rt_history.wgsl `drawn_normal`). The pass reads the opaque surfaces'
// depth, and the normals target after the blended faces before them drew
// their own normals into it (renderer.rs: the receivers of the occlusion's
// depth, then every blended face for FSR and TAA): behind a pane of glass
// the stored normal is the pane's, not the one the floor's rays start off
// and are kept above. The test takes such a normal for another face's. It
// takes a fold's own for one too, where a mesh's vertex normals lean that
// far from their triangles', and the triangle's stands for it there.
fn face_normal(pixel: vec2<i32>, flat: vec3<f32>) -> vec3<f32> {
    if (params.camera.w < 0.5) {
        return flat;
    }
    return drawn_normal(textureLoad(motion_tex, pixel, 0).xy, flat, true);
}

// The least a mirror's normal faces the eye. On a rim a smooth normal
// turns away from it: the faces of a rounded edge still show where the
// normal they share with the next ones has gone past the outline. Its
// mirror ray left into the surface, `kept_above` sent it back out, and it
// showed the sky in specks along the rim (the moulding of a vehicle where
// it meets the body: a bright line a pixel high that sparkled). Such a
// normal is brought round to face the eye by this much, and the ray goes
// on past the rim to what stands behind it, as a mirror seen edge on shows.
const FACING_MIN: f32 = 0.02;

// The mirror ray `r` of the pixel, kept on its own side of its surface.
// The G-buffer's normal has the normal map in it: seen at a slant, the far
// slope of a bump sends the ray into the face it leaves. It went through
// the object and showed what stands behind it, in patches the shape of the
// relief (AURORA_DEMO_GLOSSY_BUMPS: the holed panel behind the polished one).
// Such a ray is sent on as the face around the bump would send it: mirrored
// about the surface without its map, the mesh's smooth normal where the
// prepass drew it, read first since a ray above it is left as it is (every
// ray of a face with no normal map), and the triangle's from depth where
// the prepass's is not this face's (`face_normal`) or was not drawn.
fn kept_above(pixel: vec2<i32>, depth: f32, r: vec3<f32>) -> vec3<f32> {
    var face: vec3<f32>;
    if (params.camera.w > 0.5) {
        face = mesh_normal(textureLoad(motion_tex, pixel, 0).xy);
        if (dot(r, face) >= 0.0) {
            return r;
        }
        let flat = normal_at(pixel, depth);
        if (dot(face, flat) <= 0.7) {
            face = flat;
        }
    } else {
        face = normal_at(pixel, depth);
    }
    return mirrored_above(r, face);
}

// `r` on the side of the surface `face` faces: mirrored about it when it
// points into it.
fn mirrored_above(r: vec3<f32>, face: vec3<f32>) -> vec3<f32> {
    let into = dot(r, face);
    if (into >= 0.0) {
        return r;
    }
    return r - 2.0 * into * face;
}

// The nearest hit of the ray from `origin` along `dir`, between `least` and
// `reach` along it, of the two top levels: the scene's, then the posed
// faces' up to it. `t` is negative without one.
struct Near {
    t: f32,
    record: u32,
    primitive: u32,
    bary: vec2<f32>,
};

fn nearest(origin: vec3<f32>, dir: vec3<f32>, least: f32, reach: f32) -> Near {
    var near = Near(-1.0, 0u, 0u, vec2<f32>(0.0));
    var rq: ray_query;
    rayQueryInitialize(&rq, scene_tlas, RayDesc(0u, SOLID, least, reach, origin, dir));
    while (rayQueryProceed(&rq)) {
        if (stops(rayQueryGetCandidateIntersection(&rq), false, dir)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let hs = rayQueryGetCommittedIntersection(&rq);
    if (hs.kind != RAY_QUERY_INTERSECTION_NONE) {
        let h = hit_of(false, hs.instance_custom_data, hs.geometry_index, hs.primitive_index);
        near = Near(hs.t, h.record, h.primitive, hs.barycentrics);
    }
    if (params.mode.y > 0.5) {
        var rp: ray_query;
        rayQueryInitialize(&rp, posed_tlas, RayDesc(0u, SOLID, least, select(reach, near.t, near.t >= 0.0), origin, dir));
        while (rayQueryProceed(&rp)) {
            if (stops(rayQueryGetCandidateIntersection(&rp), true, dir)) {
                rayQueryConfirmIntersection(&rp);
            }
        }
        let hp = rayQueryGetCommittedIntersection(&rp);
        if (hp.kind != RAY_QUERY_INTERSECTION_NONE) {
            let h = hit_of(true, hp.instance_custom_data, hp.geometry_index, hp.primitive_index);
            near = Near(hp.t, h.record, h.primitive, hp.barycentrics);
        }
    }
    return near;
}

// The base colour of the metal under a pixel (rgb, its square root: 8 bits
// hold the dark ones) and 1, or 0 in a where none is found. A metal mirrors
// in its own colour (common.wgsl `shade_pbr`: its reflection starts from
// it), which the G-buffer does not hold: ssr.wgsl `fs_ssr_rt` weighs the
// reflection by it, where a dark metal mirrored as chrome does. The face
// is found again along the eye's ray, at the pixel's distance. What is no
// metal needs none.
fn base_under(world: vec3<f32>, v: vec3<f32>, dist: f32, metallic: f32) -> vec4<f32> {
    if (metallic < 0.01) {
        return vec4<f32>(0.0);
    }
    let slack = 0.02 + 0.01 * dist;
    let near = nearest(params.camera.xyz, -v, max(dist - slack, 0.0), dist + slack);
    if (near.t < 0.0) {
        return vec4<f32>(0.0);
    }
    let s = surface_at(near.record, near.primitive, near.bary, -v);
    let base = base_color(s.record, s.uv, log2(1.0 + dist)).rgb;
    return vec4<f32>(sqrt(clamp(base, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}

// What the ray from `start` along `toward` brings back (rgb), from a pixel
// `dist` from the eye, and 1 in a, or nothing where it meets nothing. Its
// light is worth all of it at first, then what each hit mirrors of it. A
// hit the view sees ends it with the scene copy's colour; one it does not
// is shaded here and, where it is a mirror, sends the ray on, `bounces`
// hits in all: a chrome ball behind the camera shows the room in a mirror,
// where it showed the sky's hemisphere. A ray that meets nothing after a
// mirror shows the sky as the view's mirrors do (rt_light.wgsl `sky_along`).
// `first` takes how far it went before its first hit, `HIT_FAR` without one.
fn traced(start: vec3<f32>, toward: vec3<f32>, dist: f32, bounces: u32, first: ptr<function, f32>) -> vec4<f32> {
    var origin = start;
    var dir = toward;
    var along = 0.0;
    var worth = vec3<f32>(1.0);
    var color = vec3<f32>(0.0);
    for (var bounce = 0u; bounce < bounces; bounce++) {
        let near = nearest(origin, dir, 0.0, params.mode.x);
        let t = near.t;
        if (t < 0.0) {
            // the first ray's miss is the caller's to answer; a later one's
            // is the sky
            if (bounce == 0u) {
                *first = HIT_FAR;
                return vec4<f32>(0.0);
            }
            color += worth * sky_along(params.lit, dir);
            break;
        }
        if (bounce == 0u) {
            *first = t;
        }
        let hit = origin + dir * t;
        let s = surface_at(near.record, near.primitive, near.bary, dir);
        var on_screen = seen(hit, s.normal);
        // the snow lying there (rt_snow.wgsl): lit here, on the screen or
        // not. The screen's colour lacks the flat snow (drawn after the
        // copy) and holds deep snow; brightening it by the snow's share
        // over the hit's texture went up to 12 times on a dark texture.
        let snow = snow_on_hit(params.lit, hit, s.normal);
        if (snow > 0.0) {
            on_screen = vec4<f32>(0.0);
        }
        color += worth * on_screen.rgb * on_screen.a;
        if (on_screen.a >= 0.999) {
            break;
        }
        along += t;
        // a coarser mip further along the ray, where a texel covers more
        let offset = 0.01 + 0.002 * (dist + along);
        let sent = hit_sent(s, hit, dir, t, log2(1.0 + along), offset, snow);
        worth *= 1.0 - on_screen.a;
        // behind the haze between the eye and the hit, as the scene copy's
        // colour is: what the hit sends and what it mirrors (an opaque
        // fullbright face is not hazed on a classic sky, object.wgsl
        // `fs_main`)
        let fullbright = (record_vec(s.record, RECORD_FLAGS).x & FLAG_FULLBRIGHT) != 0u;
        if (fullbright && params.lit.sunlit.w > 0.5) {
            color += worth * sent.body;
        } else {
            let clear = hit_hazed(params.lit, vec3<f32>(1.0), hit - params.camera.xyz) - hit_hazed(params.lit, vec3<f32>(0.0), hit - params.camera.xyz);
            color += worth * hit_hazed(params.lit, sent.body, hit - params.camera.xyz);
            worth *= clear;
        }
        worth *= sent.mirror;
        let onward = reflect(dir, s.normal);
        if (bounce + 1u == bounces || max(max(abs(worth.r), abs(worth.g)), abs(worth.b)) < MIRROR_MIN) {
            color += worth * mirrored_at(params.lit, hit, onward, 0.0);
            break;
        }
        origin = hit + s.normal * offset;
        dir = onward;
    }
    return vec4<f32>(color, 1.0);
}

// ---- The mirror ray's memory. A frame draws each pixel a little off its
// centre (the anti-aliasing's offset, another at each frame). Where the
// normal turns fast from one pixel to the next (the facets of a hammered or
// glittering relief seen close, a thin polished rod, a rim) that offset
// sends the mirror ray another way at each frame: a lamp is met at one
// frame and missed at the next, and the pixel sparkles in a still view,
// under any anti-aliasing (it is off without one). What such a pixel shows
// is the mean of what its width mirrors, which no single ray gives: it
// keeps last frame's reflection of its surface and takes a share of this
// frame's, as the glossy rays do, at the full resolution and with no
// filter across the relief, which the glossy ones cannot keep
// (`cs_gloss_filter`). A mirror whose normal holds still keeps nothing and
// shows each frame's ray as it is.

// The turn of the normal from a pixel to its neighbours (the length of
// their difference, radians for a small one) from which a mirror ray takes
// a memory, and the one from which the memory is as long as it may.
const MIRROR_TURN_FROM: f32 = 0.01;
const MIRROR_TURN_ALL: f32 = 0.05;
// The frames it averages at most.
const MIRROR_HISTORY: f32 = 16.0;
// How much deeper a neighbour is for it to be another surface behind this
// one's outline (the reversed depth's ratio).
const MIRROR_OUTLINE: f32 = 0.03;

// How far the normal `n` of `pixel` turns to its four neighbours' on its
// own surface; `MIRROR_TURN_ALL` for a thing a pixel wide, which has no
// neighbour of its own across it and whose normal turns all the way within
// the pixel. A flat mirror's edge, with the background on one side alone,
// turns no more than its face: it shows what moves in it at once.
fn mirror_turn(pixel: vec2<i32>, depth: f32, n: vec3<f32>) -> f32 {
    let last = vec2<i32>(params.screen.xy) - vec2<i32>(1);
    var turn = 0.0;
    // the neighbours behind the outline: left, right, up, down
    var behind = 0u;
    for (var i = 0u; i < 4u; i++) {
        let step = vec2<i32>(i32(i & 1u) * 2 - 1, 0);
        let q = clamp(pixel + select(step, step.yx, i >= 2u), vec2<i32>(0), last);
        let there = textureLoad(depth_tex, q, 0);
        // (reversed depth: a smaller one is further)
        if (there < depth * (1.0 - MIRROR_OUTLINE)) {
            behind |= 1u << i;
        } else if (there <= depth * (1.0 + MIRROR_OUTLINE)) {
            turn = max(turn, length(oct_decode(textureLoad(gbuf_tex, q, 0).xy) - n));
        }
    }
    if ((behind & 3u) == 3u || (behind & 12u) == 12u) {
        turn = max(turn, MIRROR_TURN_ALL);
    }
    return turn;
}

// How wide about its middle a reflection is taken for, over the spread of
// its rays (`movers_frames`).
const MOVER_CONE: f32 = 2.0;

// The frames the reflection seen from `p` along `dir`, its rays spread by
// `spread` about it, may average, `longest` where it shows nothing that
// moves. The history went by the eye's move alone: a vehicle's reflection
// in a polished floor stayed where it had been for half a second, a dark
// smear behind it. Where an end of a thing that moves goes through the
// reflection (x) it averages no more frames than the thing takes to leave
// the spread, as `GLOSS_DRIFT` has it for the eye, and grows its history
// again behind it. Between its ends (y) the reflection shows the same of it
// from frame to frame, unless its last few say otherwise.
fn movers_frames(p: vec3<f32>, dir: vec3<f32>, spread: f32, longest: f32) -> vec2<f32> {
    var most = vec2<f32>(longest);
    let count = min(u32(params.indirect.w), MOVERS);
    for (var i = 0u; i < count; i++) {
        let at = params.movers[3u * i];
        let size = params.movers[3u * i + 1u];
        let way = params.movers[3u * i + 2u].xy;
        let d = p - at.xyz;
        let o = vec3<f32>(dot(way, d.xy), way.x * d.y - way.y * d.x, d.z);
        let r = vec3<f32>(dot(way, dir.xy), way.x * dir.y - way.y * dir.x, dir.z);
        // the place of the ray nearest to the box
        var t = max(dot(-o, r), 0.0);
        for (var turn = 0u; turn < 3u; turn++) {
            t = max(dot(clamp(o + r * t, -size.xyz, size.xyz) - o, r), 0.0);
        }
        let q = o + r * t;
        let wide = MOVER_CONE * spread * t + at.w;
        if (distance(q, clamp(q, -size.xyz, size.xyz)) < wide) {
            let near = length(max(abs(o) - size.xyz, vec3<f32>(0.0)));
            let few = GLOSS_DRIFT * spread * max(near, 0.05) / at.w;
            most.y = min(most.y, few);
            if (abs(q.x) > size.x - wide) {
                most.x = min(most.x, few);
            }
        }
    }
    return most;
}

// The frames a mirror ray's memory averages on a surface whose normal turns
// by `turn` a pixel: none (1) under `MIRROR_TURN_FROM`, and no more than
// the eye's move lets the reflection stand still within what the pixel
// mirrors (`GLOSS_DRIFT`, as `cs_gloss` has it for a roughness's spread).
fn mirror_frames(turn: f32, v: vec3<f32>, world: vec3<f32>, moving: bool) -> f32 {
    var most = mix(1.0, MIRROR_HISTORY, smoothstep(MIRROR_TURN_FROM, MIRROR_TURN_ALL, turn));
    let turned = length(v - normalize(params.prev_camera.xyz - world));
    most = min(most, GLOSS_DRIFT * turn / max(turned, 1e-6));
    if (moving) {
        most = min(most, GLOSS_HISTORY_MOVING);
    }
    // (AURORA_RT_RAW: each frame's rays alone)
    if (params.gloss.w > 0.0) {
        most = min(most, params.gloss.w);
    }
    return max(most, 1.0);
}

// Whether last frame's pixel `q` held a mirror reflection of the surface
// `back` describes: what it kept in `was`.
fn mirror_held(q: vec2<i32>, back: Back, was: ptr<function, vec4<f32>>) -> bool {
    if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.screen.xy))) {
        return false;
    }
    let held = textureLoad(kept_tex, q, 0);
    *was = held;
    return held.a >= 1.0 && abs(held.a - 1.0 - back.expected) < back.tolerance;
}

// Last frame's mirror reflection of the surface at `back` (rgb, and 1 in a
// where there is one): between the four pixels around where it was, those
// that held it, or the nine nearest where none of them did (a rod a pixel
// wide, which the frame's offset shows in one pixel then in the next), as
// `gloss_kept`.
fn mirror_kept(back: Back) -> vec4<f32> {
    if (params.gloss.x < 0.5 || back.at.x < 0.0) {
        return vec4<f32>(0.0);
    }
    let c = back.at - vec2<f32>(0.5);
    let corner = vec2<i32>(floor(c));
    let f = c - floor(c);
    var sum = vec4<f32>(0.0);
    var was = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if (w < 1e-3 || !mirror_held(corner + o, back, &was)) {
            continue;
        }
        sum += vec4<f32>(was.rgb, 1.0) * w;
    }
    if (sum.a < 1e-3) {
        sum = vec4<f32>(0.0);
        let near = vec2<i32>(round(c));
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                if (mirror_held(near + vec2<i32>(x, y), back, &was)) {
                    sum += vec4<f32>(was.rgb, 1.0);
                }
            }
        }
    }
    if (sum.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(sum.rgb / sum.a, 1.0);
}

@compute @workgroup_size(8, 8)
fn cs_reflect(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    let g = textureLoad(gbuf_tex, pixel, 0);
    // reversed depth: 0 is the sky; rough surfaces keep the probes'
    if (depth <= 0.0 || g.z > GLOSS_ROUGH_MAX) {
        textureStore(out_tex, pixel, vec4<f32>(0.0));
        textureStore(out_base, pixel, vec4<f32>(0.0));
        tell(pixel, 0.0);
        return;
    }
    let world = unproject(pixel, depth);
    let n = oct_decode(g.xy);
    let v = normalize(params.camera.xyz - world);
    let dist = distance(world, params.camera.xyz);
    textureStore(out_base, pixel, base_under(world, v, dist, g.w));
    // (`cs_gloss` has the others, and `cs_gloss_filter` tells of them)
    if (g.z >= TRACED_ROUGH_MAX) {
        textureStore(out_tex, pixel, vec4<f32>(0.0));
        tell(pixel, 0.0);
        return;
    }
    let facing = normalize(n + v * max(FACING_MIN - dot(n, v), 0.0));
    let r = kept_above(pixel, depth, reflect(-v, facing));
    var first = 0.0;
    var now = traced(world + n * (0.01 + 0.002 * dist), r, dist, BOUNCES, &first);
    tell(pixel, first);
    let turn = select(mirror_turn(pixel, depth, n), 0.0, params.ab.y > 0.5);
    if (turn > MIRROR_TURN_FROM) {
        let back = back_from(pixel, prev_pixel_through(params.still_clip_from_clip, pixel, depth), world, dist);
        let frames = mirror_frames(turn, v, world, back.moving);
        // A ray that meets nothing leaves the pixel to the probes' image
        // (ssr.wgsl `fs_ssr_rt`): one frame's ray would, and the next one's
        // not. Here it brings that image itself, to be averaged with the
        // hits of the frames before.
        if (now.a <= 0.0 && frames > 1.0) {
            now = vec4<f32>(mirrored_at(params.lit, world, r, 0.0), 1.0);
        }
        let kept = mirror_kept(back);
        if (now.a > 0.0 && kept.a > 0.0) {
            // (one ray in many that meets a lamp would stay a bright spot
            // for as long as the memory: `gloss_capped`, as far as it
            // counts for less than a whole frame)
            let share = 1.0 / frames;
            now = vec4<f32>(mix(kept.rgb, mix(gloss_capped(now.rgb), now.rgb, share), share), 1.0);
        }
    }
    // (the distance from the eye beside the colour, for next frame's
    // `mirror_held`: 0 stays a ray that met nothing)
    textureStore(out_tex, pixel, vec4<f32>(now.rgb, select(0.0, 1.0 + dist, now.a > 0.0)));
}

// ---- The glossy reflections: the surfaces between a mirror and a matte
// one (a roughness of `TRACED_ROUGH_FADE` to `GLOSS_ROUGH_MAX`). A mirror
// ray gives them a sharp picture, cut up by their normal map, where their
// roughness spreads the light. Each half resolution pixel sends one ray a
// frame along a direction drawn as its roughness spreads them (`ggx_facet`),
// keeps the mean of the frames before (`gloss_kept`: the surface is found
// again as rt_history.wgsl `back_of` says) and its luminance's second
// moment, and rt_denoise.wgsl filters what noise is left; `cs_gloss_filter`
// brings the result to the full resolution. A frame with no history sends
// `params.gloss.y` rays instead of one. A ray that meets nothing brings
// nothing, and the share of those that met something is kept beside (the
// cover): the probes' reflection keeps the rest, the sky's as they have it.

fn unpack_normal(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((vec2<f32>(1.0) - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// `c` no brighter than `GLOSS_SAMPLE_MAX`, its colour kept (rt_gi.wgsl
// `capped`).
fn gloss_capped(c: vec3<f32>) -> vec3<f32> {
    let bounded = min(c, vec3<f32>(1.0e4));
    return bounded * min(1.0, GLOSS_SAMPLE_MAX / max(luma(bounded), 1e-6));
}

// A surface's glossy reflection of last frame: rgb, the frames it averages
// (0 without any), the second moment of its luminance and its cover.
struct GlossKept {
    color: vec3<f32>,
    count: f32,
    moment: f32,
    cover: f32,
    // one over how far its rays went (`out_reach`)
    reach: f32,
    // the mean luminance of its last few frames (`prev_fast`), read only on
    // a surface that moves
    fast: f32,
};

// Whether last frame's half resolution pixel `q` held the surface `back`
// describes, facing `n`, with a glossy reflection: its guide in `g`.
fn gloss_held(q: vec2<i32>, back: Back, n: vec3<f32>, g: ptr<function, vec4<f32>>) -> bool {
    if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.half.xy))) {
        return false;
    }
    let was = textureLoad(prev_guide, q, 0);
    *g = was;
    return was.z > 0.0 && abs(was.z - back.expected) < back.tolerance && dot(unpack_normal(was.xy), n) > 0.9;
}

// Last frame's glossy reflection of the surface at `back`, facing `n`:
// filtered between the four half resolution pixels around where it was,
// those that held it, or the nine nearest where none of them did (beside an
// outline once the view moves), as rt_gi.wgsl `kept`.
fn gloss_kept(back: Back, n: vec3<f32>) -> GlossKept {
    var k = GlossKept(vec3<f32>(0.0), 0.0, 0.0, 0.0, 0.0, 0.0);
    let moving = back.moving && params.ab.w > 0.5;
    if (params.gloss.x < 0.5 || back.at.x < 0.0) {
        return k;
    }
    // a half resolution pixel is the first of its 2×2
    let c = (back.at - vec2<f32>(0.5)) * 0.5;
    let corner = vec2<i32>(floor(c));
    let f = c - floor(c);
    var weight = 0.0;
    var g = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let w = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        if (w < 1e-3 || !gloss_held(corner + o, back, n, &g)) {
            continue;
        }
        k.color += textureLoad(prev_fed, corner + o, 0).rgb * w;
        k.count += textureLoad(prev_color, corner + o, 0).a * w;
        k.moment += g.w * w;
        k.cover += textureLoad(prev_cover, corner + o, 0).r * w;
        k.reach += textureLoad(prev_reach, corner + o, 0).r * w;
        if (moving) {
            k.fast += textureLoad(prev_fast, corner + o, 0).r * w;
        }
        weight += w;
    }
    if (weight < 1e-3) {
        weight = 0.0;
        let near = vec2<i32>(round(c));
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let q = near + vec2<i32>(x, y);
                if (!gloss_held(q, back, n, &g)) {
                    continue;
                }
                k.color += textureLoad(prev_fed, q, 0).rgb;
                k.count += textureLoad(prev_color, q, 0).a;
                k.moment += g.w;
                k.cover += textureLoad(prev_cover, q, 0).r;
                k.reach += textureLoad(prev_reach, q, 0).r;
                if (moving) {
                    k.fast += textureLoad(prev_fast, q, 0).r;
                }
                weight += 1.0;
            }
        }
    }
    if (weight > 0.0) {
        k.color /= weight;
        k.count /= weight;
        k.moment /= weight;
        k.cover /= weight;
        k.reach /= weight;
        k.fast /= weight;
    }
    return k;
}

// ---- Where a glossy reflection was last frame. What a polished face
// shows does not move across it as the face does when the eye moves: it
// moves as its image does, a point behind the face. A flat face's image is
// as far behind it as the ray went; one that bulges brings it nearer, one
// that is hollow sends it further, and differently along the plane the ray
// turns in and across it (Coddington's equations for a curved mirror seen
// at a slant: one over the image's distance is one over the ray's, plus
// twice the face's curvature over the cosine of the ray's angle along that
// plane, times it across), with the face's twist between the two. The eye
// that moves aside sees the reflection turn as that image does from where
// the eye is, and the one that moves nearer sees it from nearer. The idea
// is the virtual motion of NVIDIA's ReBLUR (Ray Tracing Gems II, chapter
// 49), with a curved mirror's own law for the face's shape.

// How far apart the shape of a face is taken (pixels each way).
const SHAPE_STEP: i32 = 4;
// The step of the prepass's normals, as a part of their packed values (16
// bit floats): two normals no further apart are one, so that a flat face is
// flat whatever their rounding, and a shape told from two that are is
// known to this much over the distance between them.
const NORMAL_GRAIN: f32 = 1.5e-3;
// The least part of a reflection's turn its image's place is taken to
// leave: twice what the rule is off by on a ball or a column (rt_shadows.rs
// `a_glossy_reflections_history_is_read_where_its_image_was`).
const IMAGE_DOUBT: f32 = 0.1;
// The nearest a ray's hit counts for in the mean of how far they went (m).
const REACH_NEAR: f32 = 0.01;

// The face's step (`along`) and its normal's turn (`turn`) between the two
// pixels `step` either side of `pixel`, or between the pixel and the one of
// them that lies on its face (`face`, at `here` from the eye, its packed
// normal `packed`) beside an edge: false where neither does.
fn shape_side(
    pixel: vec2<i32>,
    here: vec3<f32>,
    face: vec3<f32>,
    packed: vec2<f32>,
    step: vec2<i32>,
    along: ptr<function, vec3<f32>>,
    turn: ptr<function, vec3<f32>>,
) -> bool {
    var place = array<vec3<f32>, 2>(here, here);
    var normal = array<vec2<f32>, 2>(packed, packed);
    var found = false;
    for (var i = 0u; i < 2u; i++) {
        let q = pixel + step * select(-1, 1, i == 1u);
        if (any(q < vec2<i32>(0)) || any(q >= vec2<i32>(params.screen.xy))) {
            continue;
        }
        let d = textureLoad(depth_tex, q, 0);
        let p = textureLoad(motion_tex, q, 0).xy;
        if (d <= 0.0 || all(p == vec2<f32>(0.0))) {
            continue;
        }
        let at = from_eye(q, d);
        let off = at - here;
        if (abs(dot(off, face)) > 0.1 * length(off) || dot(mesh_normal(p), face) < 0.9) {
            continue;
        }
        place[i] = at;
        normal[i] = p;
        found = true;
    }
    *along = place[1] - place[0];
    let same = all(abs(normal[1] - normal[0]) <= NORMAL_GRAIN * max(abs(normal[1]), abs(normal[0])));
    *turn = select(mesh_normal(normal[1]) - mesh_normal(normal[0]), vec3<f32>(0.0), same);
    return found;
}

// The shape of the face at `pixel` along `t` and `b`, two directions on it
// at right angles: how fast its normal turns along `t`, along `b`, and from
// one towards the other (1/m, a bulge positive), from the prepass's smooth
// normals `SHAPE_STEP` pixels each way; `grain`, how much of a turn per
// metre those normals' rounding hides (none on a face they call flat).
// False where the prepass drew no normal of this face or the face does not
// go on both ways.
fn face_shape(
    pixel: vec2<i32>,
    here: vec3<f32>,
    face: vec3<f32>,
    t: vec3<f32>,
    b: vec3<f32>,
    shape: ptr<function, vec3<f32>>,
    grain: ptr<function, f32>,
) -> bool {
    let packed = textureLoad(motion_tex, pixel, 0).xy;
    if (all(packed == vec2<f32>(0.0)) || dot(mesh_normal(packed), face) < 0.99) {
        return false;
    }
    var d1 = vec3<f32>(0.0);
    var n1 = vec3<f32>(0.0);
    var d2 = vec3<f32>(0.0);
    var n2 = vec3<f32>(0.0);
    if (!shape_side(pixel, here, face, packed, vec2<i32>(SHAPE_STEP, 0), &d1, &n1)
        || !shape_side(pixel, here, face, packed, vec2<i32>(0, SHAPE_STEP), &d2, &n2)) {
        return false;
    }
    let g11 = dot(d1, d1);
    let g12 = dot(d1, d2);
    let g22 = dot(d2, d2);
    let det = g11 * g22 - g12 * g12;
    // (a face seen edge on: its two steps run the same way)
    if (det < 1e-4 * g11 * g22) {
        return false;
    }
    // `t` and `b` as so much of each step, and the normal's turn with them
    let part_t = vec2<f32>(g22 * dot(d1, t) - g12 * dot(d2, t), g11 * dot(d2, t) - g12 * dot(d1, t)) / det;
    let part_b = vec2<f32>(g22 * dot(d1, b) - g12 * dot(d2, b), g11 * dot(d2, b) - g12 * dot(d1, b)) / det;
    let turn_t = n1 * part_t.x + n2 * part_t.y;
    let turn_b = n1 * part_b.x + n2 * part_b.y;
    *shape = vec3<f32>(dot(t, turn_t), dot(b, turn_b), 0.5 * (dot(b, turn_t) + dot(t, turn_b)));
    let even = all(n1 == vec3<f32>(0.0)) && all(n2 == vec3<f32>(0.0));
    *grain = select(2.0 * NORMAL_GRAIN * max(max(packed.x, packed.y), 0.5) / sqrt(min(g11, g22)), 0.0, even);
    return true;
}

// Where last frame showed what the face at `pixel` reflects now (`face` its
// smooth normal, `v` towards the eye, `dist` from it, `inverse_reach` one
// over how far its rays went): `back`, the place on last frame's screen and
// the distance from last frame's eye of the face there. `doubt`: the part
// of the reflection's turn the place is unsure of for the normals' grain;
// `lever`: the same for one per metre more or less in `inverse_reach`.
// False where there is no such place: a face seen edge on or whose shape
// the prepass does not tell, an image that stands before its face (a hollow
// one seen from beyond its focus, where the reflection is upside down), a
// place off last frame's screen.
fn image_back(
    pixel: vec2<i32>,
    depth: f32,
    face: vec3<f32>,
    v: vec3<f32>,
    dist: f32,
    inverse_reach: f32,
    back: ptr<function, Back>,
    doubt: ptr<function, f32>,
    lever: ptr<function, f32>,
) -> bool {
    let c = dot(face, v);
    if (c < 0.05) {
        return false;
    }
    // `t`: along the plane the ray turns in, on the face; `b` across it
    let slant = v - face * c;
    var sine = length(slant);
    var t = slant / max(sine, 1e-6);
    if (sine < 1e-4) {
        // (seen straight on, every plane is that one)
        sine = 0.0;
        t = normalize(cross(face, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(face.x) > 0.7)));
    }
    let b = cross(face, t);
    let here = from_eye(pixel, depth);
    var shape = vec3<f32>(0.0);
    var grain = 0.0;
    if (!face_shape(pixel, here, face, t, b, &shape, &grain)) {
        return false;
    }
    // one over the image's distance, along `t`, along `b` and between them
    let k11 = inverse_reach + 2.0 * shape.x / c;
    let k22 = inverse_reach + 2.0 * shape.y * c;
    let k12 = 2.0 * shape.z;
    if (k11 < 0.0 || k22 < 0.0 || k11 * k22 - k12 * k12 < 0.0) {
        return false;
    }
    // The eye's move across the line of sight, along the two directions the
    // image is told by (`across`: `t` seen from the eye), and how far last
    // frame's eye was along that line.
    let across = (t - v * sine) / c;
    let moved = params.moved.xyz;
    let far = dist + dot(moved, v);
    if (far < 0.25 * dist) {
        return false;
    }
    let m = vec2<f32>(dot(moved, across), dot(moved, b));
    // the image seen from there: its light's spread at the eye, `far` on
    let a11 = 1.0 + far * k11;
    let a12 = far * k12;
    let a22 = 1.0 + far * k22;
    let y = vec2<f32>(a22 * m.x - a12 * m.y, a11 * m.y - a12 * m.x) / (a11 * a22 - a12 * a12);
    let w = vec2<f32>(k11 * y.x + k12 * y.y, k12 * y.x + k22 * y.y);
    // a point last frame's eye saw the reflection through, from the face's
    let off = across * (m.x - far * w.x) + b * (m.y - far * w.y);
    let seen = here + off;
    let at = screen_place(params.prev_clip_from_eye * vec4<f32>(seen, 1.0));
    if (at.x < 0.0) {
        return false;
    }
    // the face there: where that line of sight meets its plane
    let ray = seen - moved;
    let slope = dot(ray, face);
    if (slope > -1e-6) {
        return false;
    }
    let expected = length(ray) * dot(here - moved, face) / slope;
    *back = Back(at, expected, 0.02 + 0.03 * expected, false, false);
    // One per metre more in the image's nearness moves its place by this
    // much of what the surface's own place is off by, the least where the
    // image is nearest the face.
    let least = (k11 * k22 - k12 * k12) / max(k11 + k22, 1e-9);
    let swing = far / (1.0 + far * least);
    *lever = swing;
    *doubt = 2.0 * grain * swing;
    return true;
}

// Whether a pixel of this roughness takes a glossy reflection.
fn glossy(roughness: f32) -> bool {
    return roughness >= TRACED_ROUGH_FADE && roughness <= GLOSS_ROUGH_MAX;
}

@compute @workgroup_size(8, 8)
fn cs_gloss(@builtin(global_invocation_id) id: vec3<u32>) {
    let hp = vec2<i32>(id.xy);
    if (any(hp >= vec2<i32>(params.half.xy))) {
        return;
    }
    // the same pixel of each 2×2 at every frame (rt_gi.wgsl `cs_gi`)
    let pixel = hp * 2;
    let depth = textureLoad(depth_tex, pixel, 0);
    let g = textureLoad(gbuf_tex, pixel, 0);
    if (depth <= 0.0 || !glossy(g.z)) {
        textureStore(out_color, hp, vec4<f32>(0.0));
        textureStore(out_guide, hp, vec4<f32>(0.0));
        textureStore(out_cover, hp, vec4<f32>(0.0));
        return;
    }
    let world = unproject(pixel, depth);
    let n = oct_decode(g.xy);
    let v = normalize(params.camera.xyz - world);
    let dist = distance(world, params.camera.xyz);
    // The surface without its normal map: the rays stay on its side
    // (`kept_above`), start off it, and the history and the filter tell it
    // from the next by it, so that a normal map's grain does not part the
    // pixels of one face.
    let face = face_normal(pixel, normal_at(pixel, depth));
    let origin = ray_origin(world, face, dist);
    let alpha = g.z * g.z;
    let frame = u32(params.half.z);
    var back = back_from(pixel, prev_pixel_through(params.prev_clip_from_clip, pixel, depth), world, dist);
    // (`AURORA_RT_AB`'s `height` taken out)
    if (params.ab.x > 0.5) {
        back = back_of(pixel, world, dist);
    }
    var k = gloss_kept(back, face);
    // A pixel that lost its history in a frame that has one (a face
    // something moved away from, the edge a turn brings in) sends a first
    // frame's rays, fewer as the turn uncovers more (rt_shadows.rs
    // `gloss_fill_rays`): the frame's one ray left it a speck among its
    // settled neighbours until its history grew. Its rays are those of the
    // frames before, which it has not got: the next frames' would bring it
    // the same again.
    var rays = max(u32(params.gloss.y), 1u);
    let lost = k.count <= 0.0 && params.gloss.x > 0.5;
    if (lost) {
        rays = max(rays, u32(params.indirect.y));
    }
    var sum = vec3<f32>(0.0);
    var moment = 0.0;
    var met = 0.0;
    // one over how far the rays went, one that met nothing counting for
    // their reach
    var reached = 0.0;
    for (var i = 0u; i < rays; i++) {
        let facet = ggx_facet(n, v, alpha, disc_point(id.xy, select(frame + i, frame - i, lost)));
        let dir = mirrored_above(reflect(-v, facet), face);
        // one hit: what it mirrors is the probes' or the sky's, blurred as this is
        var first = 0.0;
        let seen = traced(origin, dir, dist, 1u, &first);
        reached += 1.0 / clamp(first, REACH_NEAR, params.mode.x);
        let light = gloss_capped(seen.rgb);
        sum += light;
        met += seen.a;
        let l = luma(light);
        moment += l * l;
    }
    // The frames the history averages: as many as it may for a wide spread,
    // fewer for a narrow one, and no more than the eye's move lets the
    // reflection stand still within its own spread (the angle the eye
    // turned about the surface is the one its reflection turned by).
    let turned = length(v - normalize(params.prev_camera.xyz - world));
    var most = mix(GLOSS_HISTORY_NARROW, params.half.w, smoothstep(0.0, GLOSS_HISTORY_ALPHA, alpha));
    let drift = GLOSS_DRIFT * alpha / max(turned, 1e-6);
    // Where that cuts the history short, on a face that stands still, the
    // history is read where the reflection's image was (`image_back`)
    // instead of where its surface was: what it shows there turned by no
    // more than the part of the eye's turn the image's place is unsure of,
    // from the grain of the normals its shape is told by and from how far
    // the rays went there against here. A pixel with little history of its
    // own cannot tell the second: its few rays' distances are noise.
    var held = drift;
    if (params.indirect.z > 0.5 && !back.moving && params.camera.w > 0.5 && params.gloss.x > 0.5 && drift < most) {
        var place: Back;
        var doubt = 0.0;
        var lever = 0.0;
        let near = select(reached / f32(rays), k.reach, k.count > 0.0);
        if (image_back(pixel, depth, face, v, dist, near, &place, &doubt, &lever)) {
            let there = gloss_kept(place, face);
            if (there.count > 0.0) {
                let sure = min(k.count / GLOSS_HISTORY_NARROW, 1.0);
                let longer = drift / max(IMAGE_DOUBT, doubt + lever * abs(there.reach - near) * sure);
                if (min(there.count, longer) > min(k.count, held)) {
                    k = there;
                    held = longer;
                }
            }
        }
    }
    most = min(most, held);
    // the frames a face whose reflection may be changing averages: a moving
    // one, and a still one that shows a thing that moves
    var short = select(most, GLOSS_HISTORY_MOVING, back.moving);
    if (!back.moving && params.indirect.w > 0.5) {
        let goes = movers_frames(world, reflect(-v, n), alpha, most);
        most = min(most, goes.x);
        short = min(max(goes.y, GLOSS_HISTORY_MOVING), most);
    }
    // the mean luminance of the last few frames (`out_fast`): the history's
    // own on a still surface
    var fast = -1.0;
    let changing = back.moving || short < most;
    if (changing && (params.ab.w < 0.5 || k.count <= 0.0)) {
        most = min(most, short);
    } else if (changing) {
        // its last few frames against a still surface's history of it
        // (rt_history.wgsl `settled_frames`)
        let now = sum / f32(rays);
        let few = min(k.count + f32(rays), max(GLOSS_HISTORY_MOVING, f32(rays)));
        fast = mix(k.fast, luma(now), f32(rays) / few);
        let long = min(k.count + f32(rays), max(most, f32(rays)));
        let slow = mix(luma(k.color), luma(now), f32(rays) / long);
        let spread_of = max(mix(k.moment, moment / f32(rays), f32(rays) / long) - slow * slow, 0.0);
        let sigma = sqrt(spread_of / few);
        most = min(most, settled_frames(slow, fast, sigma, most, short));
    }
    most = max(most, GLOSS_HISTORY_MIN);
    // (the cap last: a raw test wants each frame's rays alone, not the
    // floor above)
    if (params.gloss.w > 0.0) {
        most = min(most, params.gloss.w);
    }
    let count = min(k.count + f32(rays), max(most, f32(rays)));
    let share = f32(rays) / count;
    let mean = mix(k.color, sum / f32(rays), share);
    textureStore(out_color, hp, vec4<f32>(mean, count));
    textureStore(out_fast, hp, vec4<f32>(select(luma(mean), fast, fast >= 0.0), 0.0, 0.0, 0.0));
    textureStore(out_guide, hp, vec4<f32>(pack_normal(face), dist, mix(k.moment, moment / f32(rays), share)));
    textureStore(out_cover, hp, vec4<f32>(mix(k.cover, met / f32(rays), share), 0.0, 0.0, 0.0));
    // (a history that held none starts from this frame's)
    let before = select(reached / f32(rays), k.reach, k.count > 0.0);
    textureStore(out_reach, hp, vec4<f32>(mix(before, reached / f32(rays), share), 0.0, 0.0, 0.0));
}

// The glossy reflection at the full resolution: each pixel's from the half
// resolution ones around it that hold its surface (the same depth, the
// same way round), nearer ones first, as rt_gi.wgsl `cs_gi_filter`. The
// cover takes them from further around: the filter evened the light out,
// and the cover's own noise would show against it.
@compute @workgroup_size(8, 8)
fn cs_gloss_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = vec2<i32>(id.xy);
    if (any(pixel >= vec2<i32>(params.screen.xy))) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    if (depth <= 0.0 || !glossy(textureLoad(gbuf_tex, pixel, 0).z)) {
        textureStore(out_gloss, pixel, vec4<f32>(0.0));
        return;
    }
    let dist = distance(unproject(pixel, depth), params.camera.xyz);
    let face = face_normal(pixel, normal_at(pixel, depth));
    // a half resolution pixel is the first of its 2×2
    let centre = vec2<f32>(pixel) * 0.5;
    let base = vec2<i32>(floor(centre));
    let last = vec2<i32>(params.half.xy) - vec2<i32>(1);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    var cover = 0.0;
    var cover_weight = 0.0;
    let g = textureLoad(gbuf_tex, pixel, 0);
    let told = params.ab.z > 0.5 && g.z >= TRACED_ROUGH_MAX;
    var reach = 0.0;
    for (var y = -2; y <= 3; y++) {
        for (var x = -2; x <= 3; x++) {
            let q = base + vec2<i32>(x, y);
            if (any(q < vec2<i32>(0)) || any(q > last)) {
                continue;
            }
            let guide = textureLoad(gloss_guide, q, 0);
            if (guide.z <= 0.0) {
                continue;
            }
            let off = vec2<f32>(q) - centre;
            let far = dot(off, off);
            let same = exp(-abs(guide.z - dist) / (0.01 + 0.02 * dist))
                * pow(max(dot(unpack_normal(guide.xy), face), 0.0), 8.0);
            let w = exp(-far) * same;
            sum += textureLoad(gloss_color, q, 0).rgb * w;
            weight += w;
            if (told) {
                reach += textureLoad(gloss_reach, q, 0).r * w;
            }
            let wide = exp(-far / 4.0) * same;
            cover += textureLoad(gloss_cover, q, 0).r * wide;
            cover_weight += wide;
        }
    }
    if (weight <= 1e-4) {
        textureStore(out_gloss, pixel, vec4<f32>(0.0));
        return;
    }
    textureStore(out_gloss, pixel, vec4<f32>(sum / weight, cover / cover_weight));
    // (a pixel the mirror rays shade too keeps their own distance)
    if (g.z >= TRACED_ROUGH_MAX) {
        tell(pixel, weight / max(reach, 1e-9));
    }
}
