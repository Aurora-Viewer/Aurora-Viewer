//! A light whose colour is below zero (a studio light that darkens) takes its
//! light away from what it falls on, and nothing else: no dark highlight, no
//! surface below black, no glow of its own dimmed. The production lighting
//! functions, run on the GPU.
use crate::blend_tests::{evaluate, shader_function};
use crate::light_skip_tests::{shader_struct, surroundings};

fn common() -> String {
    crate::common_wgsl().replace("\r\n", "\n")
}

fn object() -> String {
    crate::object_wgsl().replace("\r\n", "\n")
}

/// A polished metal, which has a highlight and no colour of its own, stays as
/// it is, and any other surface loses as much whether it is polished or not.
/// The same for a light through a picture with no red in it, whose red is 0.
#[test]
fn a_light_below_zero_leaves_no_dark_highlight_gpu() {
    let common = common();
    let mut source = String::from("const PI: f32 = 3.14159265359;\n") + &shader_struct(&common, "LightAt");
    for name in [
        "d_ggx",
        "v_smith",
        "f_schlick",
        "projector_ambiance",
        "lamp_glint",
        "pbr_local_light",
        "ll_pbr_light",
    ] {
        source += &shader_function(&common, name, &[]);
    }
    source += "
fn lit(classic: bool, color: vec3<f32>, a: f32, diffuse: f32) -> vec3<f32> {
    let n = vec3<f32>(0.0, 0.0, 1.0);
    var at: LightAt;
    at.atten = 0.8;
    at.shadow = 1.0;
    at.projector = true;
    at.l = normalize(vec3<f32>(0.1, 0.0, 1.0));
    at.color = color;
    if (classic) {
        return ll_pbr_light(at, n, n, vec3<f32>(0.9), a, 1.0, vec3<f32>(diffuse));
    }
    return pbr_local_light(at, n, n, vec3<f32>(0.9), a, 1.0, vec3<f32>(diffuse));
}
// v: the light's red, its green and its blue, 1 for the classic sky's
fn rule(v: vec4<f32>) -> f32 {
    let classic = v.w > 0.5;
    var out = 0u;
    if (any(lit(classic, v.xyz, 0.05, 0.0) > vec3<f32>(0.0))) { out |= 1u; }
    if (all(lit(classic, -v.xyz, 0.05, 0.0) == vec3<f32>(0.0))) { out |= 2u; }
    let polished = lit(classic, -v.xyz, 0.05, 0.5);
    let matt = lit(classic, -v.xyz, 1.0, 0.5);
    if (all(polished == matt)) { out |= 4u; }
    if (any(matt < vec3<f32>(0.0)) && all(matt <= vec3<f32>(0.0))) { out |= 8u; }
    return f32(out);
}";
    let cases = [
        [3.0, 3.0, 3.0, 0.0],
        [0.0, 2.0, 1.0, 0.0],
        [3.0, 3.0, 3.0, 1.0],
        [0.0, 2.0, 1.0, 1.0],
    ];
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    for (case, result) in cases.iter().zip(results) {
        let result = result as u32;
        assert_ne!(result & 1, 0, "a light above zero has a highlight: {case:?}");
        assert_ne!(result & 2, 0, "one below zero leaves a polished metal as it is: {case:?}");
        assert_ne!(
            result & 4,
            0,
            "it takes as much from a polished surface as from a matt one: {case:?}"
        );
        assert_ne!(result & 8, 0, "it takes light away: {case:?}");
    }
}

