// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
// [Second Life viewer] newview/app_settings/shaders/class2/deferred/alphaF.glsl,
// newview/app_settings/shaders/class1/deferred/fullbrightF.glsl
//   Copyright (C) 2007, Linden Research, Inc.
//   originally LGPL 2.1 only
// [Second Life viewer] newview/app_settings/shaders/class1/deferred/emissiveF.glsl
//   Copyright (C) 2005, Linden Research, Inc.
//   originally LGPL 2.1 only
// [Second Life viewer] newview/llvopartgroup.cpp, newview/llvopartgroup.h
//   Copyright (C) 2010, Linden Research, Inc.
//   originally LGPL 2.1 only
// [Second Life viewer] newview/lldrawpoolalpha.cpp, newview/lldrawpoolalpha.h
//   Copyright (C) 2010, Linden Research, Inc.
//   originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Particle albedo, glow and environment lighting.
//!
//! The production maths live in `object.wgsl` (`particle_albedo_linear`,
//! `particle_glow_amount`, `particle_brightness_scale`, `particle_env_light`),
//! matching the Second Life viewer's particle path in `LLVOPartGroup` /
//! `alphaF.glsl` / `fullbrightF.glsl` / `emissiveF.glsl`. Texture and vertex
//! colour are multiplied in sRGB, then converted to linear once. Simulator
//! glow is written to the scene alpha (Aurora's glow pass) and must not
//! scale albedo. Viewer-made particles marked `PART_BRIGHTNESS` are the
//! exception: they scale linear colour by `max(1 + 2 * glow, 0)` and emit
//! no scene glow. Non-fullbright particles use atmosphere amblit and
//! object-scale sunlit.
//!
//! Particle glow is composed in draw order with the colour pass's glow
//! suppression (`LLDrawPoolAlpha`): a particle in front dims glow behind.
//!
//! The tests below extract those WGSL helpers and run them on the GPU, so a
//! shader change that breaks the colour path fails here.

#[cfg(test)]
/// Scene glow alpha after one particle's colour (suppress) then its glow
/// (add), matching `LLDrawPoolAlpha` glow suppression then `emissiveF`.
pub fn particle_scene_glow_after(behind: f32, coverage: f32, glow: f32) -> f32 {
    behind * (1.0 - coverage.clamp(0.0, 1.0)) + glow.max(0.0)
}

#[cfg(test)]
mod tests {
    use crate::blend_tests::{evaluate, shader_function};

    fn common() -> String {
        crate::common_wgsl().replace("\r\n", "\n")
    }

    fn object() -> String {
        crate::object_wgsl().replace("\r\n", "\n")
    }

    fn srgb_to_linear_src(common: &str) -> String {
        shader_function(common, "srgb_to_linear", &[])
    }

    fn particle_helpers(object: &str, names: &[&str]) -> String {
        let mut source = String::new();
        for name in names {
            source.push_str(&shader_function(object, name, &[]));
        }
        source
    }

    #[test]
    fn shader_exports_particle_colour_helpers() {
        let object = object();
        for name in [
            "fn particle_albedo_linear(",
            "fn particle_glow_amount(",
            "fn particle_brightness_scale(",
            "fn particle_env_light(",
            "fn fs_particle_glow(",
        ] {
            assert!(object.contains(name), "object.wgsl missing {name}");
        }
        let fs = object
            .split("fn fs_particle(")
            .nth(1)
            .and_then(|rest| rest.split("\n@fragment").next())
            .expect("fs_particle body");
        assert!(
            fs.contains("particle_albedo_linear("),
            "fs_particle must call particle_albedo_linear"
        );
        assert!(fs.contains("particle_env_light("), "fs_particle must call particle_env_light");
        // Glow may brighten albedo only on the PART_BRIGHTNESS path.
        let brighten = fs.find("particle_brightness_scale(");
        let flag = fs.find("PART_BRIGHTNESS");
        assert!(
            brighten.is_some() && flag.is_some() && flag.expect("flag") < brighten.expect("scale"),
            "fs_particle may brighten colour only after checking PART_BRIGHTNESS"
        );
        assert!(
            !fs.contains("glow * 2.0") && !fs.contains("1.0 + glow * 2.0") && !fs.contains("1.0 + 2.0 * glow"),
            "fs_particle must not brighten albedo inline; use particle_brightness_scale"
        );
    }

