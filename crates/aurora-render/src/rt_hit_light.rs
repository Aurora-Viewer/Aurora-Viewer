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
//! so a hit that mirrors sends the same sky: the rows go on with what
//! `atmos_eval` takes from the frame (rt_light.wgsl `sky_along`).
//!
//! Aurora Weather's lying snow (env.wgsl `snow_lying`) is drawn over the
//! view's pixels, not traced: a hit the view does not show took the bare
//! surface under it. The last rows say where the hits find it
//! (shaders/rt_snow.wgsl, [`snow_rows`]).

use crate::types::SkyParams;
use glam::Vec3;

/// `HitLight`'s rows: the five of the sun and the hemisphere
/// (rt_shadows.rs `TraceLight::lit`), then [`SKY_ROWS`], then
/// [`SNOW_ROWS`].
pub(crate) const ROWS: usize = 5 + SKY_ROWS + SNOW_ROWS;
pub(crate) const SKY_ROWS: usize = 12;
pub(crate) const SNOW_ROWS: usize = 3;
pub(crate) type HitLightU = [[f32; 4]; ROWS];
pub(crate) type SkyRows = [[f32; 4]; SKY_ROWS];
pub(crate) type SnowRows = [[f32; 4]; SNOW_ROWS];

/// Sky terms shared with HitLight. Its third row also folds in the
/// two multipliers of the view distance (see sky_rows).
pub(crate) type SkyAir = [[f32; 4]; 5];

/// The frame uniform's weather values the hits take the lying snow from,
/// as the view's pixels read them (env.wgsl `snow_lying`, `snow_covers`).
pub(crate) struct SnowFrame {
    /// `rain_wet`: the weather memory's corner (xy) and side (z, m; 0
    /// without it).
    pub memory: [f32; 4],
    /// `rain_look.w`: above 0.25 while snow falls (env.wgsl `snowing`).
    pub falling: f32,
    /// `snow_cover`: y the snow lying in the open, z its flags (+8: "Snow
    /// settles" off, env.wgsl `snow_hidden`).
    pub cover: [f32; 4],
    /// `snow_far.x`: how far the snow is drawn (m).
    pub far: f32,
    /// `weather_tint`: [1] the snow's tint, used when [2].z is 1
    /// (common.wgsl `snow_tint`).
    pub tint: [[f32; 4]; 4],
    pub eye: Vec3,
}

/// A traced pass's pipeline with the lying snow compiled in (rt_snow.wgsl
/// `RT_SNOW`). The pass's own pipeline leaves the snow's code out: skipped,
/// it still slowed the rays by 1.3% (0.016 of 1.22 ms at 1600 × 1000).
/// This one is compiled the first frame with snow, on a thread of its own;
/// the pass draws with its own until it is made, and keeps it for the next
/// snowfall.
pub(crate) struct SnowPipeline {
    made: std::sync::Arc<std::sync::OnceLock<wgpu::ComputePipeline>>,
    make: std::sync::Mutex<Option<Box<dyn FnOnce() -> wgpu::ComputePipeline + Send>>>,
}

impl SnowPipeline {
    /// For the pipeline of `module`'s `entry` on `layout`, made on this
    /// thread's pipeline cache.
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &'static str,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        entry: &'static str,
    ) -> Self {
        use crate::pipeline_cache::CachedPipelines;
        let (device, layout, module) = (device.clone(), layout.clone(), module.clone());
        let cache = crate::pipeline_cache::capture(&device);
        let make = move || {
            let _cache = crate::pipeline_cache::enter(&cache);
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("RT_SNOW", 1.0)],
                    ..Default::default()
                },
                cache: None,
            })
        };
        Self {
            made: Default::default(),
            make: std::sync::Mutex::new(Some(Box::new(make))),
        }
    }

    /// The pipeline to draw with: `plain` without snow (`snow` false, the
    /// rows of [`snow_rows`] zero) or while this one is being made.
    pub(crate) fn pick<'a>(&'a self, plain: &'a wgpu::ComputePipeline, snow: bool) -> &'a wgpu::ComputePipeline {
        if !snow {
            return plain;
        }
        if let Some(made) = self.made.get() {
            return made;
        }
        if let Some(make) = self.make.lock().ok().and_then(|mut m| m.take()) {
            let made = self.made.clone();
            let _ = std::thread::Builder::new()
                .name("aurora-rt-snow".into())
                .spawn(move || {
                    let _ = made.set(make());
                })
                .inspect_err(|e| log::warn!("traced snow: cannot start the worker, the rays go on without it: {e}"));
        }
        plain
    }
}