/// What shines without a colour of its own takes nothing from a light below
/// zero: a legacy face's highlight and the projector's picture in it, the wet
/// look's film, drops and water line, rain and wet ground.
#[test]
fn nothing_shines_dark_under_a_light_below_zero_gpu() {
    let (common, object) = (common(), object());
    let env = include_str!("shaders/env.wgsl").replace("\r\n", "\n");
    let mut source = surroundings(&common) + &shader_function(&common, "projector_image_at", &[]) + &shader_struct(&object, "WetLobes");
    for name in [
        "ll_light_func",
        "ll_spec",
        "add_light_glare",
        "add_local_highlight",
        "add_projector_highlight",
        "legacy_local_spec",
        "legacy_local",
        "avatar_wet_sheen_lobe",
        "avatar_wet_bead_lobe",
        "avatar_wet_meniscus_lobe",
        "avatar_wet_local",
    ] {
        source += &shader_function(&object, name, &[]);
    }
    source += &shader_function(&object, "avatar_wet_lobes", &["WET_SHEEN", "WET_GLINT"]);
    source += &shader_function(&env, "rain_lamps", &[]);
    source += &shader_function(&env, "rain_wet_lamps", &[]);
    source += "
var<private> legacy_glare: f32 = 0.0;
fn legacy_finite(x: f32) -> f32 { return x; }
fn projector_specular(slot: u32, tc: vec2<f32>, blur: f32) -> vec4<f32> { return vec4<f32>(1.0); }
fn shine(which: f32, color: vec3<f32>) -> vec3<f32> {
    let place = vec3<f32>(12.0, -7.0, 30.0);
    let n = vec3<f32>(0.0, 0.0, 1.0);
    // a point light, then a projector whose picture stands in the reflection
    lamps = vec2<u32>(1u, 2u);
    frame.lights[0] = Light(vec4<f32>(place + vec3<f32>(0.2, 0.0, 3.0), 10.0), vec4<f32>(color, 0.5));
    frame.lights[1] = Light(vec4<f32>(place + vec3<f32>(-0.2, 0.0, 3.0), 10.0), vec4<f32>(color, 0.5));
    let scale = 0.005;
    frame.projectors[1].dir = vec4<f32>(0.0, 0.0, -1.0, 0.0);
    frame.projectors[1].origin = vec4<f32>(place + vec3<f32>(-0.2, 0.0, 4.0), 1.0);
    frame.projectors[1].params = vec4<f32>(0.5, 0.0, 0.0, 0.0);
    frame.projectors[1].matrix = mat4x4<f32>(
        vec4<f32>(scale, 0.0, 0.0, 0.0), vec4<f32>(0.0, scale, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, scale, 0.0), vec4<f32>(vec3<f32>(0.5) - scale * place, 1.0));
    let black = vec3<f32>(0.0);
    let spec = vec4<f32>(0.9, 0.7, 0.5, 0.5);
    let at = vec2<f32>(0.0);
    if (which < 0.5) { return legacy_local(black, spec, 0.6, n, n, place, at); }
    if (which < 1.5) { return legacy_local_spec(spec, 0.6, n, n, place, at); }
    if (which < 2.5) { return avatar_wet_local(place, n, at, WetLobes(n, 0.5, 0.0, 1.0, n, 1.0, n, 1.0)); }
    if (which < 3.5) { return rain_lamps(place, at, n); }
    return rain_wet_lamps(place, at, n, n, 0.1, 0.2);
}
// v: which of them, the light's red, green and blue
fn rule(v: vec4<f32>) -> f32 {
    var out = 0u;
    if (any(shine(v.x, v.yzw) > vec3<f32>(0.0))) { out |= 1u; }
    if (all(shine(v.x, -v.yzw) == vec3<f32>(0.0))) { out |= 2u; }
    return f32(out);
}";
    let cases: Vec<[f32; 4]> = (0..5)
        .flat_map(|which| [[which as f32, 3.0, 3.0, 3.0], [which as f32, 0.0, 2.0, 1.0]])
        .collect();
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    for (case, result) in cases.iter().zip(results) {
        let result = result as u32;
        assert_ne!(result & 1, 0, "it shines under a light above zero: {case:?}");
        assert_ne!(result & 2, 0, "it takes nothing from one below zero: {case:?}");
    }
}

