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
    let none = vec3<f32>(0.0);
    if (which < 0.5) { return darkened(shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, none, 1.0, at, false), none); }
    if (which < 1.5) { return darkened(shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, none, 1.0, at, true), none); }
    let a = LLAtmos(vec3<f32>(1.2, 1.1, 0.9), vec3<f32>(0.3, 0.35, 0.5), vec3<f32>(0.01), vec3<f32>(0.9));
    return darkened(ll_classic_diffuse(base, n, none, 1.0, at, a), none);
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
}

/// Under water a light below zero leaves a surface as much of its light as out
/// of it: the depth dims what comes down from the surface, not the lamps' share,
/// which is dimmed with the rest first (`water_scene_lit`).
#[test]
fn a_light_below_zero_darkens_as_much_under_water_gpu() {
    let common = common();
    let source = surroundings(&common)
        + &shader_function(&common, "water_scene_lit", &[])
        + "
var<private> depth: vec3<f32> = vec3<f32>(1.0);
fn water_scene_light(p: vec3<f32>) -> vec3<f32> { return depth; }
fn shown(sky: vec3<f32>, lamp: vec3<f32>, taken: f32) -> vec3<f32> {
    lamps_taken = vec3<f32>(taken);
    let lit = darkened(sky + lamp, vec3<f32>(0.0));
    return water_scene_lit(lit, lamp * lamps_left, vec3<f32>(0.0));
}
// v: what the light takes, the lamp's strength, the channel
fn rule(v: vec4<f32>) -> f32 {
    let sky = vec3<f32>(0.3, 0.4, 0.5);
    let lamp = vec3<f32>(0.6, 0.3, 0.1) * v.y;
    let out = shown(sky, lamp, v.x) / shown(sky, lamp, 0.0);
    depth = vec3<f32>(0.2, 0.6, 0.8);
    let under = shown(sky, lamp, v.x) / shown(sky, lamp, 0.0);
    let apart = abs(under - out);
    return max(apart.r, max(apart.g, apart.b));
}";
    let cases: Vec<[f32; 4]> = [0.0, 0.1, 0.3, 9.0]
        .iter()
        .flat_map(|taken| [0.0, 0.5, 2.0].map(|lamp| [*taken, lamp, 0.0, 0.0]))
        .collect();
    let Some(apart) = evaluate(&source, &cases) else {
        return;
    };
    for (case, apart) in cases.iter().zip(apart) {
        assert!(apart < 1e-4, "{apart} more or less left under water: {case:?}");
    }
}

/// All that a surface shows is summed before a light below zero dims it: the
/// sun's caustics under water, the wet ground's sheen and the snow's with it,
/// and what a shiny legacy face mirrors under either sky.
#[test]
fn a_surface_is_darkened_once_all_it_shows_is_summed() {
    let (common, object, env) = (common(), object(), include_str!("shaders/env.wgsl").replace("\r\n", "\n"));
    let far = include_str!("shaders/far_terrain.wgsl").replace("\r\n", "\n");
    // (the shared shading leaves it to the surface's own)
    for name in ["shade_pbr", "ll_classic_diffuse"] {
        let shading = shader_function(&common, name, &[]);
        assert!(!shading.contains("darkened(") && !shading.contains("lamps_leave("), "{name}");
    }
    for (name, source) in [("object", &object), ("env", &env)] {
        let calls = source.matches(" = darkened(").count();
        assert_eq!(calls, if name == "object" { 2 } else { 6 }, "{name}.wgsl");
        for (at, _) in source.match_indices("ll_haze(") {
            let rest = &source[at..at + source[at..].find(';').expect("the call's end")];
            assert!(!rest.contains("caustic"), "{name}.wgsl adds the caustics past the dimming: {rest}");
        }
        // the lamps' share, which the depth leaves alone, is dimmed too
        for line in source.lines().filter(|l| l.contains("water_scene_lit(")) {
            assert!(line.contains("lamps_left") || line.contains(" own,"), "{name}.wgsl: {line}");
        }
        for line in source
            .lines()
            .filter(|l| l.contains("own = ") && (l.contains("local") || l.contains("lamps")))
        {
            assert!(line.contains("lamps_left"), "{name}.wgsl: {line}");
        }
    }
    assert!(far.contains("darkened(shade_pbr("));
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
fn lamp_light(i: u32, p: vec3<f32>, n: vec3<f32>, pbr: bool) -> LampLight { return LampLight(beams[i] * vec3<f32>(1.0, 0.5, 0.0), vec3<f32>(0.0)); }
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
// rays there are, 2 for how many of them go to the first light, 3 for the
// share of the green in what it takes
fn rule(v: vec4<f32>) -> f32 {{
    beams = array<f32, 3>(v.x, 1.0, 0.5);
    let lit = HitLight(vec4<f32>(0.0));
    let s = Surface(vec3<f32>(0.0, 0.0, 1.0), 0u);
    let hit = vec3<f32>(0.0);
    let offset = 0.0;
    let reach = 100.0;
    let lamps = Lamps(3u, v.y > 0.5, select(v.z, -1.0, v.y > 1.5));
{plan}
    var light = d.lamps.x - d.taken.x;
    var first = 0.0;
    for (var k = 0u; k < rays; k++) {{
        light += brings[k].x;
        if (to[k].w == 1.0) {{ first += 1.0; }}
    }}
    if (v.w < 0.5) {{ return light; }}
    if (v.w > 2.5) {{ return d.taken.y / d.taken.x; }}
    return select(first, f32(rays), v.w < 1.5);
}}"
    );
    // (a quarter of what the others give, then more than all of it)
    for first in [-0.375, -4.0] {
        for (mode, chance, rays) in [(0.0, 0.0, 0.0), (1.0, 0.2, 1.0), (1.0, 0.9, 1.0), (2.0, 0.0, 2.0)] {
            let cases = [0.0, 1.0, 2.0, 3.0].map(|what| [first, mode, chance, what]);
            let Some(found) = evaluate(&source, &cases) else {
                return;
            };
            assert!((found[0] - (first + 1.5)).abs() < 1e-5, "{first}, {mode}, {chance}: {found:?}");
            assert_eq!((found[1], found[2]), (rays, 0.0), "{first}, {mode}, {chance}");
            assert_eq!(found[3], 0.5, "it takes its own colour, {first}, {mode}, {chance}");
        }
    }
}