/// Whether `rows` lay snow on the hits (its pipelines, [`SnowPipeline`]).
pub(crate) fn snowing(rows: &SnowRows) -> bool {
    rows[0][2] > 0.0
}

/// `HitLight`'s snow rows (shaders/rt_snow.wgsl): the memory's corner,
/// side and the snow's distance, the eye, the snow's tint. All zero (no
/// snow, nothing read by the hits) where no snow may show: none falls nor
/// lies (env.wgsl `snow_about`), "Snow settles" is off, there is no
/// memory, or `on` is false (`AURORA_RT_SNOW`).
pub(crate) fn snow_rows(s: &SnowFrame, on: bool) -> SnowRows {
    let about = s.falling > 0.25 || s.cover[1] > 1e-4;
    let hidden = ((s.cover[2] + 0.5) as u32 & 8) != 0;
    if !on || !about || hidden || s.memory[2] <= 0.0 {
        return [[0.0; 4]; SNOW_ROWS];
    }
    let tint = if s.tint[2][2] < 0.5 { [1.0; 4] } else { s.tint[1] };
    [
        [s.memory[0], s.memory[1], s.memory[2], s.far],
        s.eye.extend(0.0).to_array(),
        [tint[0], tint[1], tint[2], 0.0],
    ]
}

/// Terms of ll_atmos_core common to all the points of a view. Only
/// distance, direction and the glow along that direction vary per pixel.
pub(crate) fn sky_air(s: &SkyParams) -> SkyAir {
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
        combined.extend(max_y).to_array(),
        air.extend(s.hdr_scale).to_array(),
        sun.extend(s.glow.x).to_array(),
    ]
}

