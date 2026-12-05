// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The frame's light as the traced passes shade a hit with it
//! (shaders/rt_light.wgsl `HitLight`): the sun and the sky's hemisphere,
//! then a classic sky's own light and haze, and the sky's colour along a
//! direction.
//!
//! The view's pixels are lit by the sky's model (shaders/object.wgsl
//! `fs_main`): a sky with a reflection probe ambiance by `shade_pbr`, a
//! classic or linear one as the Legacy Viewer lights it
//! (`ll_classic_sun_ambient`, `ll_classic_pbr`), and all of them behind its
//! haze (`ll_haze`). A hit of a reflection or of the indirect light is
//! shaded the same way, or it changes when what it shows leaves the screen,
//! where its colour was the screen's. What those formulas take from the sky
//! is constant over a frame: it is worked out here once, from
//! shaders/common.wgsl `ll_atmos_core` (a port of calcAtmosphericVars,
//! indra/newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl,
//! originally LGPL 2.1), and the shader keeps what depends on the hit.
//!
//! A face that mirrors shows the sky in the view (common.wgsl `sky_color`),
//! so a hit that mirrors sends the same sky: the rows end with what
//! `atmos_eval` takes from the frame (rt_light.wgsl `sky_along`).

use crate::types::SkyParams;
use glam::Vec3;

/// `HitLight`'s rows: the five of the sun and the hemisphere
/// (rt_shadows.rs `TraceLight::lit`), then [`SKY_ROWS`].
pub(crate) const ROWS: usize = 5 + SKY_ROWS;
pub(crate) const SKY_ROWS: usize = 11;
pub(crate) type HitLightU = [[f32; 4]; ROWS];
pub(crate) type SkyRows = [[f32; 4]; SKY_ROWS];

