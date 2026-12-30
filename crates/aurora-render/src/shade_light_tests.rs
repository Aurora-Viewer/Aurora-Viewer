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

/// The strongest lights below zero leave a surface black, not below, under
/// either sky; and a glowing face its own glow (`above_black`).
#[test]
fn a_light_below_zero_darkens_a_surface_to_black_at_most_gpu() {
    let common = common();
    let mut source = surroundings(&common) + &shader_function(&common, "shade_pbr", &[]);
    for name in ["ll_classic_sun_ambient", "ll_final_scale", "ll_local_diffuse", "ll_classic_diffuse"] {
        source += &shader_function(&common, name, &[]);
    }
    source += "
fn surface(which: f32, light: f32, base: vec3<f32>) -> vec3<f32> {
    frame.sun_dir = vec4<f32>(normalize(vec3<f32>(0.3, -0.5, 0.8)), 1.0);
    frame.sun_color = vec4<f32>(2.0, 1.8, 1.5, 1.0);
    frame.ground_color = vec4<f32>(0.1, 0.09, 0.08, 1.0);
    frame.sky_horizon = vec4<f32>(0.5, 0.6, 0.7, 1.0);
    frame.sky_zenith = vec4<f32>(0.2, 0.3, 0.6, 1.0);
    frame.lights[0].color_falloff = vec4<f32>(vec3<f32>(light), 0.5);
    frame.lights[1].color_falloff = vec4<f32>(vec3<f32>(light), 0.5);
    let n = normal_at(0.0);
    let at = vec2<f32>(0.0);
    if (which < 0.5) { return shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, vec3<f32>(0.0), 1.0, at, false); }
    if (which < 1.5) { return shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, vec3<f32>(0.0), 1.0, at, true); }
    let a = LLAtmos(vec3<f32>(1.2, 1.1, 0.9), vec3<f32>(0.3, 0.35, 0.5), vec3<f32>(0.01), vec3<f32>(0.9));
    return ll_classic_diffuse(base, n, vec3<f32>(0.0), 1.0, at, a);
}
// v: which surface, the lights' strength, the grey
fn rule(v: vec4<f32>) -> f32 {
    let base = vec3<f32>(v.z);
    let without = surface(v.x, 0.0, base);
    let dark = surface(v.x, v.y, base);
    var out = 0u;
    if (all(dark >= vec3<f32>(0.0))) { out |= 1u; }
    if (all(dark < without)) { out |= 2u; }
    let glow = vec3<f32>(0.4, 0.2, 0.0);
    let taken = vec3<f32>(v.y);
    if (all(above_black(without + glow + taken, taken, glow) >= glow)) { out |= 4u; }
    // (above zero, nothing but the sum)
    let light = vec3<f32>(0.3, 0.2, 0.1);
    if (all(above_black(without + glow + light, light, glow) == without + glow + light)) { out |= 8u; }
    return f32(out);
}";
    let cases: Vec<[f32; 4]> = (0..3)
        .flat_map(|which| [-0.3, -3.25, -26.0].map(|light| [which as f32, light, 0.5, 0.0]))
        .collect();
    let Some(results) = evaluate(&source, &cases) else {
        return;
    };
    for (case, result) in cases.iter().zip(results) {
        let result = result as u32;
        assert_ne!(result & 1, 0, "never below black: {case:?}");
        assert_ne!(result & 2, 0, "darker than without the light: {case:?}");
        assert_ne!(result & 4, 0, "a face keeps its own glow: {case:?}");
        assert_ne!(result & 8, 0, "a light above zero is added as it is: {case:?}");
    }
    // the surfaces that add the lights themselves go through it
    let (object, env) = (object(), include_str!("shaders/env.wgsl").replace("\r\n", "\n"));
    assert_eq!(
        (object.matches("above_black(").count(), env.matches("above_black(").count()),
        (1, 3)
    );
}