/// `hit`, a matt face hit by a ray under the sky of `model`, of the colour
/// `base`, lit by `lamps`, with `taken` by the lights below zero.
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
    source += "var<private> hit_taken: f32 = 0.0;\n";
    source += &shader_function(&light, "hit_left", &[]);
    source += &shader_function(&light, "hit_diffuse", &[]);
    source += "
fn hit(model: f32, pbr: bool, base: vec3<f32>, lamps: vec3<f32>, taken: vec3<f32>) -> vec3<f32> {
    var lit: HitLight;
    let up = vec3<f32>(0.0, 0.0, 1.0);
    lit.light = vec4<f32>(up, 1.0);
    lit.sun_color = vec4<f32>(2.0, 1.8, 1.5, 0.0);
    lit.sunlit = vec4<f32>(1.2, 1.1, 0.9, model);
    lit.amblit = vec4<f32>(0.3, 0.35, 0.5, 1.0);
    let d = Direct(1.0, 1.0, lamps, taken);
    let sent = hit_diffuse(lit, base, 0.0, pbr, up, up, d, vec3<f32>(0.2), 1.0, vec3<f32>(0.1));
    return sent * hit_left(sent);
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
    let c = hit(v.x, v.y > 0.5, vec3<f32>(0.5, 0.4, 0.3), vec3<f32>(0.3, 0.1, 0.0), vec3<f32>(v.z));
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
/// red one under a blue lamp too, by a light below zero that shines through a
/// blue picture as by a plain one: what is taken and what there is are weighed
/// as the face sends them back.
#[test]
fn a_hit_is_dimmed_as_the_view_dims_it_gpu() {
    let mut source = hits()
        + "var<private> lamps_taken: vec3<f32> = vec3<f32>(0.0);
var<private> lamps_left: f32 = 1.0;
var<private> capture_sky: vec3<f32> = vec3<f32>(0.0);
";
    for name in ["lamps_leave", "darkened"] {
        source += &shader_function(&common(), name, &[]);
    }
    source += "
// v: the sky's model, 1 for a PBR face, what the lamps take, 1 through a
// blue picture
fn rule(v: vec4<f32>) -> f32 {
    let pbr = v.y > 0.5;
    let taken = v.z * select(vec3<f32>(1.0), vec3<f32>(0.1, 0.3, 1.0), v.w > 0.5);
    let base = vec3<f32>(0.9, 0.1, 0.05);
    let lamps = vec3<f32>(0.0, 0.2, 4.0);
    let whole = hit(v.x, pbr, base, lamps, vec3<f32>(0.0));
    // (`ll_pbr_diffuse_color` and `ll_local_scale`)
    let color = base * select(1.0, 0.96, pbr && v.x > 0.5);
    lamps_taken = color * taken * select(1.0, 0.9, v.x == 1.0);
    return distance(hit(v.x, pbr, base, lamps, taken), darkened(whole, vec3<f32>(0.0))) / length(whole);
}";
    let cases: Vec<[f32; 4]> = (0..3)
        .flat_map(|sky| [0.0, 1.0].map(|pbr| [sky as f32, pbr]))
        .flat_map(|[sky, pbr]| [0.1, 0.4].map(|taken| [sky, pbr, taken]))
        .flat_map(|[sky, pbr, taken]| [0.0, 1.0].map(|picture| [sky, pbr, taken, picture]))
        .collect();
    let Some(apart) = evaluate(&source, &cases) else {
        return;
    };
    for (case, apart) in cases.iter().zip(apart) {
        assert!(apart < 1e-4, "{apart}: {case:?}");
    }
}

/// What stands around the two functions that say what a hit sends on
/// (gi_hit.wgsl `gi_shade_hit`, rt_reflect.wgsl `hit_sent`): a face that
/// mirrors `AROUND`, PBR or legacy (`pbr`), with `taken` by the lights below
/// zero, and glows by `GLOW`.
fn mirroring() -> String {
    let shared = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    let sample = include_str!("shaders/gi_sample.wgsl").replace("\r\n", "\n");
    let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
    let hit = include_str!("shaders/gi_hit.wgsl").replace("\r\n", "\n");
    let mut source = hits() + &shader_struct(&shared, "Surface") + &shader_struct(&sample, "GiRead");
    source += "
const RECORD_FLAGS: u32 = 0u;
const FLAG_FULLBRIGHT: u32 = 1u;
const FLAG_LEGACY_MAT: u32 = 2u;
const SNOW_HIT_ROUGHNESS: f32 = 0.9;
const TRACED_ROUGH_FADE: f32 = 0.1;
const TRACED_ROUGH_MAX: f32 = 0.15;
const AROUND: vec3<f32> = vec3<f32>(0.6, 0.7, 0.9);
const GLOW: vec3<f32> = vec3<f32>(0.05, 0.02, 0.01);
var<private> pbr: bool = true;
var<private> rough: f32 = 0.05;
var<private> taken: f32 = 0.0;
struct Ambient { rgb: vec3<f32>, lit: vec3<f32> };
struct Lamps { count: u32, shadowed: bool, chance: f32 };
struct HitParams { lit: HitLight, mode: vec4<f32>, indirect: vec4<f32> };
var<private> params: HitParams;
fn record_vec(record: u32, i: u32) -> vec4<u32> { return vec4<u32>(FLAG_LEGACY_MAT); }
fn hit_uses_pbr(record: u32, flags: u32) -> bool { return pbr; }
fn emissive_color(record: u32, uv: vec2<f32>, lod: f32, plain: bool) -> vec3<f32> { return GLOW; }
fn base_color(record: u32, uv: vec2<f32>, lod: f32) -> vec4<f32> { return vec4<f32>(0.1, 0.2, 0.05, 1.0); }
fn snow_hit_albedo(lit: HitLight) -> vec3<f32> { return vec3<f32>(0.9); }
fn pbr_packed(record: u32, uv: vec2<f32>, lod: f32) -> vec3<f32> { return vec3<f32>(1.0, rough, 0.0); }
fn pbr_orm(record: u32, uv: vec2<f32>, lod: f32) -> vec3<f32> { return vec3<f32>(1.0, rough, 0.0); }
var<private> glossy: f32 = 0.2;
var<private> around_env: f32 = 0.0;
fn legacy_mirror(record: u32, grazing: f32, lit: vec3<f32>) -> LegacyMirror { return LegacyMirror(vec3<f32>(glossy), vec3<f32>(around_env), 0.6); }
fn sky_mirrored(lit: HitLight, r: vec3<f32>, roughness: f32) -> vec3<f32> { return AROUND; }
fn sky_along(lit: HitLight, dir: vec3<f32>) -> vec3<f32> { return AROUND; }
fn mirrored_at(lit: HitLight, p: vec3<f32>, r: vec3<f32>, roughness: f32) -> vec3<f32> { return AROUND; }
fn ambient_at(lit: HitLight, p: vec3<f32>, n: vec3<f32>) -> Ambient { return Ambient(vec3<f32>(0.2), vec3<f32>(0.0)); }
fn gi_read(p: vec3<f32>, n: vec3<f32>, v: vec3<f32>, lift: f32) -> GiRead { return GiRead(); }
fn gi_sky_share(r: GiRead) -> f32 { return 1.0; }
fn gi_bounced(r: GiRead) -> vec3<f32> { return vec3<f32>(0.0); }
fn hit_reach(lit: HitLight, open: f32) -> f32 { return open; }
fn sky_reach(lit: HitLight, open: f32) -> f32 { return open; }
fn bounced_share(lit: HitLight) -> f32 { return 1.0; }
fn larger_of(p: vec3<f32>, t: vec3<f32>, sent: vec3<f32>) -> vec3<f32> { return p; }
fn direct() -> Direct { return Direct(1.0, 1.0, vec3<f32>(0.3, 0.1, 0.0), vec3<f32>(taken)); }
fn hit_direct(lit: HitLight, s: Surface, hit: vec3<f32>, offset: f32, reach: f32, posed: bool, lamps: Lamps) -> Direct { return direct(); }
";
    source += &shader_struct(&shared, "LegacyMirror");
    source += &shader_struct(&reflect, "Beside");
    source += &shader_struct(&reflect, "Sent");
    source += &shader_function(&reflect, "hit_color", &[]);
    source += &shader_function(&reflect, "mirroring_left", &[]);
    source += &shader_function(&reflect, "hit_sent", &[]);
    source += &shader_function(&hit, "gi_shade_hit", &[]);
    source += "
// all a hit shows without its glow: of the indirect light, then of a
// reflection, what it mirrors met by the next ray or not
fn all_of(which: f32, by: f32) -> vec3<f32> {
    taken = by;
    var s: Surface;
    s.normal = vec3<f32>(0.0, 0.0, 1.0);
    let down = normalize(vec3<f32>(0.5, 0.0, -1.0));
    if (which < 0.5) {
        let base = base_color(0u, vec2<f32>(0.0), 0.0).rgb;
        return gi_shade_hit(params.lit, s, down, base, 0.0, 1.0, GiRead(), 1.0, vec3<f32>(0.2), direct()) - GLOW;
    }
    let sent = hit_sent(s, vec3<f32>(0.0), down, 1.0, 0.0, 0.01, 0.0, Beside(vec4<f32>(0.0), 1.0, 0.0));
    let classic = params.lit.sunlit.w > 0.5 && params.lit.sunlit.w < 1.5;
    return sent.body - GLOW * select(1.0, 1.1, classic) + sent.mirror * AROUND;
}
";
    source
}

/// What a hit mirrors is dimmed with the light it scatters, in the bounced
/// light as in a reflection, as the view dims both: no more is taken of a face
/// that mirrors than of a matt one, its hue stays, and it ends black. At any
/// reflection gain.
#[test]
fn a_hit_that_mirrors_is_dimmed_whole_gpu() {
    let source = mirroring()
        + "
// v: 0 for the indirect light and 1 for a reflection, the sky's model, the
// face (0 legacy, 1 a PBR mirror, 2 a rough PBR one), what the lamps take
fn rule(v: vec4<f32>) -> f32 {
    params.lit.clouds.z = GAIN;
    params.lit.light = vec4<f32>(0.0, 0.0, 1.0, 1.0);
    params.lit.sun_color = vec4<f32>(2.0, 1.8, 1.5, 0.0);
    params.lit.sunlit = vec4<f32>(1.2, 1.1, 0.9, v.y);
    params.lit.amblit = vec4<f32>(0.3, 0.35, 0.5, 1.0);
    pbr = v.z > 0.5;
    rough = select(0.05, 0.5, v.z > 1.5);
    let whole = all_of(v.x, 0.0);
    let left = all_of(v.x, v.w) / whole;
    // (the hue: each channel keeps the same share)
    if (max(left.r, max(left.g, left.b)) - min(left.r, min(left.g, left.b)) > 1e-3) { return -1.0; }
    // the luminance that went, over what the face takes of it
    let base = base_color(0u, vec2<f32>(0.0), 0.0).rgb;
    let color = base * select(1.0, 0.96, pbr && v.y > 0.5) * select(1.0, 0.9, v.y > 0.5 && v.y < 1.5);
    // (a legacy face keeps of its own light what its environment leaves,
    // and below a reflection gain of 1 that much more)
    let own = select(1.0 - 0.4 * min(GAIN, 1.0), 1.0, pbr);
    return dot(whole, LUMA) * (1.0 - left.g) / (dot(color, LUMA) * own * min(v.w, 1e3));
}";
    let faces: Vec<[f32; 3]> = [0.0, 1.0]
        .iter()
        .flat_map(|which| [0.0, 1.0, 2.0].map(|sky| [*which, sky]))
        .flat_map(|[which, sky]| [0.0, 1.0, 2.0].map(|face| [which, sky, face]))
        .collect();
    // Light balance's reflection gain: at 1, below it and above it
    for gain in [1.0_f32, 0.5, 0.0, 3.0] {
        let cases: Vec<[f32; 4]> = faces.iter().map(|[a, b, c]| [*a, *b, *c, 0.4]).collect();
        let Some(shares) = evaluate(&source.replace("GAIN", &format!("{gain:?}")), &cases) else {
            return;
        };
        for (case, share) in cases.iter().zip(shares) {
            assert!(
                (share - 1.0).abs() < 2e-3,
                "{share} of what the light takes went (-1: its hue changed): {case:?} at {gain}"
            );
        }
        let dark = source.replace("GAIN", &format!("{gain:?}")).replace("fn rule(", "fn before(")
            + "
    fn rule(v: vec4<f32>) -> f32 {
        before(v);
        let c = all_of(v.x, v.w);
        return max(abs(c.r), max(abs(c.g), abs(c.b)));
    }";
        let cases: Vec<[f32; 4]> = faces.iter().map(|[a, b, c]| [*a, *b, *c, 1e4]).collect();
        for (case, left) in cases.iter().zip(evaluate(&dark, &cases).expect("the GPU of the first")) {
            assert!(left < 1e-5, "{left} left under the strongest light: {case:?} at {gain}");
        }
    }
}

/// A legacy face's gloss and environment take the reflection gain each on its
/// own, as in the view: where the gloss takes light from the face (a
/// see-through pane lit above 1), a gain of 3 takes no more of it and still
/// brightens what the environment adds.
#[test]
fn a_legacy_hit_takes_the_reflection_gain_on_gloss_and_environment_apart_gpu() {
    let source = mirroring()
        + "
// what a legacy hit shows of `g` of gloss and `e` of environment at a gain
fn shown(which: f32, sky: f32, gain: f32, g: f32, e: f32) -> vec3<f32> {
    params.lit.clouds.z = gain;
    params.lit.light = vec4<f32>(0.0, 0.0, 1.0, 1.0);
    params.lit.sun_color = vec4<f32>(2.0, 1.8, 1.5, 0.0);
    params.lit.sunlit = vec4<f32>(1.2, 1.1, 0.9, sky);
    params.lit.amblit = vec4<f32>(0.3, 0.35, 0.5, 1.0);
    pbr = false;
    glossy = g;
    around_env = e;
    return all_of(which, 0.0);
}
// v: 0 for the indirect light and 1 for a reflection, the sky's model. At a
// gain of 3 the two together add what the gloss adds (below zero: as at 1)
// and what the environment adds at 3.
fn rule(v: vec4<f32>) -> f32 {
    let none = shown(v.x, v.y, 3.0, 0.0, 0.0);
    let both = shown(v.x, v.y, 3.0, -0.02, 0.02) - none;
    let gloss = shown(v.x, v.y, 1.0, -0.02, 0.0) - shown(v.x, v.y, 1.0, 0.0, 0.0);
    let env = shown(v.x, v.y, 3.0, 0.0, 0.02) - none;
    if (dot(both, LUMA) <= 1e-3) { return -1.0; }
    return distance(both, gloss + env);
}";
    let cases: Vec<[f32; 4]> = [0.0, 1.0]
        .iter()
        .flat_map(|which| [0.0, 1.0, 2.0].map(|sky| [*which, sky, 0.0, 0.0]))
        .collect();
    let Some(apart) = evaluate(&source, &cases) else {
        return;
    };
    for (case, apart) in cases.iter().zip(apart) {
        assert!((0.0..1e-5).contains(&apart), "{apart} (-1: nothing added): {case:?}");
    }
}

/// Below a reflection gain of 1 the environment covers the gloss of a legacy
/// face by so much less, at a traced hit as in the view (object.wgsl
/// `legacy_light`, which mixes by `env * min(gain, 1)` after the gloss). With
/// `legacy_mirror` itself, for a face of both.
#[test]
fn a_legacy_hit_covers_its_gloss_as_the_view_does_below_a_gain_of_1_gpu() {
    let shared = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    let stub = mirroring()
        .lines()
        .find(|line| line.starts_with("fn legacy_mirror("))
        .expect("the stand-in")
        .to_owned();
    let real = String::from(
        "const RECORD_LEGACY: u32 = 1u;
const RECORD_SPEC_COLOR: u32 = 2u;
var<private> glossiness: f32 = 0.0;
fn record_vecf(record: u32, i: u32) -> vec4<f32> {
    if (i == RECORD_LEGACY) { return vec4<f32>(0.0, 0.0, glossiness, around_env); }
    return vec4<f32>(1.0);
}
",
    ) + &shader_function(&shared, "legacy_mirror", &[]);
    let source = mirroring().replace(&stub, &real)
        + "
fn shown(which: f32, sky: f32, gain: f32, g: f32, e: f32) -> vec3<f32> {
    params.lit.clouds.z = gain;
    params.lit.light = vec4<f32>(0.0, 0.0, 1.0, 1.0);
    params.lit.sun_color = vec4<f32>(2.0, 1.8, 1.5, 0.0);
    params.lit.sunlit = vec4<f32>(1.2, 1.1, 0.9, sky);
    params.lit.amblit = vec4<f32>(0.3, 0.35, 0.5, 1.0);
    pbr = false;
    glossiness = g;
    around_env = e;
    return all_of(which, 0.0);
}
// v: 0 for the indirect light and 1 for a reflection, the sky's model, the
// gain. What the gloss and the environment of half a face add is taken at 1.
fn rule(v: vec4<f32>) -> f32 {
    let matte = shown(v.x, v.y, 1.0, 0.0, 0.0);
    let gloss = shown(v.x, v.y, 1.0, 1.0, 0.0) - matte;
    let env = shown(v.x, v.y, 1.0, 0.0, 0.5) - matte * 0.5;
    let cover = 1.0 - 0.5 * v.z;
    let view = matte * cover + (gloss * cover + env) * v.z;
    if (dot(gloss, LUMA) <= 1e-3) { return -1.0; }
    return distance(shown(v.x, v.y, v.z, 1.0, 0.5), view);
}";
    let cases: Vec<[f32; 4]> = [0.0, 1.0]
        .iter()
        .flat_map(|which| [0.0, 1.0, 2.0].map(|sky| [*which, sky]))
        .flat_map(|[which, sky]| [0.0, 0.25, 0.5, 0.75, 1.0].map(|gain| [which, sky, gain, 0.0]))
        .collect();
    let Some(apart) = evaluate(&source, &cases) else {
        return;
    };
    for (case, apart) in cases.iter().zip(apart) {
        assert!((0.0..1e-5).contains(&apart), "{apart} (-1: no gloss): {case:?}");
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
    source += &shader_function(
        &common,
        "frame_light_mode_z",
        &["FOLD_MORE", "MORE_MODES", "FOLD_LIGHT_MODE_Z", "DEBUG_PATH"],
    );
    source += &shader_function(&object, "legacy_light", &["LEGACY_NAN_CHECK"]);
    for name in ["ll_light_func", "ll_spec", "face_glow", "env_covers"] {
        source += &shader_function(&object, name, &[]);
    }
    source += "
var<private> legacy_glare: f32 = 0.0;
fn legacy_finite(x: f32) -> f32 { return x; }
fn legacy_finite3(c: vec3<f32>) -> vec3<f32> { return c; }
fn face(lit: vec3<f32>, emissive: vec3<f32>, base: vec3<f32>, v: vec4<f32>) -> vec3<f32> {
    return darkened((lit + emissive) * ll_final_scale(), face_glow(emissive, base, v.x, v.y) * ll_final_scale());
}
// v: the mask, the environment, what the light takes, the emissive
fn rule(v: vec4<f32>) -> f32 {
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    frame.sky_horizon.w = GAIN;
    let n = normal_at(0.0);
    let view = normalize(n + vec3<f32>(0.2, 0.1, 0.4));
    let base = vec3<f32>(0.8, 0.5, 0.2);
    let lit = legacy_light(base * 0.4, base, v.x, vec4<f32>(0.0), v.y, n, view, vec3<f32>(0.0), vec2<f32>(0.0), 1.0, vec3<f32>(1.0), 1.0);
    lamps_taken = vec3<f32>(0.0);
    let without = face(lit, vec3<f32>(v.w), base, v);
    lamps_taken = base * v.z;
    let dark = face(lit, vec3<f32>(v.w), base, v);
    var out = 0u;
    if (all(abs(dark - without) < vec3<f32>(1e-4))) { out |= 1u; }
    if (all(dark <= without + vec3<f32>(1e-5)) && all(dark >= vec3<f32>(0.0))) { out |= 2u; }
    let glow = (base * v.x + vec3<f32>(v.w)) * ll_final_scale();
    if (all(dark >= glow - vec3<f32>(1e-4))) { out |= 4u; }
    // what a reflection gain leaves of the mask's glow: below 1 the
    // environment covers that much less of the face
    let kept = (base * v.x * (1.0 - v.y * min(GAIN, 1.0)) + vec3<f32>(v.w)) * ll_final_scale();
    if (all(dark >= kept - vec3<f32>(1e-4))) { out |= 8u; }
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
    // (and the lamps' share of a face goes by the same cover)
    assert!(object.contains("* (1.0 - env_covers(m.legacy_env));"));
    // Light balance's reflection gain: at 1, and below it
    for gain in [1.0_f32, 0.5, 0.0] {
        let Some(results) = evaluate(&source.replace("GAIN", &format!("{gain:?}")), &cases) else {
            return;
        };
        for (case, result) in cases.iter().zip(results) {
            let result = result as u32;
            assert_ne!(result & 2, 0, "neither brighter nor below black: {case:?} at {gain}");
            assert_ne!(result & 8, 0, "what the gain leaves of the mask glows on: {case:?} at {gain}");
            if case[1] == 0.0 {
                assert_eq!(result & 1 != 0, case[0] == 1.0, "a sign that is all glow stays as it is: {case:?}");
                assert_ne!(result & 4, 0, "what glows of it stays: {case:?}");
            }
        }
    }
}

/// Without a light below zero, a hit's light is left alone: a colour that is
/// not a number stays the one that is not.
#[test]
fn nothing_taken_leaves_a_hit_as_it_is_gpu() {
    let light = include_str!("shaders/rt_light.wgsl").replace("\r\n", "\n");
    let source = String::from("const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);\nvar<private> hit_taken: f32 = 0.0;\n")
        + &shader_function(&light, "hit_left", &[])
        + "
fn rule(v: vec4<f32>) -> f32 { hit_taken = v.w; return (v.xyz * hit_left(v.xyz)).y; }";
    let Some(green) = evaluate(&source, &[[f32::NAN, 0.5, 0.2, 0.0], [1.0, 0.5, 0.2, 0.0], [0.4, 0.4, 0.4, 0.1]]) else {
        return;
    };
    assert_eq!((green[0], green[1]), (0.5, 0.5));
    assert!((green[2] - 0.3).abs() < 1e-5, "{green:?}");
}

/// The G-buffer's formats, as the shader rounds a channel's value to each, and
/// the steps of the metallic and of what is left there (`gbuf_steps`).
fn channels() -> [(&'static str, [u32; 2]); 3] {
    use wgpu::TextureFormat as F;
    let steps = |format| crate::renderer::gbuf_steps(format, true, true);
    [
        ("unpack2x16unorm(pack2x16unorm(vec2<f32>(x, 0.0))).x", steps(F::Rgba16Unorm)),
        ("unpack4x8unorm(pack4x8unorm(vec4<f32>(x, 0.0, 0.0, 0.0))).x", steps(F::Rgba8Unorm)),
        ("unpack2x16float(pack2x16float(vec2<f32>(x, 0.0))).x", steps(F::Rgba16Float)),
    ]
}

/// The production functions of that channel, `held` rounding a value to it.
fn channel(rounded: &str, [metal, left]: [u32; 2]) -> String {
    let common = common();
    format!(
        "struct Frame {{ light_projectors: vec4<u32> }};
var<private> frame: Frame;
const STEPS: vec2<u32> = vec2<u32>({metal}u, {left}u);
fn held(x: f32) -> f32 {{ return {rounded}; }}
"
    ) + &shader_function(&common, "metal_and_left", &[])
        + &shader_function(&common, "metal_left_of", &[])
}

/// The G-buffer's one channel gives back the metallic and what the lights below
/// zero leave, at each of its formats; without such a light, the very metallic
/// it was given. The passes that read the metallic alone find the same.
#[test]
fn the_metallic_and_what_is_left_share_a_channel_gpu() {
    let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
    let guides = include_str!("shaders/dlss_guides.wgsl").replace("\r\n", "\n");
    let levels = [0.0, 0.1, 0.33, 0.5, 0.71, 0.98, 1.0];
    for (rounded, steps) in channels() {
        let source = channel(rounded, steps)
            + &shader_function(&reflect, "metal_of", &[])
            + &shader_function(&guides, "metal_of", &[]).replace("metal_of", "metal_of_guides")
            + "
// v: the metallic, what is left, 0 with no light below zero, and what is read:
// the metallic, what is left, then how far off the two passes' metallic is
fn rule(v: vec4<f32>) -> f32 {
    let steps = select(vec2<u32>(0u), STEPS, v.z > 0.5);
    frame.light_projectors = vec4<u32>(0u, 0u, steps);
    let kept = held(metal_and_left(v.x, v.y));
    let back = metal_left_of(kept);
    if (v.w < 0.5) { return back.x; }
    if (v.w < 1.5) { return back.y; }
    return max(abs(metal_of(kept, steps) - back.x), abs(metal_of_guides(kept, steps) - back.x));
}";
        for on in [0.0, 1.0] {
            let pairs: Vec<[f32; 2]> = levels.iter().flat_map(|metal| levels.map(|left| [*metal, left])).collect();
            let read = |what: f32| {
                let cases: Vec<[f32; 4]> = pairs.iter().map(|[m, l]| [*m, *l, on, what]).collect();
                evaluate(&source, &cases)
            };
            let (Some(metals), Some(lefts), Some(apart)) = (read(0.0), read(1.0), read(2.0)) else {
                return;
            };
            for (i, [metal, left]) in pairs.into_iter().enumerate() {
                let case = format!("{steps:?}, {on}, {metal} and {left}: {} and {}", metals[i], lefts[i]);
                // (undimmed, the metallic is as fine as half the channel)
                let coarse = on > 0.5 && left < 1.0;
                let metal_step = if coarse { 1.0 / (steps[0] - 1) as f32 } else { 1.0 / 127.0 };
                assert!((metals[i] - metal).abs() <= metal_step * 0.51, "{case}");
                let expected = if on > 0.5 { left } else { 1.0 };
                assert!((lefts[i] - expected).abs() <= 0.51 / steps[1] as f32, "{case}");
                assert_eq!(apart[i], 0.0, "{case}");
                // a metal and what is none are exact, dimmed or not
                assert!(metal.fract() != 0.0 || metals[i] == metal, "{case}");
                assert!(left < 1.0 || lefts[i] == 1.0, "{case}");
            }
        }
        // what the channel is cleared to is what a matte face writes
        let matte = "
fn rule(v: vec4<f32>) -> f32 {
    frame.light_projectors = vec4<u32>(0u, 0u, STEPS);
    let back = metal_left_of(held(v.x));
    return select(back.x, back.y, v.y > 0.5);
}";
        let clear = crate::renderer::gbuf_matte(steps) as f32;
        let found = evaluate(
            &(channel(rounded, steps) + matte),
            &[[clear, 0.0, 0.0, 0.0], [clear, 1.0, 0.0, 0.0]],
        );
        assert_eq!(found, Some(vec![0.0, 1.0]), "{steps:?}");
        assert_eq!(crate::renderer::gbuf_matte([0, 0]), 0.0);
    }
    use wgpu::TextureFormat as F;
    for format in [F::Rgba16Unorm, F::Rgba8Unorm, F::Rgba16Float] {
        for (ssr, takes) in [(true, false), (false, true), (false, false)] {
            assert_eq!(crate::renderer::gbuf_steps(format, ssr, takes), [0, 0], "the channel as it was");
        }
    }
}

/// Every pass that writes that channel lays it out so, the matte faces' and the
/// sky's too, and what clears it: a plain 0 there is a metal wholly dimmed. And
/// every pass that reads it finds the metallic by its layout.
#[test]
fn no_pass_writes_or_reads_the_channel_as_a_plain_metallic() {
    let read = |source: &str| source.replace("\r\n", "\n");
    let (object, env) = (object(), read(include_str!("shaders/env.wgsl")));
    let far = read(include_str!("shaders/far_terrain.wgsl"));
    let mut writes = 0;
    for source in [&object, &env, &far] {
        for line in source.lines().filter(|line| line.contains(".gbuf = ")) {
            let laid_out = ["gbuffer(", "gbuffer_matte(", "metal_and_left("].iter().any(|by| line.contains(by));
            assert!(laid_out, "{line}");
            writes += 1;
        }
    }
    assert!(writes >= 11, "{writes} found");
    // (the clouds' and the fog's have an empty mask there)
    for (name, source) in [("clouds", include_str!("clouds.rs")), ("fog", include_str!("fog.rs"))] {
        let gbuf = &source[source.find("if let Some(format) = gbuf {").expect(name)..];
        assert!(gbuf[..300].contains("write_mask: wgpu::ColorWrites::empty()"), "{name}");
    }
    let renderer = read(include_str!("renderer.rs"));
    assert!(renderer.contains("a: gbuf_matte([main.light_projectors[2], main.light_projectors[3]]),"));
    let ssr = read(include_str!("shaders/ssr.wgsl"));
    let reflect = read(include_str!("shaders/rt_reflect.wgsl"));
    let guides = read(include_str!("shaders/dlss_guides.wgsl"));
    let passes = [
        shader_function(&ssr, "fs_ssr", &[]),
        shader_function(&ssr, "fs_ssr_rt", &[]),
        shader_function(&reflect, "cs_reflect", &[]),
        shader_function(&guides, "fs_main", &[]),
        shader_function(&env, "rain_build_level", &[]),
        shader_function(&env, "fs_rain_wet_g", &[]),
        shader_function(&env, "rain_cleared", &[]),
    ];
    for pass in passes {
        let name = pass.lines().next().unwrap_or_default().to_owned();
        assert!(
            pass.contains("metal_of(g.w,") || pass.contains("metal_left_of(g.w)") || pass.contains("rain_cleared(g)"),
            "{name}"
        );
        let left = pass.replace("metal_of(g.w,", "").replace("metal_left_of(g.w)", "");
        assert!(!left.contains("g.w"), "{name} reads it as it is");
    }
}

/// With multisampling, a pixel on an edge holds the mean of its samples: of two
/// surfaces no light below zero reaches, one a metal, it is none that is dimmed;
/// and on the edge of a shade, over what is no metal, it is dimmed by half as
/// much.
#[test]
fn an_edge_between_two_surfaces_is_dimmed_as_both_are_gpu() {
    for (rounded, steps) in channels() {
        let source = channel(rounded, steps)
            + "
// v: the metallic and what is left of each of the two; how far the mean of the
// two is from the mean read
fn rule(v: vec4<f32>) -> f32 {
    frame.light_projectors = vec4<u32>(0u, 0u, STEPS);
    let mean = held(mix(held(metal_and_left(v.x, v.y)), held(metal_and_left(v.z, v.w)), 0.5));
    return distance(metal_left_of(mean), (v.xy + v.zw) * 0.5);
}";
        let cases = [
            [0.0, 1.0, 1.0, 1.0],
            [0.0, 1.0, 0.4, 1.0],
            [0.0, 1.0, 0.0, 0.5],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.2, 0.0, 0.8],
        ];
        let Some(apart) = evaluate(&source, &cases) else {
            return;
        };
        for (case, apart) in cases.iter().zip(apart) {
            assert!(apart <= 1.1 / steps[1] as f32, "{steps:?}: {apart} off, {case:?}");
        }
    }
}

/// A traced reflection comes in as dark as the one it takes the place of: what
/// shows is what would, had the shading mirrored it.
#[test]
fn a_traced_reflection_is_dimmed_as_the_face_it_is_laid_on_gpu() {
    let ssr = include_str!("shaders/ssr.wgsl").replace("\r\n", "\n");
    let source = shader_function(&ssr, "traced_over", &[])
        + "
// v: what the lights below zero leave, the face's own light, the reflection
// its shading gave, the share of it that is traced
fn rule(v: vec4<f32>) -> f32 {
    let brought = vec3<f32>(0.9);
    let lit = vec3<f32>((v.y + v.z) * v.x);
    let laid = traced_over(lit, vec3<f32>(v.z), brought * v.w, v.w, v.x);
    let shown = laid.rgb + lit * (1.0 - laid.a);
    let expected = (v.y + mix(v.z, brought.x, v.w)) * v.x;
    return abs(shown.x - expected);
}";
    let mut cases = Vec::new();
    for left in [1.0, 0.6, 0.05] {
        for own in [0.0, 0.2, 1.5] {
            for given in [0.05, 0.4] {
                for traced in [0.3, 1.0] {
                    cases.push([left, own, given, traced]);
                }
            }
        }
    }
    let Some(apart) = evaluate(&source, &cases) else {
        return;
    };
    for (case, apart) in cases.iter().zip(apart) {
        assert!(apart < 1e-5, "{apart} off: {case:?}");
    }
    // (the screen-space ones too)
    assert!(shader_function(&ssr, "fs_ssr", &[]).contains("hit.rgb * (gain * k * held.y)"));
    assert!(!ssr.contains(", g.w"), "the metallic is read with what is left");
}