/// `HitLight` from `sunlit` on. `shadow_lift`: the share of the sun's
/// light its shadows let through (the frame uniform's `soft.y`).
/// `probe_clouds`: whether the view takes the clouds' share of the ambient
/// from the reflection probes, whose captures keep it
/// (`RenderSettings::probe_cloud_ambient`) and which are drawn.
pub(crate) fn sky_rows(s: &SkyParams, atmosphere: &SkyAir, shadow_lift: f32, probe_clouds: bool) -> SkyRows {
    let [sunlit, amblit, density, air, sun] = *atmosphere;
    let fade = Vec3::from_slice(&density) * (s.density_multiplier * s.distance_multiplier);
    [
        sunlit,
        amblit,
        fade.extend(density[3]).to_array(),
        air,
        sun,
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
        [
            crate::probes::cloud_ambient(s.cloud_shadow),
            crate::gi::cloud_carried(s, probe_clouds),
            0.0,
            0.0,
        ],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snowy() -> SnowFrame {
        SnowFrame {
            memory: [64.0, 72.0, 128.0, 0.4],
            falling: 1.0,
            cover: [0.6, 0.5, 0.0, 3.0],
            far: 96.0,
            tint: [[0.0; 4]; 4],
            eye: Vec3::new(128.0, 136.0, 25.0),
        }
    }

    #[test]
    fn the_hits_find_the_snow_where_the_view_draws_it() {
        let rows = snow_rows(&snowy(), true);
        assert_eq!(rows[0], [64.0, 72.0, 128.0, 96.0]);
        assert_eq!(rows[1], [128.0, 136.0, 25.0, 0.0]);
        // untinted: white
        assert_eq!(rows[2], [1.0, 1.0, 1.0, 0.0]);
        // lying after the fall stopped
        let lying = SnowFrame { falling: 0.0, ..snowy() };
        assert_eq!(snow_rows(&lying, true), rows);
        // tinted snow (ash): its colour
        let mut ash = snowy();
        ash.tint[1] = [0.4, 0.4, 0.45, 1.0];
        ash.tint[2][2] = 1.0;
        assert_eq!(snow_rows(&ash, true)[2], [0.4, 0.4, 0.45, 0.0]);
    }

    #[test]
    fn the_hits_take_no_snow_where_none_shows() {
        let none = [[0.0; 4]; SNOW_ROWS];
        // rain, nothing lying
        let rain = SnowFrame {
            falling: 0.2,
            cover: [0.0, 0.0, 0.0, 3.0],
            ..snowy()
        };
        assert_eq!(snow_rows(&rain, true), none);
        // "Snow settles" off
        let mut hidden = snowy();
        hidden.cover[2] += 8.0;
        assert_eq!(snow_rows(&hidden, true), none);
        // melting (flag 1) still shows
        let mut melting = snowy();
        melting.cover[2] = 1.0;
        assert_ne!(snow_rows(&melting, true), none);
        // no memory
        let mut empty = snowy();
        empty.memory = [0.0; 4];
        assert_eq!(snow_rows(&empty, true), none);
        // the switch
        assert_eq!(snow_rows(&snowy(), false), none);
    }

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
        let rows = sky_rows(&s, &sky_air(&s), 0.0, true);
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
        assert_eq!(sky_rows(&s, &sky_air(&s), 0.0, true)[0][3], 1.0);
        s.classic = false;
        s.no_post = true;
        assert_eq!(sky_rows(&s, &sky_air(&s), 0.0, true)[0][3], 2.0);
        s.no_post = false;
        assert_eq!(sky_rows(&s, &sky_air(&s), 0.0, true)[0][3], 0.0);
    }

    #[test]
    fn the_coloured_ambient_is_the_sky_ambient_at_seven_tenths() {
        let mut s = sky();
        s.colored_ambient = true;
        let rows = sky_rows(&s, &sky_air(&s), 0.25, true);
        let tmp = 0.25 + 0.75 * 0.27 * 0.5;
        assert!((rows[1][0] - tmp * 0.7).abs() < 1e-6);
        assert_eq!(rows[1][3], 1.0);
        assert_eq!(rows[6][1], 0.25);
    }

    #[test]
    fn the_rows_end_with_the_sky_of_the_dome_and_a_studio_sky_has_none() {
        let mut s = sky();
        s.sunlight = Vec3::new(1.2, 1.1, 0.9);
        let atmosphere = sky_air(&s);
        let density = (s.blue_density + Vec3::splat(s.haze_density)).max(Vec3::splat(1e-6));
        assert_eq!(atmosphere[2], density.extend(s.max_y.max(1.0)).to_array());
        let rows = sky_rows(&s, &atmosphere, 0.0, true);
        assert_eq!(rows[6][2..], [s.dome_offset, s.dome_radius]);
        assert_eq!(rows[7], [1.2, 1.1, 0.9, s.cloud_shadow]);
        assert_eq!(rows[8], [0.25, 0.25, 0.25, s.density_multiplier]);
        assert_eq!(rows[9], [0.5, 0.6, 0.7, s.haze_horizon]);
        assert_eq!(rows[10], [0.24, 0.45, 0.76, s.haze_density]);
        // under a cloudy sky the probes light by, the hits leave out the
        // clouds' share where the view reads it from the probes, and keep
        // the whole of it where it does not
        let clouds = crate::probes::cloud_ambient(0.5);
        (s.cloud_shadow, s.probe_ambiance, s.classic, s.no_post) = (0.5, 1.0, false, false);
        assert_eq!(sky_rows(&s, &sky_air(&s), 0.0, true)[11], [clouds, 1.0, 0.0, 0.0]);
        assert_eq!(sky_rows(&s, &sky_air(&s), 0.0, false)[11], [clouds, 0.0, 0.0, 0.0]);
        s.studio_aurora[0][3] = 1.0;
        assert_eq!(sky_rows(&s, &sky_air(&s), 0.0, true)[6][3], 0.0);
    }
}
