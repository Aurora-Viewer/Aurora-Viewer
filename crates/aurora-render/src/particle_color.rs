//! Particle albedo and environment lighting math.
//!
//! Matches the Second Life viewer's particle path in `LLVOPartGroup` /
//! `alphaF.glsl` / `fullbrightF.glsl`: texture and vertex colour are
//! multiplied in sRGB, then converted to linear once. Glow is a separate
//! bloom buffer there (emissive alpha only), so it must not scale albedo.
//! Non-fullbright particles use atmosphere `amblit` and object-scale
//! `sunlit`, never the HDR `sun_color` used by PBR (x3 then /PI).
//!
//! The helpers live here so unit tests can lock the colour math the particle
//! shader follows. Production shading stays in WGSL.

#![allow(dead_code)]

use glam::Vec3;

/// sRGB channel to linear, as in `common.wgsl` `srgb_to_linear`.
pub fn srgb_to_linear_channel(x: f32) -> f32 {
    let x = x.max(0.0);
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}

pub fn srgb_to_linear(c: Vec3) -> Vec3 {
    Vec3::new(
        srgb_to_linear_channel(c.x),
        srgb_to_linear_channel(c.y),
        srgb_to_linear_channel(c.z),
    )
}

/// Linear albedo of a particle: sRGB texture times sRGB colour, linearized
/// once (`fullbrightF.glsl` / `alphaF.glsl`).
pub fn particle_albedo_linear(tex_srgb: Vec3, color_srgb: Vec3) -> Vec3 {
    srgb_to_linear(tex_srgb * color_srgb)
}

/// Wrong path (linearize each factor, then multiply). Brighter and more
/// saturated than the Second Life viewer for mid-range colours.
pub fn particle_albedo_linear_wrong(tex_srgb: Vec3, color_srgb: Vec3) -> Vec3 {
    srgb_to_linear(tex_srgb) * srgb_to_linear(color_srgb)
}

/// Glow must not scale particle albedo. The Second Life viewer writes glow
/// only into the bloom buffer (`mGlow.a`); diffuse colour stays unchanged.
pub fn particle_albedo_with_glow(albedo_linear: Vec3, _glow: f32) -> Vec3 {
    albedo_linear
}

