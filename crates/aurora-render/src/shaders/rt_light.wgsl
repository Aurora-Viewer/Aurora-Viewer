// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/deferredUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     Copyright (c) 2018 Sascha Willems
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class3/deferred/multiPointLightF.glsl
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl,
//   newview/app_settings/shaders/class3/deferred/hazeF.glsl,
//   newview/llvowlsky.cpp,
//   newview/app_settings/shaders/class1/deferred/skyV.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl,
//   newview/app_settings/shaders/class1/environment/srgbF.glsl
//     Copyright (C) 2005-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// The light at a traced hit, which the reflections and the GI share
// (rt_shadows.rs `source`). Each shader that takes it declares `scene_tlas`
// and `posed_tlas` (the scene's and the posed faces' top levels), and
// `lights`, the frame's point lights (an array of `Light`).

const PI: f32 = 3.14159265;

// The frame's light (common.wgsl `FrameU`).
struct HitLight {
    // xyz towards the sun or moon (unit), w 1 when it is up.
    light: vec4<f32>,
    // the sun's radiance and the hemisphere's ambient
    sun_color: vec4<f32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    ground_color: vec4<f32>,
    // A classic sky's own light, the frame's constants of common.wgsl
    // `ll_atmos_core` (rt_hit_light.rs). rgb: the sun's light on objects
    // (`sunlit`, sRGB-like); w: the sky's lighting model, 0 the tone-mapped
    // one the colours above are for, 1 classic, 2 linear (`frame.sky_ll.x`).
    sunlit: vec4<f32>,
    // rgb: the sky's ambient (`amblit`, sRGB-like); w: 1 for the linear
    // model's coloured ambient (common.wgsl `colored_sky_ambient`).
    amblit: vec4<f32>,
    // The haze between the eye and a point (`hit_hazed`). rgb: what it
    // takes of a colour, per metre; w: the altitude it is limited to.
    haze_fade: vec4<f32>,
    // rgb: the air's own light, w: the sky's HDR scale.
    haze_air: vec4<f32>,
    // rgb: the sun's light in the haze, w: the glow's size.
    haze_sun: vec4<f32>,
    // xyz: the light's clamped direction (`lightnorm`), w: the glow's focus.
    haze_glow: vec4<f32>,
    // x: the sun's or moon's glow factor, y: the share of the sun's light
    // its shadows let through (common.wgsl `frame.soft.y`), z and w: the
    // sky dome's offset and radius (w 0: no dome, a studio sky).
    more: vec4<f32>,
    // The sky's colour along a direction (`sky_along`), the frame's
    // `sky_sunlight`, `sky_ambient`, `sky_blue_horizon` and
    // `sky_blue_density`. rgb: the sun's light, w: the clouds' shadow.
    air_sunlight: vec4<f32>,
    // rgb: the ambient, w: the density multiplier.
    air_ambient: vec4<f32>,
    // rgb: the blue horizon, w: the haze horizon.
    air_horizon: vec4<f32>,
    // rgb: the blue density, w: the haze density.
    air_density: vec4<f32>,
    // Aurora Weather's lying snow, for the hits (rt_snow.wgsl;
    // rt_hit_light.rs `snow_rows`): xy the weather memory's corner, z its
    // side (m; 0: no snow), w how far the snow is drawn (m).
    snow: vec4<f32>,
    // xyz: the eye the snow's distance is from.
    snow_eye: vec4<f32>,
    // rgb: the snow's tint (white by default).
    snow_tint: vec4<f32>,
    // Deep snow, where it is drawn: xy its centre, z its reach (m; 0: none).
    snow_deep: vec4<f32>,
};

// A light of the frame's list (the frame uniform's `lights`, in order).
struct Light {
    pos_radius: vec4<f32>,
    color_falloff: vec4<f32>,
    // x: the radius of the prim it shines from, y: 1 for a projector, z:
    // how far it moved since last frame (m), w: that prim's object index
    // plus one, 0 for none (rt_common.wgsl `shadows_but`).
    source: vec4<f32>,
    // A projector's: world to its texture (common.wgsl `projector_at`:
    // inside its frustum where z >= 0 and x / w, y / w are in 0..1), and
    // the apex of its frustum (xyz), which its rays aim at. Zero for a
    // point light.
    beam: mat4x4<f32>,
    apex: vec4<f32>,
};