/// A light below zero dims what lights a surface and leaves its hue, under
/// either sky, a coloured lamp beside it or not: the same taken from each
/// colour turned the edge of a shade green. The strongest leave it black, not
/// below, and a glowing face its own glow (`darkened`).
#[test]
fn a_light_below_zero_darkens_a_surface_to_black_at_most_gpu() {
    let common = common();
    let mut source = surroundings(&common) + &shader_function(&common, "shade_pbr", &[]);
    for name in ["ll_classic_sun_ambient", "ll_final_scale", "ll_local_diffuse", "ll_classic_diffuse"] {
        source += &shader_function(&common, name, &[]);
    }
    source += "
fn surface(which: f32, lamp: vec3<f32>, light: f32, base: vec3<f32>) -> vec3<f32> {
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    frame.sun_color = vec4<f32>(2.0, 1.8, 1.5, 1.0);
    frame.ground_color = vec4<f32>(0.1, 0.09, 0.08, 1.0);
    frame.sky_horizon = vec4<f32>(0.5, 0.6, 0.7, 1.0);
    frame.sky_zenith = vec4<f32>(0.2, 0.3, 0.6, 1.0);
    // (two lamps: the projector here has an ambiance whatever its light)
    lamps = vec2<u32>(3u, 0u);
    frame.lights[0].color_falloff = vec4<f32>(lamp, 0.5);
    frame.lights[1].color_falloff = vec4<f32>(vec3<f32>(light), 0.5);
    let n = normal_at(0.0);
    let at = vec2<f32>(0.0);
    if (which < 0.5) { return shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, vec3<f32>(0.0), 1.0, at, false); }
    if (which < 1.5) { return shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, vec3<f32>(0.0), 1.0, at, true); }
    let a = LLAtmos(vec3<f32>(1.2, 1.1, 0.9), vec3<f32>(0.3, 0.35, 0.5), vec3<f32>(0.01), vec3<f32>(0.9));
    return ll_classic_diffuse(base, n, vec3<f32>(0.0), 1.0, at, a);
}
// v: which surface, the light's strength, the grey, 1 for an orange lamp
fn rule(v: vec4<f32>) -> f32 {
    let base = vec3<f32>(v.z);
    let lamp = vec3<f32>(6.0, 3.0, 0.5) * v.w;
    let without = surface(v.x, lamp, 0.0, base);
    let sky = capture_sky;
    let dark = surface(v.x, lamp, v.y, base);
    let sky_left = capture_sky;
    var out = 0u;
    if (all(dark >= vec3<f32>(0.0))) { out |= 1u; }
    if (all(dark < without)) { out |= 2u; }
    let glow = vec3<f32>(0.4, 0.2, 0.0);
    lamps_taken = vec3<f32>(-v.y);
    if (all(darkened(without + glow, glow) >= glow)) { out |= 4u; }
    // (nothing taken, nothing changed)
    lamps_taken = vec3<f32>(0.0);
    if (all(darkened(without + glow, glow) == without + glow)) { out |= 8u; }
    let left = dark / without;
    if (max(left.r, max(left.g, left.b)) - min(left.r, min(left.g, left.b)) < 1e-3) { out |= 16u; }
    if (all(dark > vec3<f32>(0.0))) { out |= 32u; }
    // (the capture's alpha, taken from its colour: common.wgsl `capture_sky`)
    if (all(abs(sky_left * without - sky * dark) < vec3<f32>(1e-5))) { out |= 64u; }
    return f32(out);
}";
    let cases: Vec<[f32; 4]> = (0..3)
        .flat_map(|which| [-0.3, -3.25, -300.0].map(|light| [which as f32, light, 0.5]))
        .flat_map(|[which, light, grey]| [0.0, 1.0].map(|lamp| [which, light, grey, lamp]))
        .collect();
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    for (case, result) in cases.iter().zip(results) {
        let result = result as u32;
        assert_ne!(result & 1, 0, "never below black: {case:?}");
        assert_ne!(result & 2, 0, "darker than without the light: {case:?}");
        assert_ne!(result & 4, 0, "a face keeps its own glow: {case:?}");
        assert_ne!(result & 8, 0, "nothing taken changes nothing: {case:?}");
        assert_ne!(result & 16, 0, "the hue stays: {case:?}");
        assert_ne!(result & 64, 0, "the sky's part is dimmed as the rest: {case:?}");
        assert_eq!(result & 32 != 0, case[1] > -300.0, "black under the strongest alone: {case:?}");
    }
    // the surfaces that add the lights themselves go through it
    let (object, env) = (object(), include_str!("shaders/env.wgsl").replace("\r\n", "\n"));
    assert_eq!(env.matches("= darkened(").count(), 3);
    assert_eq!(object.matches("col = face_shown(").count(), 1);
}