/// Environment light factor for a non-fullbright particle, matching
/// `alphaF.glsl`: ambient from atmosphere amblit, plus object-scale sunlit
/// times N·L. `amblit_srgb` and `sunlit_srgb` are the atmosphere values
/// before linearization (as `ll_atmos` returns them).
///
/// On tone-mapped skies (`classic_sky == false`), amblit is grey unless
/// colored sky ambient is on. Classic skies keep amblit's tint.
pub fn particle_env_light(amblit_srgb: Vec3, sunlit_srgb: Vec3, nl: f32, classic_sky: bool, colored_ambient: bool) -> Vec3 {
    let nl = nl.clamp(0.0, 1.0);
    let mut amb = srgb_to_linear(amblit_srgb);
    if !classic_sky && !colored_ambient {
        let grey = amb.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        amb = Vec3::splat(grey);
    }
    amb + srgb_to_linear(sunlit_srgb) * nl
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: Vec3, b: Vec3, eps: f32) {
        assert!(a.abs_diff_eq(b, eps), "{a:?} vs {b:?}");
    }

    #[test]
    fn albedo_matches_srgb_multiply_then_linearize() {
        let tex = Vec3::splat(0.8);
        let color = Vec3::new(1.0, 0.5, 0.25);
        let got = particle_albedo_linear(tex, color);
        approx(got, srgb_to_linear(tex * color), 1e-6);
    }

    #[test]
    fn multiply_then_linearize_differs_from_linearize_then_multiply() {
        // Pure gamma would make them equal; the piecewise sRGB curve does not.
        // Matching the Second Life viewer means multiply in sRGB first.
        let tex = Vec3::new(0.7, 0.5, 0.3);
        let color = Vec3::new(0.9, 0.6, 0.4);
        let right = particle_albedo_linear(tex, color);
        let wrong = particle_albedo_linear_wrong(tex, color);
        assert!(
            (right - wrong).length() > 1e-4,
            "paths should diverge for mid colours: {right:?} vs {wrong:?}"
        );
        approx(right, srgb_to_linear(tex * color), 1e-6);
    }

    #[test]
    fn glow_does_not_scale_albedo() {
        let albedo = Vec3::new(0.4, 0.5, 0.6);
        assert_eq!(particle_albedo_with_glow(albedo, 0.0), albedo);
        assert_eq!(particle_albedo_with_glow(albedo, 1.0), albedo);
        assert_eq!(particle_albedo_with_glow(albedo, 0.5), albedo);
    }

    #[test]
    fn old_glow_scale_tripled_albedo_at_full_glow() {
        // The old vertex path did `linear_color * (1.0 + glow * 2.0)`.
        let albedo = Vec3::splat(0.2);
        let old = albedo * (1.0 + 1.0 * 2.0);
        let new = particle_albedo_with_glow(albedo, 1.0);
        assert!(
            (old - new * 3.0).length() < 1e-6,
            "old full glow should be 3x albedo: old {old:?} new {new:?}"
        );
    }

    #[test]
    fn env_light_stays_near_display_range_for_object_sunlight() {
        // Object sunlight is normalized so its largest channel is at most 1.
        let sunlit = Vec3::new(0.9, 0.85, 0.8);
        let amblit = Vec3::splat(0.4);
        let light = particle_env_light(amblit, sunlit, 1.0, false, false);
        let lum = light.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert!(lum < 1.5, "object-scale light should not blow out: {light:?} lum {lum}");
        assert!(lum > 0.05, "daylight should still lift the particle: {lum}");
    }

    #[test]
    fn env_light_greys_tone_mapped_ambient_unless_colored() {
        let warm = Vec3::new(0.9, 0.5, 0.4);
        let grey = particle_env_light(warm, Vec3::ZERO, 0.0, false, false);
        let tint = particle_env_light(warm, Vec3::ZERO, 0.0, false, true);
        let classic = particle_env_light(warm, Vec3::ZERO, 0.0, true, false);
        assert!((grey.x - grey.z).abs() < 1e-5, "{grey:?}");
        assert!(tint.x > tint.z, "{tint:?}");
        assert!(classic.x > classic.z, "{classic:?}");
    }

    #[test]
    fn old_sky_hdr_path_was_brighter_and_more_tinted() {
        // Old fragment lighting used sky zenith/horizon plus HDR sun_color:
        //   zenith*0.6 + horizon*0.4 + sun_color*sun_z*0.25
        // with sun_color = sunlit_linear * 3 on tone-mapped skies. That both
        // lifted luminance and kept a strong colour cast. The new path uses
        // grey amblit (unless colored ambient) and object-scale sunlit.
        let zenith = Vec3::new(1.2, 0.35, 0.55);
        let horizon = Vec3::new(1.4, 0.45, 0.4);
        let sunlit_srgb = Vec3::new(1.0, 0.85, 0.7);
        let sun_color = srgb_to_linear(sunlit_srgb) * 3.0;
        let old = zenith * 0.6 + horizon * 0.4 + sun_color * 1.0 * 0.25;
        let new = particle_env_light(Vec3::splat(0.35), sunlit_srgb, 1.0, false, false);
        let old_lum = old.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let new_lum = new.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert!(
            old_lum > new_lum,
            "old sky/HDR light {old:?} lum {old_lum} should outshine object-scale {new:?} lum {new_lum}"
        );
        // Ambient alone: old kept the pink/blue sky mix, new greys amblit.
        let old_amb = zenith * 0.6 + horizon * 0.4;
        let new_amb = particle_env_light(Vec3::new(0.9, 0.5, 0.4), Vec3::ZERO, 0.0, false, false);
        let old_amb_chroma = (old_amb.x - old_amb.z).abs();
        let new_amb_chroma = (new_amb.x - new_amb.z).abs();
        assert!(
            old_amb_chroma > 0.5 && new_amb_chroma < 1e-5,
            "old ambient tint {old_amb:?} vs greyed {new_amb:?}"
        );
    }
}