// The point lights at a hit.
struct Lamps {
    // how many of `lights`
    count: u32,
    // their shadows are traced in the view (rt_lights.wgsl): here too
    shadowed: bool,
    // With shadows, a number in 0..1 that draws the one lamp whose ray is
    // traced, in proportion to its light (it then stands for them all: for
    // a light averaged over frames), or -1 for a ray to each lamp that
    // counts, `LAMP_RAYS` at most (a light shown as it is).
    chance: f32,
};

const HIT_LIGHTS: u32 = 64u;
const LAMP_RAYS: u32 = 4u;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

// A facet's normal of a surface of GGX roughness `alpha` (the roughness
// squared) facing `n`, drawn by the numbers `u` among those the eye sees
// along `v`, each as likely as it shows (Heitz 2018, "Sampling the GGX
// Distribution of Visible Normals"): the mirror rays about such facets are
// spread as the surface spreads the light.
fn ggx_facet(n: vec3<f32>, v: vec3<f32>, alpha: f32, u: vec2<f32>) -> vec3<f32> {
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.999);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    // the eye in the surface's frame, the surface stretched to a roughness of 1
    let vh = normalize(vec3<f32>(alpha * dot(v, t), alpha * dot(v, b), max(dot(v, n), 1e-4)));
    let lensq = vh.x * vh.x + vh.y * vh.y;
    let t1 = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-vh.y, vh.x, 0.0) / sqrt(max(lensq, 1e-12)), lensq > 1e-8);
    let t2 = cross(vh, t1);
    // a point of the disc the eye sees the half sphere as
    let r = sqrt(u.x);
    let phi = 2.0 * PI * u.y;
    let p1 = r * cos(phi);
    let s = 0.5 * (1.0 + vh.z);
    let p2 = (1.0 - s) * sqrt(max(1.0 - p1 * p1, 0.0)) + s * r * sin(phi);
    let nh = p1 * t1 + p2 * t2 + sqrt(max(1.0 - p1 * p1 - p2 * p2, 0.0)) * vh;
    let h = normalize(vec3<f32>(alpha * nh.x, alpha * nh.y, max(nh.z, 0.0)));
    return normalize(t * h.x + b * h.y + n * h.z);
}

// The sky's ambient along `n` (common.wgsl `shade_pbr`'s hemisphere).
fn hemisphere(lit: HitLight, n: vec3<f32>) -> vec3<f32> {
    let up = n.z * 0.5 + 0.5;
    return mix(mix(lit.ground_color.rgb, lit.sky_horizon.rgb, clamp(up * 2.0, 0.0, 1.0)),
               lit.sky_zenith.rgb, clamp(up * 2.0 - 1.0, 0.0, 1.0));
}

// The sky's radiance along `dir`, without its clouds, as the view's faces
// mirror it: common.wgsl `sky_color`, `atmos_eval` and `dome_point` from the
// frame's constants in `lit`. The hemisphere is the sky's ambient, several
// times a classic sky's own colour: a mirror met by a ray sent it as its
// reflection, and lit what stands around it more than the same mirror does
// once the view shows it.
fn sky_along(lit: HitLight, dir: vec3<f32>) -> vec3<f32> {
    if (lit.more.w <= 0.0) {
        return hemisphere(lit, dir);
    }
    let d = normalize(dir);
    let r = lit.more.w;
    let h = lit.more.z * r;
    let b = h * d.z;
    var rel = d * (-b + sqrt(max(b * b - (h * h - r * r), 0.0))) + vec3<f32>(0.0, 0.0, 50.0);
    let max_y = lit.haze_fade.w;
    if (rel.z > 0.0) {
        rel *= max_y / rel.z;
    }
    if (rel.z < 0.0) {
        rel *= -32000.0 / rel.z;
    }
    let rel_norm = normalize(rel);
    let lightnorm = lit.haze_glow.xyz;
    let blue_density = lit.air_density.rgb;
    let haze_density = lit.air_density.w;
    let ambient = lit.air_ambient.rgb;
    let density_multiplier = lit.air_ambient.w;
    let cloud_shadow = lit.air_sunlight.w;
    var sunlight = lit.air_sunlight.rgb;
    let light_atten = (blue_density + vec3<f32>(haze_density * 0.25)) * (density_multiplier * max_y);
    var combined = max(abs(blue_density) + vec3<f32>(abs(haze_density)), vec3<f32>(1e-6));
    let blue = lit.air_horizon.rgb * (blue_density / combined);
    let haze = lit.air_horizon.w * (haze_density / combined);
    sunlight *= exp(-light_atten / max(1e-6, max(0.0, rel_norm.z) + lightnorm.z));
    combined = exp(-combined * (length(rel) * density_multiplier));
    let factor = lit.more.x;
    var glow = pow(max(1.0 - dot(d, lightnorm), 0.001) * lit.haze_sun.w, lit.haze_glow.w);
    glow = select(factor * (glow + 0.25), 0.0, factor < 1.0);
    var color = (blue * (sunlight + ambient) + haze * (sunlight * glow + ambient)) * (vec3<f32>(1.0) - combined);
    let under = ambient + max(vec3<f32>(0.0), vec3<f32>(1.0) - ambient) * (cloud_shadow * 0.5);
    sunlight *= max(0.0, 1.0 - cloud_shadow);
    let below = blue * (sunlight + under) + haze * (sunlight * glow + under);
    color += (below - color) * (vec3<f32>(1.0) - sqrt(sqrt(combined)));
    return srgb_to_linear(clamp(color * 2.0, vec3<f32>(0.0), vec3<f32>(5.0))) * lit.haze_air.w;
}