/// At a hit of ray tracing, a light below zero takes its light as it is and
/// draws no ray: the others keep the rays, and so the shadows, that they have
/// without it.
#[test]
fn a_light_below_zero_draws_no_ray_at_a_hit_gpu() {
    let light = include_str!("shaders/rt_light.wgsl").replace("\r\n", "\n");
    let plan = include_str!("shaders/rt_hit_plan.wgsl").replace("\r\n", "\n");
    let mut source = String::from(
        "struct HitLight { light: vec4<f32> };
struct Surface { normal: vec3<f32>, record: u32 };
const RECORD_FLAGS: u32 = 0u;
const LAMP_RAYS: u32 = 4u;
const HIT_LIGHTS: u32 = 64u;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
var<private> beams: array<f32, 3>;
fn hit_uses_pbr(record: u32, flags: u32) -> bool { return true; }
fn record_vec(record: u32, i: u32) -> vec4<u32> { return vec4<u32>(0u); }
fn lamp_light(i: u32, p: vec3<f32>, n: vec3<f32>, pbr: bool) -> LampLight { return LampLight(vec3<f32>(beams[i]), vec3<f32>(0.0)); }
// (w: which light the ray goes to, from 1)
fn lamp_ray(i: u32, start: vec3<f32>) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 1.0, f32(i) + 1.0); }
",
    );
    for name in ["LampLight", "Lamps", "Direct"] {
        source += &shader_struct(&light, name);
    }
    source += &format!(
        "
// v: the first light, 0 for no shadows, 1 for a ray drawn by chance, 2 for a
// ray each; that chance; 0 for what the hit is lit by in all, 1 for how many
// rays there are, 2 for how many of them go to the first light
fn rule(v: vec4<f32>) -> f32 {{
    beams = array<f32, 3>(v.x, 1.0, 0.5);
    let lit = HitLight(vec4<f32>(0.0));
    let s = Surface(vec3<f32>(0.0, 0.0, 1.0), 0u);
    let hit = vec3<f32>(0.0);
    let offset = 0.0;
    let reach = 100.0;
    let lamps = Lamps(3u, v.y > 0.5, select(v.z, -1.0, v.y > 1.5));
{plan}
    var light = d.lamps.x - d.taken;
    var first = 0.0;
    for (var k = 0u; k < rays; k++) {{
        light += brings[k].x;
        if (to[k].w == 1.0) {{ first += 1.0; }}
    }}
    if (v.w < 0.5) {{ return light; }}
    return select(first, f32(rays), v.w < 1.5);
}}"
    );
    // (a quarter of what the others give, then more than all of it)
    for first in [-0.375, -4.0] {
        for (mode, chance, rays) in [(0.0, 0.0, 0.0), (1.0, 0.2, 1.0), (1.0, 0.9, 1.0), (2.0, 0.0, 2.0)] {
            let cases = [0.0, 1.0, 2.0].map(|what| [first, mode, chance, what]);
            let Some(found) = evaluate(&source, &cases) else {
                return;
            };
            assert!((found[0] - (first + 1.5)).abs() < 1e-5, "{first}, {mode}, {chance}: {found:?}");
            assert_eq!((found[1], found[2]), (rays, 0.0), "{first}, {mode}, {chance}");
        }
    }
}