/// `HitLight` from `sunlit` on. `shadow_lift`: the share of the sun's
/// light its shadows let through (the frame uniform's `soft.y`).
pub(crate) fn sky_rows(s: &SkyParams, shadow_lift: f32) -> SkyRows {
    let max_y = s.max_y.max(1.0);
    let light_atten = (s.blue_density + Vec3::splat(s.haze_density * 0.25)) * (s.density_multiplier * max_y);
    let combined = (s.blue_density + Vec3::splat(s.haze_density)).max(Vec3::splat(1e-6));
    let blue_weight = s.blue_density / combined;
    let haze_weight = Vec3::splat(s.haze_density) / combined;
    let sunlit = s.object_sunlight * (-light_atten / s.light_norm.z.max(1e-6)).exp();
    let tmp_ambient = s.ambient + (Vec3::ONE - s.ambient) * (s.cloud_shadow * 0.5);
    let amblit = if s.colored_ambient {
        tmp_ambient.max(Vec3::ZERO) * 0.7
    } else {
        tmp_ambient.max(Vec3::ZERO).powf(0.9) * 0.57
    };
    let in_sun = sunlit * (1.0 - s.cloud_shadow);
    // the haze's light without its glow, and what the glow multiplies
    let air = s.blue_horizon * blue_weight * (in_sun + tmp_ambient) + haze_weight * tmp_ambient * s.haze_horizon;
    let sun = haze_weight * in_sun * s.haze_horizon;
    let fade = combined * (s.density_multiplier * s.distance_multiplier);
    // (the frame uniform's `sky_ll.x`)
    let model = if s.classic {
        1.0
    } else if s.no_post {
        2.0
    } else {
        0.0
    };
    [
        sunlit.extend(model).to_array(),
        amblit.extend(if s.colored_ambient { 1.0 } else { 0.0 }).to_array(),
        fade.extend(max_y).to_array(),
        air.extend(s.hdr_scale).to_array(),
        sun.extend(s.glow.x).to_array(),
        s.light_norm.extend(s.glow.z).to_array(),
        // (a studio sky, common.wgsl `studio_sky_color`, is not the dome's:
        // no dome, and the shader keeps to the hemisphere)
        [
            s.sun_moon_glow_factor,
            shadow_lift,
            s.dome_offset,
            if s.studio_aurora[0][3] > 0.0 {
                0.0
            } else {
                s.dome_radius.max(100.0)
            },
        ],
        s.sunlight.extend(s.cloud_shadow).to_array(),
        s.ambient.extend(s.density_multiplier).to_array(),
        s.blue_horizon.extend(s.haze_horizon).to_array(),
        s.blue_density.extend(s.haze_density).to_array(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky() -> SkyParams {
        SkyParams {
            light_norm: Vec3::new(0.3, 0.2, 0.8).normalize(),
            object_sunlight: Vec3::new(0.8, 0.9, 1.0),
            ambient: Vec3::splat(0.25),
            blue_horizon: Vec3::new(0.5, 0.6, 0.7),
            blue_density: Vec3::new(0.24, 0.45, 0.76),
            haze_horizon: 0.19,
            haze_density: 0.7,
            density_multiplier: 0.00018,
            distance_multiplier: 0.8,
            max_y: 1605.0,
            glow: Vec3::new(5.0, 0.001, -0.48),
            sun_moon_glow_factor: 1.0,
            cloud_shadow: 0.27,
            hdr_scale: 1.0,
            classic: true,
            ..SkyParams::default()
        }
    }

    /// common.wgsl `ll_atmos_core` at `rel` from the eye, as the shader
    /// puts it back together from the rows (rt_light.wgsl `hit_hazed`):
    /// what the haze keeps of a colour, and what it adds.
    fn hazed(rows: &SkyRows, sun_dir: Vec3, rel: Vec3) -> (Vec3, Vec3) {
        let row = |i: usize| Vec3::new(rows[i][0], rows[i][1], rows[i][2]);
        let dir = (rel + Vec3::Z * 1e-6).normalize();
        let atten = (-row(2) * rel.length()).exp();
        let mut glow = dir.dot(row(5)) * sun_dir.dot(dir).max(0.0);
        glow = (1.0 - glow).max(0.001) * rows[4][3];
        glow = glow.powf(rows[5][3]) + 0.25;
        glow *= rows[6][0];
        (atten, ((row(3) + row(4) * glow) * (Vec3::ONE - atten)).min(Vec3::splat(10.0)))
    }

    /// calcAtmosphericVars written out in full, for a point at `rel`.
    fn reference(s: &SkyParams, sun_dir: Vec3, rel: Vec3) -> (Vec3, Vec3, Vec3, Vec3) {
        let max_y = s.max_y.max(1.0);
        let dir = (rel + Vec3::Z * 1e-6).normalize();
        let light_atten = (s.blue_density + Vec3::splat(s.haze_density * 0.25)) * (s.density_multiplier * max_y);
        let combined = s.blue_density + Vec3::splat(s.haze_density);
        let sunlight = s.object_sunlight * (-light_atten * (1.0 / s.light_norm.z)).exp();
        let atten = (-combined * (rel.length() * s.density_multiplier) * s.distance_multiplier).exp();
        let mut haze_glow = dir.dot(s.light_norm);
        haze_glow *= sun_dir.dot(dir).max(0.0);
        haze_glow = (1.0 - haze_glow).max(0.001) * s.glow.x;
        haze_glow = haze_glow.powf(s.glow.z) + 0.25;
        haze_glow *= s.sun_moon_glow_factor;
        let tmp_ambient = s.ambient + (Vec3::ONE - s.ambient) * s.cloud_shadow * 0.5;
        let cs = sunlight * (1.0 - s.cloud_shadow);
        let additive = s.blue_horizon * (s.blue_density / combined) * (cs + tmp_ambient)
            + (Vec3::splat(s.haze_density) / combined) * s.haze_horizon * (cs * haze_glow + tmp_ambient);
        let amblit = tmp_ambient.powf(0.9) * 0.57;
        (sunlight, amblit, atten, (additive * (Vec3::ONE - atten)).min(Vec3::splat(10.0)))
    }

    #[test]
    fn the_rows_give_back_the_atmosphere_of_the_view() {
        let s = sky();
        let sun_dir = s.light_norm;
        let rows = sky_rows(&s, 0.0);
        for rel in [
            Vec3::new(30.0, -12.0, 4.0),
            Vec3::new(-400.0, 250.0, -20.0),
            Vec3::new(1.0, 0.5, 60.0),
        ] {
            let (sunlit, amblit, atten, additive) = reference(&s, sun_dir, rel);
            let (kept, added) = hazed(&rows, sun_dir, rel);
            let near = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-5;
            assert!(near(Vec3::new(rows[0][0], rows[0][1], rows[0][2]), sunlit), "{rows:?} {sunlit:?}");
            assert!(near(Vec3::new(rows[1][0], rows[1][1], rows[1][2]), amblit), "{rows:?} {amblit:?}");
            assert!(near(kept, atten), "{kept:?} {atten:?}");
            assert!(near(added, additive), "{added:?} {additive:?}");
        }
    }

    #[test]
    fn the_model_follows_the_sky() {
        let mut s = sky();
        assert_eq!(sky_rows(&s, 0.0)[0][3], 1.0);
        s.classic = false;
        s.no_post = true;
        assert_eq!(sky_rows(&s, 0.0)[0][3], 2.0);
        s.no_post = false;
        assert_eq!(sky_rows(&s, 0.0)[0][3], 0.0);
    }

    #[test]
    fn the_coloured_ambient_is_the_sky_ambient_at_seven_tenths() {
        let mut s = sky();
        s.colored_ambient = true;
        let rows = sky_rows(&s, 0.25);
        let tmp = 0.25 + 0.75 * 0.27 * 0.5;
        assert!((rows[1][0] - tmp * 0.7).abs() < 1e-6);
        assert_eq!(rows[1][3], 1.0);
        assert_eq!(rows[6][1], 0.25);
    }

    #[test]
    fn the_rows_end_with_the_sky_of_the_dome_and_a_studio_sky_has_none() {
        let mut s = sky();
        s.sunlight = Vec3::new(1.2, 1.1, 0.9);
        let rows = sky_rows(&s, 0.0);
        assert_eq!(rows[6][2..], [s.dome_offset, s.dome_radius]);
        assert_eq!(rows[7], [1.2, 1.1, 0.9, s.cloud_shadow]);
        assert_eq!(rows[8], [0.25, 0.25, 0.25, s.density_multiplier]);
        assert_eq!(rows[9], [0.5, 0.6, 0.7, s.haze_horizon]);
        assert_eq!(rows[10], [0.24, 0.45, 0.76, s.haze_density]);
        s.studio_aurora[0][3] = 1.0;
        assert_eq!(sky_rows(&s, 0.0)[6][3], 0.0);
    }
}