// What a face of this roughness mirrors of the open sky along `r` without a
// ray, as common.wgsl `shade_pbr` has it without probes: the sky, towards
// its hemisphere as the face is rougher.
fn sky_mirrored(lit: HitLight, r: vec3<f32>, roughness: f32) -> vec3<f32> {
    let rough = clamp(roughness, 0.0, 1.0);
    return mix(sky_along(lit, r), hemisphere(lit, r), rough) * (1.0 - 0.75 * rough);
}

// Whether nothing stops a ray from `origin` along `dir` within `reach`:
// the scene's faces, then the posed ones when `posed` (the alpha-masked
// faces tested at each candidate, rt_common.wgsl `stops`).
fn unblocked(origin: vec3<f32>, dir: vec3<f32>, reach: f32, posed: bool) -> bool {
    let ray = RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | SHADOW_CULL, SOLID, 0.0, reach, origin, dir);
    var rq: ray_query;
    rayQueryInitialize(&rq, scene_tlas, ray);
    while (rayQueryProceed(&rq)) {
        if (stops(rayQueryGetCandidateIntersection(&rq), false, dir)) {
            rayQueryConfirmIntersection(&rq);
        }
    }
    if (rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE) {
        return false;
    }
    if (!posed) {
        return true;
    }
    var rp: ray_query;
    rayQueryInitialize(&rp, posed_tlas, ray);
    while (rayQueryProceed(&rp)) {
        if (stops(rayQueryGetCandidateIntersection(&rp), true, dir)) {
            rayQueryConfirmIntersection(&rp);
        }
    }
    return rayQueryGetCommittedIntersection(&rp).kind == RAY_QUERY_INTERSECTION_NONE;
}

// The diffuse light point light `i` gives a face at `p` turned to `n`,
// unshadowed, before its base colour: common.wgsl's, over pi on a PBR face
// (`shade_pbr`) and over 3.25 on a legacy one (`ll_local_diffuse`). None
// from a projector, which lights its frustum through its texture.
fn lamp_light(i: u32, p: vec3<f32>, n: vec3<f32>, pbr: bool) -> vec3<f32> {
    let lt = lights[i];
    if (lt.source.y > 0.5) {
        return vec3<f32>(0.0);
    }
    let to_l = lt.pos_radius.xyz - p;
    let dist = length(to_l);
    let radius = lt.pos_radius.w;
    if (dist >= radius) {
        return vec3<f32>(0.0);
    }
    let nl = dot(n, to_l / max(dist, 1e-4));
    if (nl <= 0.0) {
        return vec3<f32>(0.0);
    }
    // common.wgsl `ll_light_atten`
    let f = max(lt.color_falloff.w, 0.0);
    let x = 1.0 - clamp((dist / radius + f) / (1.0 + f), 0.0, 1.0);
    return lt.color_falloff.rgb * (2.0 * x * x * nl / select(3.25, PI, pbr));
}

// The ray from `start` to point light `i`: xyz its direction, w how far it
// goes, up to the bounds of the light's own prim; w 0 from inside them. A
// hit of the indirect light or of a reflection stops there, where the
// view's own pixels trace on to the light past every face but its prim's
// (rt_lights.wgsl `light_ray`): a second ray for what the bounced
// light hardly shows.
fn lamp_ray(i: u32, start: vec3<f32>) -> vec4<f32> {
    let lt = lights[i];
    let to_l = lt.pos_radius.xyz - start;
    let dist = length(to_l);
    return vec4<f32>(to_l / max(dist, 1e-6), max(dist - max(lt.source.x, 0.05), 0.0));
}