    #[test]
    fn brightness_flag_is_viewer_only() {
        assert_eq!(crate::particle_flags::BRIGHTNESS, 128);
        let object = object();
        assert!(
            object.contains("const PART_BRIGHTNESS: u32 = 128u;"),
            "shader flag must match particle_flags::BRIGHTNESS"
        );
        let glow_fs = object
            .split("fn fs_particle_glow(")
            .nth(1)
            .and_then(|rest| rest.split("\n@fragment").next().or_else(|| rest.split("\n// -").next()))
            .expect("fs_particle_glow body");
        assert!(
            glow_fs.contains("PART_BRIGHTNESS"),
            "fs_particle_glow must refuse PART_BRIGHTNESS particles"
        );
    }

    #[test]
    fn albedo_matches_srgb_multiply_then_linearize_gpu() {
        let common = common();
        let object = object();
        let source = srgb_to_linear_src(&common)
            + &particle_helpers(&object, &["particle_albedo_linear"])
            + "
fn rule(v: vec4<f32>) -> f32 {
    let tex = vec3<f32>(v.x);
    let color = vec3<f32>(v.y, v.z, v.w);
    let got = particle_albedo_linear(tex, color);
    let expected = srgb_to_linear(tex * color);
    let wrong = srgb_to_linear(tex) * srgb_to_linear(color);
    var out = 0u;
    if (all(abs(got - expected) < vec3<f32>(1e-5))) { out |= 1u; }
    if (length(got - wrong) > 1e-4) { out |= 2u; }
    return f32(out);
}";
        let cases = [[0.8, 1.0, 0.5, 0.25], [0.7, 0.9, 0.6, 0.4], [0.5, 0.5, 0.5, 0.5]];
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (case, result) in cases.iter().zip(results) {
            let result = result as u32;
            assert_ne!(result & 1, 0, "albedo must match sRGB multiply then linearize: {case:?}");
            assert_ne!(result & 2, 0, "paths must diverge for mid colours: {case:?}");
        }
    }

    #[test]
    fn glow_scales_coverage_only_gpu() {
        let object = object();
        let source = particle_helpers(&object, &["particle_glow_amount"])
            + "
fn rule(v: vec4<f32>) -> f32 {
    let coverage = v.x;
    let glow = v.y;
    let amount = particle_glow_amount(coverage, glow);
    var out = 0u;
    if (abs(amount - coverage * glow) < 1e-6) { out |= 1u; }
    if (particle_glow_amount(coverage, 0.0) == 0.0) { out |= 2u; }
    if (particle_glow_amount(0.0, glow) == 0.0) { out |= 4u; }
    // Negative glow must not write into the scene alpha.
    if (particle_glow_amount(coverage, -glow) == 0.0) { out |= 8u; }
    return f32(out);
}";
        let cases = [[0.5, 0.4, 0.0, 0.0], [1.0, 1.0, 0.0, 0.0], [0.25, 0.8, 0.0, 0.0]];
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (case, result) in cases.iter().zip(results) {
            assert_eq!(result as u32, 0xf, "glow amount rules: {case:?} -> {result}");
        }
    }

    #[test]
    fn brightness_scale_dims_and_boosts_gpu() {
        let object = object();
        let source = particle_helpers(&object, &["particle_brightness_scale"])
            + "
fn rule(v: vec4<f32>) -> f32 {
    let glow = v.x;
    let got = particle_brightness_scale(glow);
    let expected = max(1.0 + 2.0 * glow, 0.0);
    var out = 0u;
    if (abs(got - expected) < 1e-6) { out |= 1u; }
    // Light pillars: glow = (light - 1) * 0.5 maps light onto the scale.
    if (abs(particle_brightness_scale((0.16 - 1.0) * 0.5) - 0.16) < 1e-6) { out |= 2u; }
    // Lightning core: 1 + 4 * lit when glow = 2 * lit.
    if (abs(particle_brightness_scale(2.0 * 0.5) - 3.0) < 1e-6) { out |= 4u; }
    // Glow below -0.5 must clamp to black, not invert.
    if (particle_brightness_scale(-1.0) == 0.0) { out |= 8u; }
    return f32(out);
}";
        let cases = [[-0.42, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.4, 0.0, 0.0, 0.0]];
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (case, result) in cases.iter().zip(results) {
            assert_eq!(result as u32, 0xf, "brightness scale rules: {case:?} -> {result}");
        }
    }