/// `hit`, a face hit by a ray under the sky of `model`, of the colour `base`,
/// lit by `lamps`, with `taken` by the lights below zero.
fn hits() -> String {
    let light = include_str!("shaders/rt_light.wgsl").replace("\r\n", "\n");
    let shared = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    let mut source = String::from(
        "const PI: f32 = 3.14159265;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
",
    );
    source += &shader_struct(&light, "HitLight");
    source += &shader_struct(&light, "Direct");
    let from = if light.contains("fn srgb_to_linear(") { &light } else { &shared };
    source += &shader_function(from, "srgb_to_linear", &[]);
    source += &shader_function(&light, "ll_linear_to_srgb", &[]);
    source += &shader_function(&light, "hit_darkened", &[]);
    source += &shader_function(&light, "hit_diffuse", &[]);
    source += "
fn hit(model: f32, pbr: bool, base: vec3<f32>, lamps: vec3<f32>, taken: f32) -> vec3<f32> {
    var lit: HitLight;
    let up = vec3<f32>(0.0, 0.0, 1.0);
    lit.light = vec4<f32>(up, 1.0);
    lit.sun_color = vec4<f32>(2.0, 1.8, 1.5, 0.0);
    lit.sunlit = vec4<f32>(1.2, 1.1, 0.9, model);
    lit.amblit = vec4<f32>(0.3, 0.35, 0.5, 1.0);
    let d = Direct(1.0, 1.0, lamps, taken);
    return hit_diffuse(lit, base, 0.0, pbr, up, up, d, vec3<f32>(0.2), 1.0, vec3<f32>(0.1));
}
";
    source
}

/// Nor is a hit ever below black, and it keeps its hue until then, under any of
/// the three lights of a sky.
#[test]
fn a_hit_is_black_at_most_under_a_light_below_zero_gpu() {
    let source = hits()
        + "
// v: the sky's model, 1 for a PBR face, what the lamps take, which channel
fn rule(v: vec4<f32>) -> f32 {
    let c = hit(v.x, v.y > 0.5, vec3<f32>(0.5, 0.4, 0.3), vec3<f32>(0.3, 0.1, 0.0), v.z);
    return select(select(c.g, c.b, v.w > 1.5), c.r, v.w < 0.5);
}";
    let faces: Vec<(f32, f32)> = (0..3).flat_map(|sky| [(sky as f32, 0.0), (sky as f32, 1.0)]).collect();
    let cases: Vec<[f32; 4]> = faces
        .iter()
        .flat_map(|&(sky, pbr)| [0.0, 0.1, 10.0].map(|taken| [sky, pbr, taken]))
        .flat_map(|[sky, pbr, taken]| [0.0, 1.0, 2.0].map(|channel| [sky, pbr, taken, channel]))
        .collect();
    let Some(found) = evaluate(&source, &cases) else {
        return;
    };
    for (face, lit) in faces.iter().zip(found.chunks(9)) {
        let (whole, dimmed, black) = (&lit[..3], &lit[3..6], &lit[6..]);
        let left: Vec<f32> = dimmed.iter().zip(whole).map(|(d, w)| d / w).collect();
        assert!(left.iter().all(|l| *l > 0.0 && *l < 1.0), "{face:?}: {lit:?}");
        assert!(left.iter().all(|l| (l - left[0]).abs() < 1e-3), "the hue stays, {face:?}: {left:?}");
        assert_eq!(black, [0.0; 3], "{face:?}");
    }
}

/// A hit is dimmed as the view dims the same face (common.wgsl `darkened`), a
/// red one under a blue lamp too: what is taken and what there is are weighed
/// as the face sends them back.
#[test]
fn a_hit_is_dimmed_as_the_view_dims_it_gpu() {
    let mut source = hits() + "var<private> lamps_taken: vec3<f32> = vec3<f32>(0.0);\n";
    for name in ["lamps_leave", "darkened"] {
        source += &shader_function(&common(), name, &[]);
    }
    source += "
// v: the sky's model, 1 for a PBR face, what the lamps take
fn rule(v: vec4<f32>) -> f32 {
    let pbr = v.y > 0.5;
    let base = vec3<f32>(0.9, 0.1, 0.05);
    let lamps = vec3<f32>(0.0, 0.2, 4.0);
    let whole = hit(v.x, pbr, base, lamps, 0.0);
    // (`ll_pbr_diffuse_color` and `ll_local_scale`)
    let color = base * select(1.0, 0.96, pbr && v.x > 0.5);
    lamps_taken = color * v.z * select(1.0, 0.9, v.x == 1.0);
    return distance(hit(v.x, pbr, base, lamps, v.z), darkened(whole, vec3<f32>(0.0))) / length(whole);
}";
    let cases: Vec<[f32; 4]> = (0..3)
        .flat_map(|sky| [0.0, 1.0].map(|pbr| [sky as f32, pbr]))
        .flat_map(|[sky, pbr]| [0.1, 0.4].map(|taken| [sky, pbr, taken, 0.0]))
        .collect();
    let Some(apart) = evaluate(&source, &cases) else {
        return;
    };
    for (case, apart) in cases.iter().zip(apart) {
        assert!(apart < 1e-4, "{apart}: {case:?}");
    }
}