// What the sun and the point lights bring a hit's surface.
struct Direct {
    // the sun's cosine on the face, 0 with the sun down or behind it
    nl: f32,
    // 1 where the sun's shadow ray met nothing, 0 in a shadow
    free: f32,
    // the point lights' light, over pi on a PBR face and over 3.25 on a
    // legacy one (`lamp_light`), their shadows in it
    lamps: vec3<f32>,
};

// `Direct` at a hit: the sun with a shadow ray (`offset` off the surface),
// and the point lights (`lamps`), with shadow rays where the view traces
// theirs.
fn hit_direct(lit: HitLight, s: Surface, hit: vec3<f32>, offset: f32, reach: f32, posed: bool, lamps: Lamps) -> Direct {
    var d = Direct(0.0, 0.0, vec3<f32>(0.0));
    let pbr = (record_vec(s.record, RECORD_FLAGS).x & FLAG_PBR) != 0u;
    // the shadow rays (xyz the direction, w how far), and what each brings
    // if nothing stops it: one loop traces them all, for a pass pays for
    // each ray query its shader holds. The sun's is the first.
    var to: array<vec4<f32>, 5>;
    var brings: array<vec3<f32>, 5>;
    var rays = 0u;
    let nl = dot(s.normal, lit.light.xyz);
    let sun = lit.light.w > 0.5 && nl > 0.0;
    if (sun) {
        d.nl = nl;
        to[0] = vec4<f32>(lit.light.xyz, reach);
        brings[0] = vec3<f32>(0.0);
        rays = 1u;
    }
    let start = hit + s.normal * offset;
    let count = min(lamps.count, HIT_LIGHTS);
    var all = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        all += lamp_light(i, hit, s.normal, pbr);
    }
    let total = dot(all, LUMA);
    if (!lamps.shadowed || total <= 0.0) {
        d.lamps += all;
    } else if (lamps.chance >= 0.0) {
        let goal = lamps.chance * total;
        var reached = 0.0;
        for (var i = 0u; i < count; i++) {
            let c = lamp_light(i, hit, s.normal, pbr);
            let l = dot(c, LUMA);
            reached += l;
            if (l > 0.0 && goal < reached) {
                to[rays] = lamp_ray(i, start);
                brings[rays] = c * (total / l);
                rays += 1u;
                break;
            }
        }
    } else {
        // a lamp counts from a fiftieth of the lamps' light here, wholly
        // from a tenth: its shadow comes in by degrees, so no line shows
        // where it starts to count
        let first = rays;
        for (var i = 0u; i < count; i++) {
            let c = lamp_light(i, hit, s.normal, pbr);
            let counts = smoothstep(0.02, 0.1, dot(c, LUMA) / total);
            if (counts > 0.0 && rays < first + LAMP_RAYS) {
                d.lamps += c * (1.0 - counts);
                to[rays] = lamp_ray(i, start);
                brings[rays] = c * counts;
                rays += 1u;
            } else {
                d.lamps += c;
            }
        }
    }
    for (var k = 0u; k < rays; k++) {
        if (to[k].w <= 0.0 || unblocked(start, to[k].xyz, to[k].w, posed)) {
            if (k == 0u && sun) {
                d.free = 1.0;
            } else {
                d.lamps += brings[k];
            }
        }
    }
    return d;
}

// common.wgsl `ll_linear_to_srgb`.
fn ll_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let cl = max(c, vec3<f32>(0.0));
    let lo = cl * 12.92;
    let hi = 1.055 * pow(cl, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, cl <= vec3<f32>(0.0031308));
}