    #[test]
    fn front_particle_dims_glow_behind() {
        // Rear glow 0.5, then a non-glowing front particle at opacity 0.75:
        // interleaved colour+glow leaves 0.125; drawing every glow after
        // every colour would leave the full 0.5.
        let interleaved = super::particle_scene_glow_after(0.5, 0.75, 0.0);
        assert!((interleaved - 0.125).abs() < 1e-6, "got {interleaved}");
        let all_glow_last = 0.5;
        assert!(
            (all_glow_last - interleaved).abs() > 0.1,
            "batching all glow after all colour must not match draw order"
        );
        // A glowing front particle adds its own glow after suppressing behind.
        let with_own = super::particle_scene_glow_after(0.5, 0.75, 0.2);
        assert!((with_own - 0.325).abs() < 1e-6, "got {with_own}");
    }

    #[test]
    fn shader_exports_particle_glow_coverage() {
        let object = object();
        assert!(
            object.contains("fn particle_glow_coverage("),
            "object.wgsl missing particle_glow_coverage"
        );
        assert!(
            object.contains("particle_glow_coverage(in)"),
            "fs_particle_glow must call particle_glow_coverage"
        );
    }

    #[test]
    fn env_light_uses_object_scale_sunlight_gpu() {
        let common = common();
        let object = object();
        let source = srgb_to_linear_src(&common)
            + &particle_helpers(&object, &["particle_env_light"])
            + "
fn rule(v: vec4<f32>) -> f32 {
    let amblit = vec3<f32>(v.x);
    let sunlit = vec3<f32>(v.y, v.y * 0.95, v.y * 0.9);
    let grey = particle_env_light(amblit, sunlit, 1.0, true);
    let tint = particle_env_light(vec3<f32>(0.9, 0.5, 0.4), vec3<f32>(0.0), 0.0, false);
    let greyed = particle_env_light(vec3<f32>(0.9, 0.5, 0.4), vec3<f32>(0.0), 0.0, true);
    let lum = dot(grey, vec3<f32>(0.2126, 0.7152, 0.0722));
    var out = 0u;
    // Object-scale sunlight stays near display range (not HDR sun_color * 3).
    if (lum < 1.5 && lum > 0.05) { out |= 1u; }
    if (abs(greyed.x - greyed.z) < 1e-5) { out |= 2u; }
    if (tint.x > tint.z) { out |= 4u; }
    return f32(out);
}";
        let cases = [[0.4, 0.9, 0.0, 0.0], [0.35, 1.0, 0.0, 0.0]];
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (case, result) in cases.iter().zip(results) {
            assert_eq!(result as u32, 0x7, "env light rules: {case:?} -> {result}");
        }
    }

    #[test]
    fn old_sky_hdr_path_was_brighter_than_object_scale_gpu() {
        let common = common();
        let object = object();
        let source = srgb_to_linear_src(&common)
            + &particle_helpers(&object, &["particle_env_light"])
            + "
fn rule(v: vec4<f32>) -> f32 {
    let zenith = vec3<f32>(1.2, 0.35, 0.55);
    let horizon = vec3<f32>(1.4, 0.45, 0.4);
    let sunlit_srgb = vec3<f32>(1.0, 0.85, 0.7);
    let sun_color = srgb_to_linear(sunlit_srgb) * 3.0;
    let old_path = zenith * 0.6 + horizon * 0.4 + sun_color * v.x * 0.25;
    let object_scale = particle_env_light(vec3<f32>(0.35), sunlit_srgb, 1.0, true);
    let old_lum = dot(old_path, vec3<f32>(0.2126, 0.7152, 0.0722));
    let object_lum = dot(object_scale, vec3<f32>(0.2126, 0.7152, 0.0722));
    return select(0.0, 1.0, old_lum > object_lum);
}";
        let Some(results) = evaluate(&source, &[[1.0, 0.0, 0.0, 0.0]]) else {
            return;
        };
        assert_eq!(results[0], 1.0, "old sky/HDR light should outshine object-scale env light");
    }
}