/// A light that moves takes the history of the bounced light with it, one
/// below zero as much as its opposite.
#[test]
fn a_moving_light_below_zero_renews_the_bounced_light_as_its_opposite_gpu() {
    let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
    let source = String::from(
        "const PI: f32 = 3.14159265;
const HIT_LIGHTS: u32 = 64u;
struct Lit { sky_zenith: vec4<f32>, light: vec4<f32>, sun_color: vec4<f32> };
struct Params { lamps: vec4<f32>, lit: Lit };
struct Light { pos_radius: vec4<f32>, color_falloff: vec4<f32> };
var<private> params: Params;
var<private> lights: array<Light, 1>;
fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)); }
fn lamp_step(lt: Light, p: vec3<f32>, hit: bool) -> f32 { return 0.5; }
",
    ) + &shader_function(&gi, "lamps_fresh", &["LAMP_LAG"])
        + "
fn rule(v: vec4<f32>) -> f32 {
    params.lamps = vec4<f32>(1.0, 0.0, 1.0, 0.0);
    params.lit.sky_zenith = vec4<f32>(0.1);
    lights[0] = Light(vec4<f32>(0.0, 0.0, 2.0, 10.0), vec4<f32>(vec3<f32>(v.x), 0.5));
    return lamps_fresh(vec3<f32>(0.0), false, 0.03);
}";
    let Some(fresh) = evaluate(&source, &[[3.0, 0.0, 0.0, 0.0], [-3.0, 0.0, 0.0, 0.0]]) else {
        return;
    };
    assert!(fresh[0] > 0.03 && fresh[0] == fresh[1], "{fresh:?}");
}

/// The fog loses to a light below zero what its opposite would give it, in a
/// lamp's glow as in a projector's beam, and its faintest light is left out as
/// its opposite's.
#[test]
fn fog_loses_what_its_opposite_would_give_gpu() {
    let common = common();
    let fog = include_str!("shaders/fog.wgsl").replace("\r\n", "\n");
    let source = surroundings(&common)
        + "
fn fog_light_seen(p: vec3<f32>, light: vec3<f32>) -> f32 { return 1.0; }
fn fog_light_phase(c: f32, g: f32) -> f32 { return 1.0; }
" + &shader_function(&fog, "fog_local_light", &["FOG_LIGHT_GAIN"])
        + "
// v: the light, 0 for the lamp and 1 for the projector
fn rule(v: vec4<f32>) -> f32 {
    lamps = select(vec2<u32>(1u, 0u), vec2<u32>(0u, 1u), v.y > 0.5);
    let p = vec3<f32>(12.0, -7.0, 30.0);
    frame.lights[0] = Light(vec4<f32>(p + vec3<f32>(0.0, 0.0, 3.0), 10.0), vec4<f32>(vec3<f32>(v.x), 0.5));
    let scale = 0.005;
    frame.projectors[0].matrix = mat4x4<f32>(
        vec4<f32>(scale, 0.0, 0.0, 0.0), vec4<f32>(0.0, scale, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, scale, 0.0), vec4<f32>(vec3<f32>(0.5) - scale * p, 1.0));
    return fog_local_light(p, vec3<f32>(1.0, 0.0, 0.0), vec2<f32>(0.0), 0.0).x - lamps_taken.x;
}";
    for which in [0.0, 1.0] {
        let cases = [3.25, -3.25, 1e-4, -1e-4].map(|light| [light, which, 0.0, 0.0]);
        let Some(lit) = evaluate(&source, &cases) else {
            return;
        };
        assert!(lit[0] > 0.0 && (lit[0] + lit[1]).abs() < 1e-5, "{which}: {lit:?}");
        assert_eq!((lit[2], lit[3]), (0.0, 0.0), "{which}");
    }
    // (and takes it from all the light there is, its hue left)
    assert!(fog.contains("light = darkened(light + fog_local_light(p, dir, uv * frame.screen.xy, g), vec3<f32>(0.0));"));
}