// The diffuse colour a hit's surface sends back, lit as the view's pixels
// are by the frame's sky (object.wgsl `fs_main`), so that a face shaded
// here and the same face copied from the screen agree: a reflection or the
// indirect light must not change as what they show leaves the screen.
// `base` and `metallic`: the face's; `v`: towards where it is seen from;
// `ambient`: the sky's ambient there in the tone-mapped model, what hides
// the sky from the face taken out of it; `open`: the share of the sky's
// ambient that reaches the face, for the classic models, whose ambient is
// the sky's own; `around`: the light the faces around bounce onto it, over
// pi (common.wgsl `screen_indirect`).
//
// A sky with a reflection probe ambiance (`lit.sunlit.w` 0), common.wgsl
// `shade_pbr`: the sunlight over pi on a PBR face, a third of it on a
// legacy one. A classic sky (1) and a linear one (2), the Legacy Viewer's
// lighting as common.wgsl has it: `ll_classic_sun_ambient` for a legacy
// face, `ll_classic_pbr`'s diffuse for a PBR one, with softenLightF's
// final scale and multiPointLightF's (`ll_final_scale`, `ll_local_scale`).
// Not here: the ambient occlusion and the sun through a tinted pane, which
// are the view's.
fn hit_diffuse(lit: HitLight, base: vec3<f32>, metallic: f32, pbr: bool, n: vec3<f32>, v: vec3<f32>, d: Direct,
               ambient: vec3<f32>, open: f32, around: vec3<f32>) -> vec3<f32> {
    let model = lit.sunlit.w;
    // common.wgsl `shadow_lift`
    let lifted = d.free + (1.0 - d.free) * lit.more.y;
    if (model < 0.5) {
        if (pbr) {
            return base * (1.0 - metallic) * (ambient + lit.sun_color.rgb * (d.nl * lifted / PI) + d.lamps + around);
        }
        return base * (ambient + lit.sun_color.rgb * (d.nl * lifted / 3.0) + d.lamps + around);
    }
    let classic = model < 1.5;
    let final_scale = select(1.0, 1.1, classic);
    let local_scale = select(1.0, 0.9, classic);
    // common.wgsl `ll_ambient_lighting`
    let across = min(abs(dot(n, lit.light.xyz)), 1.0) * 0.5;
    let amblit = lit.amblit.rgb * (1.0 - across * across);
    // (`classic_shadowed` of a shadow that is 0 or 1)
    let sun = pow(d.nl, 1.2) * lifted;
    if (pbr) {
        // calcDiffuseSpecular: base x (1 - F0) x (1 - metallic)
        let color = base * 0.96 * (1.0 - metallic);
        let f0 = mix(vec3<f32>(0.04), base, metallic);
        let h = normalize(lit.light.xyz + v);
        let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(v, h), 0.0), 5.0);
        let irr = srgb_to_linear(amblit * (open * 0.9));
        let sun_light = srgb_to_linear(ll_linear_to_srgb(vec3<f32>(sun)) * lit.sunlit.rgb * (1.35 * 0.7));
        let final_sun = clamp(sun_light * (vec3<f32>(1.0) - fresnel) * color * lifted, vec3<f32>(0.0), vec3<f32>(10.0));
        let col = srgb_to_linear(ll_linear_to_srgb(irr * color) + ll_linear_to_srgb(final_sun) * 1.1) + color * around;
        // (`lamp_light` is over pi: pbrCalcPointLightOrSpotLight's diffuse)
        return col * final_scale + color * d.lamps * local_scale;
    }
    var light: vec3<f32>;
    if (classic) {
        light = srgb_to_linear(amblit * (open * 0.9) + ll_linear_to_srgb(vec3<f32>(sun)) * lit.sunlit.rgb * (1.35 * 0.7));
    } else {
        // linear mode: grey sky ambient, linear sunlight, plain lambert
        var sky = srgb_to_linear(amblit);
        if (lit.amblit.w < 0.5) {
            sky = vec3<f32>(dot(sky, LUMA));
        }
        light = sky * open + srgb_to_linear(lit.sunlit.rgb) * (d.nl * lifted);
    }
    return base * ((light + around) * final_scale + d.lamps * local_scale);
}

// A lit colour `col` at `rel` from the eye, behind the haze between them,
// as the view's pixels are (common.wgsl `ll_haze` of `ll_atmos`): the
// colour copied from the screen has it, so one shaded here takes it too.
fn hit_hazed(lit: HitLight, col: vec3<f32>, rel_in: vec3<f32>) -> vec3<f32> {
    var rel = rel_in;
    let max_y = lit.haze_fade.w;
    if (abs(rel.z) > max_y) {
        rel *= max_y / abs(rel.z);
    }
    let dir = normalize(rel + vec3<f32>(0.0, 0.0, 1e-6));
    let atten = exp(-lit.haze_fade.rgb * length(rel));
    var glow = dot(dir, lit.haze_glow.xyz) * max(0.0, dot(lit.light.xyz, dir));
    glow = max(1.0 - glow, 0.001) * lit.haze_sun.w;
    glow = clamp(pow(glow, lit.haze_glow.w), -100000.0, 100000.0) + 0.25;
    glow *= lit.more.x;
    let additive = min((lit.haze_air.rgb + lit.haze_sun.rgb * glow) * (vec3<f32>(1.0) - atten), vec3<f32>(10.0));
    return col * atten + srgb_to_linear(additive * 2.0) * lit.haze_air.w;
}