/// A face glows by its material's emissive, or by the mask in its picture: a
/// light below zero leaves both, whole or in part, and never brightens what
/// mirrors the sky over it.
#[test]
fn a_glowing_mask_keeps_its_glow_under_a_light_below_zero_gpu() {
    let (common, object) = (common(), object());
    let mut source = surroundings(&common) + &shader_function(&common, "ll_final_scale", &[]);
    for name in ["ll_light_func", "ll_spec", "legacy_light", "face_shown"] {
        source += &shader_function(&object, name, &[]);
    }
    source += "
var<private> legacy_glare: f32 = 0.0;
fn legacy_finite(x: f32) -> f32 { return x; }
fn legacy_finite3(c: vec3<f32>) -> vec3<f32> { return c; }
// v: the mask, the environment, what the light takes, the emissive
fn rule(v: vec4<f32>) -> f32 {
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    let n = normal_at(0.0);
    let view = normalize(n + vec3<f32>(0.2, 0.1, 0.4));
    let base = vec3<f32>(0.8, 0.5, 0.2);
    let lit = legacy_light(base * 0.4, base, v.x, vec4<f32>(0.0), v.y, n, view, vec3<f32>(0.0), vec2<f32>(0.0), 1.0, vec3<f32>(1.0), 1.0);
    lamps_taken = vec3<f32>(0.0);
    let without = face_shown(lit, vec3<f32>(0.0), vec3<f32>(v.w), base, v.x, v.y);
    lamps_taken = base * v.z;
    let dark = face_shown(lit, vec3<f32>(0.0), vec3<f32>(v.w), base, v.x, v.y);
    var out = 0u;
    if (all(abs(dark - without) < vec3<f32>(1e-4))) { out |= 1u; }
    if (all(dark <= without + vec3<f32>(1e-5)) && all(dark >= vec3<f32>(0.0))) { out |= 2u; }
    let glow = (base * v.x + vec3<f32>(v.w)) * ll_final_scale();
    if (all(dark >= glow - vec3<f32>(1e-4))) { out |= 4u; }
    return f32(out);
}";
    let mut cases = Vec::new();
    for mask in [0.0, 0.5, 1.0] {
        for env in [0.0, 0.3, 1.0] {
            for taken in [0.2, 20.0] {
                for emissive in [0.0, 0.3] {
                    cases.push([mask, env, taken, emissive]);
                }
            }
        }
    }
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    for (case, result) in cases.iter().zip(results) {
        let result = result as u32;
        assert_ne!(result & 2, 0, "neither brighter nor below black: {case:?}");
        if case[1] == 0.0 {
            assert_eq!(result & 1 != 0, case[0] == 1.0, "a sign that is all glow stays as it is: {case:?}");
            assert_ne!(result & 4, 0, "what glows of it stays: {case:?}");
        }
    }
}

/// Without a light below zero, a hit's light is left alone: a colour that is
/// not a number stays the one that is not.
#[test]
fn nothing_taken_leaves_a_hit_as_it_is_gpu() {
    let light = include_str!("shaders/rt_light.wgsl").replace("\r\n", "\n");
    let source = String::from("const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);\n")
        + &shader_function(&light, "hit_darkened", &[])
        + "
fn rule(v: vec4<f32>) -> f32 { return hit_darkened(v.xyz, v.w).y; }";
    let Some(green) = evaluate(&source, &[[f32::NAN, 0.5, 0.2, 0.0], [1.0, 0.5, 0.2, 0.0], [0.4, 0.4, 0.4, 0.1]]) else {
        return;
    };
    assert_eq!((green[0], green[1]), (0.5, 0.5));
    assert!((green[2] - 0.3).abs() < 1e-5, "{green:?}");
}
