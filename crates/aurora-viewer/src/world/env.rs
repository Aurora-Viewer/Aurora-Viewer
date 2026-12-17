// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl,
//   newview/lldrawpoolwlsky.cpp, newview/lldrawpoolwlsky.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   llinventory/llsettingssky.cpp, llinventory/llsettingssky.h,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class1/deferred/skyV.glsl
//     Copyright (C) 2005-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Frame lighting and sky parameters derived from the region's EEP sky
//! (or Second Life's default sky with the simulator's sun direction).
//!
//! Light settings follow LLSettingsSky::calculateLightSettings (Second Life
//! viewer, Copyright (C) Linden Research, Inc., originally LGPL 2.1).

use super::eep::{self, SkyFrame, WaterFrame};
use aurora_render::{SkyParams, WaterParams};
use glam::Vec3;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct Environment {
    /// Direction towards the dominant light (sun, or moon at night).
    pub sun_dir: Vec3,
    /// Linear radiance of that light.
    pub sun_color: Vec3,
    /// 0 at night, 1 in daylight.
    pub sun_visible: f32,
    /// Hemisphere ambient (linear).
    pub zenith: Vec3,
    pub horizon: Vec3,
    pub ground: Vec3,
    pub fog_color: Vec3,
    pub fog_density: f32,
    pub sky: SkyParams,
    pub water: WaterParams,
    /// Texture ids the sky / water need (cloud, sun, moon, water normal map,
    /// rainbow, halo).
    pub textures: [uuid::Uuid; 6],
    /// Sky reflection_probe_ambiance: minimum ambiance of every probe.
    pub probe_ambiance: f32,
}

fn srgb_to_linear(c: Vec3) -> Vec3 {
    let f = |x: f32| {
        let x = x.max(0.0);
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    };
    Vec3::new(f(c.x), f(c.y), f(c.z))
}

/// LLPipeline::setupHWLights (pipeline.cpp) mSunDiffuse / mMoonDiffuse:
/// the sky's light color scaled down so its largest component is at most 1,
/// then clamped to [0, 1]. LLPipeline::bindDeferredShader hands these to the
/// deferred lighting (sunlight_color / moonlight_color), so objects never see
/// a light brighter than white, whatever the sky's sunlight_color.
pub fn normalized_light(c: Vec3) -> Vec3 {
    let max = c.max_element();
    let c = if max > 1.0 { c / max } else { c };
    c.clamp(Vec3::ZERO, Vec3::ONE)
}

fn exp3(v: Vec3) -> Vec3 {
    Vec3::new(v.x.exp(), v.y.exp(), v.z.exp())
}

/// Number of local time of day presets (`Panels::time_of_day` 1..=5).
pub const TIME_OF_DAY_PRESETS: u8 = 5;

/// The presets in the order of the Legacy Viewer's World > Environment menu
/// (Sunrise, Midday, Midday (Legacy), Sunset, Midnight); their numbers stay
/// those saved in the settings.
pub const TIME_OF_DAY_ORDER: [u8; 5] = [1, 2, 5, 3, 4];

/// The library sky of a time of day preset (LLEnvironment::KNOWN_SKY_*,
/// llenvironment.cpp), which World > Environment applies with
/// setManualEnvironment(ENV_LOCAL, KNOWN_SKY_*): 1 sunrise, 2 midday,
/// 3 sunset, 4 midnight, 5 the legacy midday.
pub fn time_of_day_sky(preset: u8) -> Option<uuid::Uuid> {
    let id = match preset {
        1 => 0x01e41537_ff51_2f1f_8ef7_17e4df760bfb,
        2 => 0xc46226b4_0e43_5a56_9708_d27ca1df3292,
        3 => 0x084e26cd_a900_28e8_08d0_64a9de5c15e2,
        4 => 0x8a01b97a_cb20_c1ea_ac63_f7ea84ad0090,
        5 => 0x6c83e853_e7f8_cad7_8ee6_5f31c453721c,
        _ => return None,
    };
    Some(uuid::Uuid::from_u128(id))
}

/// Sun of a time of day preset for the built-in sky shown when its library
/// sky cannot be fetched (and in the offline demo): 1 sunrise, 2 and 5
/// noon, 3 sunset, 4 midnight (sun below the horizon, moon up).
pub fn time_of_day_sun(preset: u8) -> Vec3 {
    match preset {
        1 => Vec3::new(1.0, 0.15, 0.08).normalize(),
        3 => Vec3::new(-1.0, -0.15, 0.08).normalize(),
        4 => Vec3::new(-0.2, 0.3, -0.93).normalize(),
        _ => midday_sun(),
    }
}

/// A pleasant midday direction (SL default "Midday" has the sun high, slightly east).
pub fn midday_sun() -> Vec3 {
    Vec3::new(0.35, 0.25, 0.9).normalize()
}

/// The sky ambient lightened by the cloud shadow (calculateLightSettings
/// tmpAmbient).
fn sky_tmp_ambient(sky: &SkyFrame) -> Vec3 {
    sky.ambient + (Vec3::ONE - sky.ambient) * sky.cloud_shadow * 0.5
}

/// The volumetric clouds' inputs for a frame (Settings::volumetric_clouds);
/// None keeps the Legacy Viewer's flat layer. The pattern is anchored to the
/// grid: the camera's position is relative to its region, whose south-west
/// corner is the high half of the handle (x) and the low half (y), metres.
pub fn clouds_frame(
    on: bool,
    main_region: Option<aurora_net::RegionHandle>,
    texture_size: Option<(u32, u32)>,
    texture_revision: u64,
) -> Option<aurora_render::CloudsFrame> {
    on.then(|| aurora_render::CloudsFrame {
        region_origin: main_region.map_or([0.0; 2], |h| [(h >> 32) as f64, (h & 0xffff_ffff) as f64]),
        texture_size: texture_size.unwrap_or((0, 0)),
        texture_revision,
        wind_km: [0.0; 2],
        wind_m_s: [0.0; 2],
        time_s: 0.0,
        layers: aurora_render::CloudLayers::default(),
        pinned: false,
        ground: None,
    })
}

/// How fast the wind is at the clouds against the wind the
/// region gives at the camera (the wind aloft is two to three times the
/// ground's).
pub const CLOUD_WIND_ALOFT: f32 = 2.0;

/// The clouds' wind at most (m/s), and how slowly it follows
/// the wind below (s, the time constant of its smoothing).
pub const CLOUD_WIND_MAX: f32 = 25.0;
pub const CLOUD_WIND_SMOOTH_S: f32 = 90.0;

/// The cloud kinds of the region's sky (clouds.wgsl "cloud
/// types"): drawn from what its EEP sky says of its one layer (the cover,
/// `cloud_variance`, the detail's density) and from the camera's place on
/// the grid (`camera_m`), slowly varying fields some 20 km across: nothing
/// jumps at a region's border (a seed of each region's own shifted the
/// whole pattern there), and nothing is written anywhere (AGENTS.md, "No
/// data of our own in shared places"). The Aurora Weather window's Clouds
/// card replaces them for this viewer (`own`).
pub fn cloud_layers(
    sky: &SkyFrame,
    camera_m: Option<[f64; 2]>,
    own: Option<&crate::weather::WeatherSettings>,
) -> aurora_render::CloudLayers {
    // AURORA_CLOUD_FRONTS=<strength>[,<km>]: weather fronts for a launch
    // (0..1), whatever the Clouds card says; with <km>, the camera held that
    // far ahead of a cold front (0: on it; one system is ~47 km), the fronts
    // still
    static FRONTS: std::sync::OnceLock<Option<(f32, Option<f32>)>> = std::sync::OnceLock::new();
    let fronts = *FRONTS.get_or_init(|| {
        let v = std::env::var("AURORA_CLOUD_FRONTS").ok()?;
        let mut it = v.split(',').map(|x| x.trim().parse::<f32>().ok());
        let strength = it.next().flatten()?.clamp(0.0, 1.0);
        Some((strength, it.next().flatten().filter(|x| x.is_finite())))
    });
    let mut l = region_cloud_layers(sky, camera_m, own);
    if let Some((strength, at)) = fronts {
        l.fronts = strength;
        l.front_at = at;
    }
    l
}

/// The cloud quality in effect: Preferences', or
/// `AURORA_CLOUD_QUALITY=low|medium|high` for a launch.
pub fn cloud_quality(setting: crate::weather::WeatherQuality) -> crate::weather::WeatherQuality {
    use crate::weather::WeatherQuality;
    static Q: std::sync::OnceLock<Option<WeatherQuality>> = std::sync::OnceLock::new();
    Q.get_or_init(|| match std::env::var("AURORA_CLOUD_QUALITY").ok()?.trim() {
        "low" => Some(WeatherQuality::Low),
        "medium" => Some(WeatherQuality::Medium),
        "high" => Some(WeatherQuality::High),
        _ => None,
    })
    .unwrap_or(setting)
}

/// The kinds of cloud a quality leaves out, by their GPU cost: Low draws
/// the low layer alone, of one type and not shaped by the land and the sea
/// (`CloudLayers::trimmed`), Medium the mid layer, the cirrus, the types and
/// the land and sea too, High the storm towers and the fronts as well. On an
/// RTX 3090 at 2549 x 1392, a fair sky: Low about 1.5 times the single
/// layer's cost before the kinds, Medium and High about 2.3 times (more with
/// towers). The shadows cost next to nothing and stay at every quality.
pub fn cap_cloud_layers(l: &mut aurora_render::CloudLayers, quality: crate::weather::WeatherQuality) {
    use crate::weather::WeatherQuality;
    if quality != WeatherQuality::High {
        l.towers = 0.0;
        l.fronts = 0.0;
        l.front_at = None;
    }
    if quality == WeatherQuality::Low {
        l.mid = 0.0;
        l.high = 0.0;
        l.trimmed = true;
    }
}

/// Smooth value noise (0..1) over the grid, `cell_m` metres to
/// a lattice cell, one field per `salt`.
fn grid_noise(at_m: [f64; 2], cell_m: f64, salt: u64) -> f32 {
    let hash = |i: i64, j: i64| {
        // splitmix64 of the lattice point and the salt
        let mut z = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (j as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f) ^ salt;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    };
    let (x, y) = (at_m[0] / cell_m, at_m[1] / cell_m);
    let (i, j) = (x.floor() as i64, y.floor() as i64);
    let s = |t: f64| (t * t * (3.0 - 2.0 * t)) as f32;
    let (fx, fy) = (s(x - x.floor()), s(y - y.floor()));
    let a = hash(i, j) + (hash(i + 1, j) - hash(i, j)) * fx;
    let b = hash(i, j + 1) + (hash(i + 1, j + 1) - hash(i, j + 1)) * fx;
    a + (b - a) * fy
}

/// The place in the cloud fields, the same everywhere (the
/// fields themselves vary across the grid).
const CLOUD_SEED_KM: [f32; 2] = [37.0, 71.0];
/// How far the cloud kinds take to change (m): a lattice cell
/// of their fields.
const CLOUD_KINDS_M: f64 = 20_000.0;

fn region_cloud_layers(
    sky: &SkyFrame,
    camera_m: Option<[f64; 2]>,
    own: Option<&crate::weather::WeatherSettings>,
) -> aurora_render::CloudLayers {
    let seed_km = CLOUD_SEED_KM;
    let at = camera_m.unwrap_or([0.0; 2]);
    let [r1, r2, r3, r4] = [1u64, 2, 3, 4].map(|salt| grid_noise(at, CLOUD_KINDS_M, salt.wrapping_mul(0x51_7cc1_b727_220a)));
    // AURORA_CLOUD_LAYERS=<variety>,<towers>,<mid>,<high>[,<cover>,<shape>,<thickness>]
    // (0..1, the thickness 0.3..2): these kinds for a launch, whatever the
    // region and the Clouds card say; with the last three, the low clouds'
    // own cover, shape and thickness as the card sets them
    static FORCED: std::sync::OnceLock<Option<Vec<f32>>> = std::sync::OnceLock::new();
    let forced = FORCED.get_or_init(|| {
        let v: Vec<f32> = std::env::var("AURORA_CLOUD_LAYERS")
            .ok()?
            .split(',')
            .filter_map(|x| x.trim().parse::<f32>().ok())
            .map(|x| x.clamp(0.0, 2.0))
            .collect();
        (v.len() == 4 || v.len() == 7).then_some(v)
    });
    if let Some(v) = forced {
        return aurora_render::CloudLayers {
            variety: v[0].min(1.0),
            towers: v[1].min(1.0),
            mid: v[2].min(1.0),
            high: v[3].min(1.0),
            seed_km,
            own_low: v.len() == 7,
            cover: v.get(4).copied().unwrap_or(0.0).min(1.0),
            kind: v.get(5).copied().unwrap_or(0.0).min(1.0),
            thickness: v.get(6).copied().unwrap_or(1.0),
            ..Default::default()
        };
    }
    if let Some(w) = own {
        return aurora_render::CloudLayers {
            variety: w.clouds_variety,
            towers: w.clouds_towers,
            mid: w.clouds_mid,
            high: w.clouds_high,
            seed_km,
            own_low: true,
            cover: w.clouds_cover,
            kind: w.clouds_shape,
            thickness: w.clouds_thickness,
            fronts: w.clouds_fronts,
            front_at: None,
            trimmed: false,
        };
    }
    let smooth = |a: f32, b: f32, v: f32| {
        let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // the cover of the region's layer (clouds.rs `coverage`)
    let cover = smooth(0.1, 0.66, sky.cloud_shadow);
    // a sky the region keeps clear stays clear, as its flat layer is: no
    // mid layer and no cirrus without some cover
    let some = smooth(0.02, 0.12, sky.cloud_shadow);
    aurora_render::CloudLayers {
        variety: (0.3 + 0.35 * r1 + 0.35 * sky.cloud_variance.clamp(0.0, 1.0)).min(1.0),
        // towers in the thicker skies of heaps only, some regions more
        towers: smooth(0.3, 0.6, cover) * (0.2 + 0.8 * r2),
        // a mid layer in most skies (none where the field is low, a few in
        // ten), thicker as the cover grows
        mid: if r3 < 0.25 {
            0.0
        } else {
            ((r3 - 0.25) * 0.8 * (0.5 + cover)).min(1.0) * some
        },
        // cirrus in most, more with a dense detail layer
        high: ((0.15 + 0.6 * r4) * (0.7 + 0.3 * sky.cloud_pos_density2.z.clamp(0.0, 1.0))).min(1.0) * some,
        seed_km,
        thickness: 1.0,
        ..Default::default()
    }
}

/// Whether the colored sky ambient is on, the setting being `on`.
/// AURORA_COLORED_AMBIENT forces it for a launch: `0` off, `1` on, `alt` one
/// second each, for an A/B on a still scene.
pub fn colored_ambient_now(on: bool) -> bool {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let mode = MODE.get_or_init(|| std::env::var("AURORA_COLORED_AMBIENT").ok().map(|v| v.trim().to_owned()));
    let secs = START.get_or_init(Instant::now).elapsed().as_secs();
    colored_ambient(mode.as_deref(), on, secs)
}

fn colored_ambient(mode: Option<&str>, on: bool, secs: u64) -> bool {
    match mode {
        Some("0") => false,
        Some("1") => true,
        Some("alt") => secs.is_multiple_of(2),
        _ => on,
    }
}

/// Whether a sky of this reflection probe ambiance is tone mapped: a classic
/// sky (ambiance 0) is not, whatever the tone mapper chosen (no_post in
/// LLPipeline::tonemap). Preferences grey the tone mapper choice then.
pub fn tone_mapped(probe_ambiance: f32) -> bool {
    probe_ambiance != 0.0
}

impl Environment {
    /// Environment for a region without (or before) its EEP settings: the
    /// default sky with the simulator's sun.
    #[cfg(test)]
    pub fn from_sun(sun_dir: Vec3, draw_distance: f32) -> Environment {
        Self::from_eep(
            &SkyFrame::with_sun(sun_dir),
            &WaterFrame::default(),
            glam::Vec2::ZERO,
            draw_distance,
        )
    }

    /// Lighting from an EEP sky frame. `cloud_scroll` is the accumulated
    /// cloud offset (LLEnvironment::mCloudScrollDelta).
    pub fn from_eep(sky: &SkyFrame, water: &WaterFrame, cloud_scroll: glam::Vec2, draw_distance: f32) -> Environment {
        Self::build(sky, water, cloud_scroll, draw_distance)
    }

    /// The experimental colored sky ambient (Settings::colored_sky_ambient):
    /// the first PBR release lit with the sky's ambient colour x
    /// RenderSkyAmbientScale 0.7, made linear (atmosphericsFuncs.glsl
    /// calcAtmosphericVarsLinear and settings.xml, tag
    /// Second_Life_Release#843866d-DRTVWR-559), where the Legacy Viewer now
    /// lights with the grey luminance of a softened ambient. The HDR skies
    /// take it in their hemisphere colours here; the shaders do the classic
    /// and linear ones (SkyParams::colored_ambient).
    pub fn with_colored_ambient(mut self, sky: &SkyFrame, on: bool) -> Environment {
        self.sky.colored_ambient = on;
        if on && tone_mapped(sky.probe_ambiance) {
            let amblit = srgb_to_linear(sky_tmp_ambient(sky).max(Vec3::ZERO) * 0.7);
            (self.zenith, self.horizon, self.ground) = (amblit, amblit, amblit);
        }
        self
    }

    fn build(sky: &SkyFrame, water: &WaterFrame, scroll: glam::Vec2, draw_distance: f32) -> Environment {
        let sun = sky.sun_direction();
        let moon = sky.moon_direction();
        let sun_up = sun.z >= 0.0;
        let moon_up = moon.z >= 0.0;
        let light = if sun_up {
            sun
        } else if moon_up {
            moon
        } else {
            Vec3::NEG_Z
        };
        // clamped light norm (LLEnvironment::getClampedLightNorm)
        let mut light_norm = light;
        if light_norm.z < -0.1 {
            light_norm.z = -0.1;
        }

        // calculateLightSettings
        let max_y = sky.max_y;
        let light_atten = (sky.blue_density + Vec3::splat(sky.haze_density * 0.25)) * sky.density_multiplier * max_y;
        let total_density = sky.blue_density + Vec3::splat(sky.haze_density);
        let transmittance = exp3(-total_density * (sky.density_multiplier * max_y));
        let limit = f32::EPSILON * 8.0;
        let mut lighty = light.z.abs();
        if lighty >= limit {
            lighty = 1.0 / lighty;
        }
        let lighty = lighty.max(limit);
        let sun_diffuse = sky.sunlight * exp3(-light_atten * lighty) * transmittance;
        let tmp_ambient = sky_tmp_ambient(sky);
        let moon_brightness = if moon_up { sky.moon_brightness } else { 0.001 };
        let moon_diffuse = sky.sunlight * exp3(-light_atten * lighty) * transmittance * moon_brightness;

        let day = ((sun.z + 0.08) / 0.3).clamp(0.0, 1.0);
        // objects: the moon shares the sun's color (getMoonlightColor), with
        // no 0.7 (atmosphericsFuncs.glsl); black with neither up
        let object_sunlight = if sun_up || moon_up {
            normalized_light(sky.sunlight)
        } else {
            Vec3::ZERO
        };
        let (sun_color, zenith, horizon, ground) = if tone_mapped(sky.probe_ambiance) {
            // A sky with a reflection probe ambiance lights surfaces as
            // softenLightF's non-classic branch (calcAtmosphericVarsLinear,
            // RenderHDRSkySunlightScale and RenderSkyAmbientScale 1): the
            // objects' light attenuated along the light, made linear, x 3 of
            // pbrBaseLight (shade_pbr divides the diffuse by PI as pbrPunctual
            // does); the sky ambient is amblit's grey luminance, what the
            // probes mix with by their ambiance. The automatic exposure makes
            // up for the absolute level, as in the Legacy Viewer.
            let sunlit = srgb_to_linear(object_sunlight * exp3(-light_atten / light_norm.z.max(1e-6)));
            let amblit = srgb_to_linear(tmp_ambient.max(Vec3::ZERO).powf(0.9) * 0.57);
            let grey = Vec3::splat(amblit.dot(Vec3::new(0.2126, 0.7152, 0.0722)));
            (sunlit * 3.0, grey, grey, grey)
        } else {
            // Absolute scale of the classic (sRGB-like) light colors without
            // tone mapping: the default noon sun normalised to a radiance of ~3.
            let sun_scale = 15.0;
            let diffuse = if sun_up { sun_diffuse } else { moon_diffuse * 0.6 };
            let sun_color = srgb_to_linear(diffuse.min(Vec3::splat(3.0))) * sun_scale * (1.0 - sky.cloud_shadow * 0.35);
            let amb = srgb_to_linear(tmp_ambient.min(Vec3::splat(3.0))) * 3.2;
            // tint the upper hemisphere with the sky's blue
            let tint = srgb_to_linear((sky.blue_horizon * sky.blue_density * 1.6).min(Vec3::splat(2.0)));
            // desaturated: the ambient comes from the whole sky, not just its blue
            let grey = (tint.x + tint.y + tint.z) / 3.0;
            let sky_tint = Vec3::splat(grey).lerp(tint, 0.45);
            let night_amb = Vec3::new(0.66, 0.66, 1.2) * 0.0125 * (1.0 - day);
            (
                sun_color,
                amb * 1.1 + sky_tint * 0.6 * day + night_amb,
                amb + sky_tint * 0.3 * day + night_amb,
                amb * 0.45 + night_amb * 0.5,
            )
        };
        let diffuse = if sun_up { sun_diffuse } else { moon_diffuse * 0.6 };

        // haze color and density (calcAtmosphericVars)
        let mut haze = sky.blue_horizon * sky.blue_density * (diffuse * (1.0 - sky.cloud_shadow) + tmp_ambient)
            + Vec3::splat(sky.haze_horizon * sky.haze_density) * (diffuse * (1.0 - sky.cloud_shadow) + tmp_ambient);
        haze = haze.min(Vec3::splat(2.0));
        let fog_color = srgb_to_linear(haze * 2.0).min(Vec3::splat(4.0));
        let total = (total_density.x + total_density.y + total_density.z) / 3.0;
        let sl_density = total * sky.density_multiplier * sky.distance_multiplier;
        let fog_density = sl_density.max(0.35 / draw_distance.max(32.0));

        let hdr_scale = if sky.probe_ambiance != 0.0 {
            sky.gamma.max(0.0).sqrt() * 2.0
        } else {
            1.0
        };
        let sky_params = SkyParams {
            light_norm,
            // skyV.glsl: "magic 0.7 to match legacy color" for the moon
            sunlight: if sun_up { sky.sunlight } else { sky.sunlight * 0.7 },
            object_sunlight,
            gamma: sky.gamma,
            ambient: sky.ambient,
            blue_horizon: sky.blue_horizon,
            blue_density: sky.blue_density,
            haze_horizon: sky.haze_horizon,
            haze_density: sky.haze_density,
            density_multiplier: sky.density_multiplier,
            distance_multiplier: sky.distance_multiplier,
            max_y,
            glow: sky.glow,
            sun_moon_glow_factor: if sun_up {
                1.0
            } else if moon_up {
                sky.moon_brightness * 0.25
            } else {
                0.0
            },
            cloud_shadow: sky.cloud_shadow,
            cloud_color: sky.cloud_color,
            cloud_scale: sky.cloud_scale,
            cloud_variance: sky.cloud_variance,
            // SL-13084: the x scroll is negated (custom cloud textures are flipped)
            cloud_pos_density1: sky.cloud_pos_density1 + Vec3::new(-scroll.x, scroll.y, 0.0),
            cloud_pos_density2: sky.cloud_pos_density2,
            // LLSettingsSky::getDomeOffset / getDomeRadius return DOME_OFFSET
            // and DOME_RADIUS, never the sky's own values: a smaller dome moves
            // the haze glow (skyF's +50 m) below the sun, and the water then
            // reflects it away from the sun's glint.
            dome_offset: eep::LEGACY_DOME_OFFSET,
            dome_radius: eep::LEGACY_DOME_RADIUS,
            hdr_scale,
            classic: sky.can_auto_adjust,
            no_post: !tone_mapped(sky.probe_ambiance),
            colored_ambient: false,
            sun_dir: sun,
            moon_dir: moon,
            sun_scale: sky.sun_scale,
            moon_scale: sky.moon_scale,
            moon_brightness: sky.moon_brightness,
            star_brightness: sky.star_brightness,
            // slots are filled by the caller once the textures are resident
            cloud_texture: 0,
            sun_texture: 0,
            moon_texture: 0,
            // LLDrawPoolWLSky::renderSkyHazeDeferred: no rainbow nor halo
            // without a light to make them
            moisture_level: if sun_up || moon_up { sky.moisture_level } else { 0.0 },
            droplet_radius: sky.droplet_radius,
            ice_level: if sun_up || moon_up { sky.ice_level } else { 0.0 },
            rainbow_texture: 0,
            halo_texture: 0,
            // set by the caller from the preferences (world/night_sky.rs)
            stars: Default::default(),
            studio_aurora: [[0.0; 4]; 4],
        };
        let water_params = WaterParams {
            fog_color: water.fog_color,
            fog_density: water.fog_density,
            underwater_fog_mod: water.underwater_fog_mod,
            fresnel_scale: water.fresnel_scale,
            fresnel_offset: water.fresnel_offset,
            blur_multiplier: water.blur_multiplier,
            normal_scale: water.normal_scale,
            wave1: water.wave1,
            wave2: water.wave2,
            normal_texture: 0,
        };
        Environment {
            sun_dir: light,
            sun_color,
            sun_visible: day,
            zenith,
            horizon,
            ground,
            fog_color,
            fog_density,
            sky: sky_params,
            water: water_params,
            textures: [
                sky.cloud_id,
                sky.sun_id,
                sky.moon_id,
                water.normal_map,
                // fetched only while they show
                if sky_params.moisture_level > 0.0 {
                    sky.rainbow_id
                } else {
                    uuid::Uuid::nil()
                },
                if sky_params.ice_level > 0.0 {
                    sky.halo_id
                } else {
                    uuid::Uuid::nil()
                },
            ],
            probe_ambiance: sky.probe_ambiance,
        }
    }
}

/// Throttles the log line describing the interpolated sky: at most every
/// 30 s, or at once when the sky source changes (region, day cycle, altitude
/// track, time of day preset), identified by `key`.
#[derive(Debug, Default)]
pub struct SkyLog {
    last: Option<(Instant, u64)>,
}

impl SkyLog {
    pub const INTERVAL: Duration = Duration::from_secs(30);

    pub fn due(&mut self, now: Instant, key: u64) -> bool {
        let due = match self.last {
            Some((at, k)) => k != key || now.duration_since(at) >= Self::INTERVAL,
            None => true,
        };
        if due {
            self.last = Some((now, key));
        }
        due
    }
}

impl Environment {
    /// One line with what drives the lighting of this frame (for comparing
    /// with Firestorm on the grid).
    pub fn describe(&self, sky: &SkyFrame) -> String {
        let elevation = sky.sun_direction().z.clamp(-1.0, 1.0).asin().to_degrees();
        format!(
            concat!(
                "sky frame: classic {} probe ambiance {} gamma {} sun elevation {:.1} deg, ",
                "sunlight {:.3?} (objects {:.3?}), ambient {:.3?}, cloud shadow {:.3}, ",
                "haze {:.3} / {:.3}, density x {:.6}, distance x {:.3}, ",
                "sun texture {} x {:.2}, dome {} x {} (drawn {} x {})"
            ),
            sky.can_auto_adjust,
            sky.probe_ambiance,
            sky.gamma,
            elevation,
            sky.sunlight.to_array(),
            self.sky.object_sunlight.to_array(),
            sky.ambient.to_array(),
            sky.cloud_shadow,
            sky.haze_horizon,
            sky.haze_density,
            sky.density_multiplier,
            sky.distance_multiplier,
            sky.sun_id,
            sky.sun_scale,
            sky.dome_offset,
            sky.dome_radius,
            eep::LEGACY_DOME_OFFSET,
            eep::LEGACY_DOME_RADIUS,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cloud_quality_leaves_out_its_kinds() {
        use crate::weather::WeatherQuality;
        let all = aurora_render::CloudLayers {
            variety: 0.5,
            towers: 0.6,
            mid: 0.4,
            high: 0.3,
            fronts: 0.8,
            front_at: Some(3.0),
            ..Default::default()
        };
        let mut high = all;
        cap_cloud_layers(&mut high, WeatherQuality::High);
        assert_eq!(high, all, "High draws everything");
        let mut medium = all;
        cap_cloud_layers(&mut medium, WeatherQuality::Medium);
        assert_eq!((medium.towers, medium.fronts, medium.front_at), (0.0, 0.0, None));
        assert_eq!((medium.mid, medium.high, medium.trimmed), (0.4, 0.3, false));
        let mut low = all;
        cap_cloud_layers(&mut low, WeatherQuality::Low);
        assert_eq!((low.towers, low.fronts, low.mid, low.high), (0.0, 0.0, 0.0, 0.0));
        assert!(low.trimmed, "one type, no land and sea");
        assert_eq!(low.variety, 0.5, "the variety stays for the card; the shader drops it when trimmed");
    }

    #[test]
    fn the_cloud_fields_are_smooth_and_in_range() {
        let mut prev = grid_noise([0.0, 5_000.0], CLOUD_KINDS_M, 7);
        for i in 1..2_000 {
            let v = grid_noise([f64::from(i) * 50.0, 5_000.0], CLOUD_KINDS_M, 7);
            assert!((0.0..=1.0).contains(&v), "{v}");
            // 50 m steps over 20 km cells: no jump (a region border included)
            assert!((v - prev).abs() < 0.02, "jump at {} m: {prev} -> {v}", i * 50);
            prev = v;
        }
        // another salt, another field
        assert_ne!(
            grid_noise([12_345.0, 678.0], CLOUD_KINDS_M, 1),
            grid_noise([12_345.0, 678.0], CLOUD_KINDS_M, 2)
        );
    }

    #[test]
    fn a_clear_region_sky_keeps_no_mid_layer_nor_cirrus() {
        let clear = SkyFrame {
            cloud_shadow: 0.0,
            ..SkyFrame::default()
        };
        for at in [[0.0, 0.0], [256_000.0, 300_000.0], [1_000_000.0, 50_000.0]] {
            let l = region_cloud_layers(&clear, Some(at), None);
            assert_eq!((l.mid, l.high, l.towers), (0.0, 0.0, 0.0), "at {at:?}");
        }
        let cloudy = SkyFrame {
            cloud_shadow: 0.5,
            ..SkyFrame::default()
        };
        let some = (0..20).any(|i| region_cloud_layers(&cloudy, Some([f64::from(i) * 37_000.0, 0.0]), None).high > 0.0);
        assert!(some, "a cloudy sky has cirrus somewhere");
    }

    #[test]
    fn the_clouds_follow_the_setting_and_the_grid() {
        assert_eq!(
            clouds_frame(false, Some(1), Some((256, 256)), 1),
            None,
            "Legacy: nothing is asked of the renderer"
        );
        let handle = (256_000u64 << 32) | 256_256;
        let c = clouds_frame(true, Some(handle), Some((512, 256)), 7).expect("on");
        assert_eq!(c.region_origin, [256_000.0, 256_256.0]);
        assert_eq!(c.texture_size, (512, 256));
        assert_eq!(c.texture_revision, 7);
        let none = clouds_frame(true, None, None, 0).expect("on");
        assert_eq!((none.region_origin, none.texture_size), ([0.0; 2], (0, 0)));
    }

    #[test]
    fn only_skies_with_probe_ambiance_are_tone_mapped() {
        assert!(!tone_mapped(0.0));
        assert!(tone_mapped(0.5));
        assert!(tone_mapped(1.0));
        // the frame says no_post exactly when the sky is not tone mapped
        let sun = Vec3::new(0.0, 0.3, 0.95);
        let classic = Environment::from_sun(sun, 96.0);
        assert!(classic.sky.no_post);
        let hdr = SkyFrame {
            probe_ambiance: 0.6,
            ..SkyFrame::with_sun(sun)
        };
        let hdr = Environment::from_eep(&hdr, &WaterFrame::default(), glam::Vec2::ZERO, 96.0);
        assert!(!hdr.sky.no_post);
    }

    /// A sky with a probe ambiance lights surfaces as softenLightF's
    /// non-classic branch: the normalized sunlight attenuated along the light
    /// (calcAtmosphericVars), linear, x 3, and a grey ambient; a classic sky
    /// keeps its own scale.
    #[test]
    fn probe_ambiance_skies_light_as_the_legacy_linear_branch() {
        let sun = Vec3::new(0.3, 0.2, 0.88).normalize();
        let sky = SkyFrame {
            probe_ambiance: 1.0,
            can_auto_adjust: false,
            sunlight: Vec3::new(1.741, 1.741, 1.929),
            ambient: Vec3::ZERO,
            cloud_shadow: 0.54,
            ..SkyFrame::with_sun(sun)
        };
        let env = Environment::from_eep(&sky, &WaterFrame::default(), glam::Vec2::ZERO, 96.0);
        let atten = (sky.blue_density + Vec3::splat(sky.haze_density * 0.25)) * sky.density_multiplier * sky.max_y;
        let sunlit = normalized_light(sky.sunlight) * exp3(-atten / env.sky.light_norm.z);
        let expected = srgb_to_linear(sunlit) * 3.0;
        assert!((env.sun_color - expected).length() < 1e-5, "{:?} vs {expected:?}", env.sun_color);
        // amblit: pow(ambient + cloud shadow / 2, 0.9) x 0.57, its luminance
        let amblit = srgb_to_linear(Vec3::splat(0.27f32.powf(0.9) * 0.57)).x;
        for c in [env.zenith, env.horizon, env.ground] {
            assert!((c - Vec3::splat(amblit)).abs().max_element() < 1e-5, "{c:?}");
        }
        // the same sky without probe ambiance
        let classic = SkyFrame {
            probe_ambiance: 0.0,
            can_auto_adjust: true,
            ..sky
        };
        let classic = Environment::from_eep(&classic, &WaterFrame::default(), glam::Vec2::ZERO, 96.0);
        assert!(classic.sun_color.max_element() > 2.0 * env.sun_color.max_element());
        assert!(classic.zenith.z > classic.zenith.x, "{:?}", classic.zenith);
    }

    #[test]
    fn day_and_night() {
        let noon = Environment::from_sun(Vec3::new(0.0, 0.3, 0.95), 96.0);
        assert!(noon.sun_visible > 0.99);
        assert!(noon.sun_color.max_element() > 0.5, "{:?}", noon.sun_color);
        assert!(noon.zenith.is_finite() && noon.fog_color.is_finite());
        let night = Environment::from_sun(Vec3::new(0.0, 0.3, -0.95), 96.0);
        assert!(night.sun_visible < 0.01);
        assert!(night.sun_color.max_element() < noon.sun_color.max_element());
        // the moon (opposite the sun) lights the night
        assert!(night.sun_dir.z > 0.0);
        // objects are lit by the moon with the sun's normalized color
        assert_eq!(night.sky.object_sunlight, noon.sky.object_sunlight);
    }

    /// LLDrawPoolWLSky: no rainbow nor halo without a light; their textures
    /// are only wanted while they show.
    #[test]
    fn rainbow_and_halo_need_a_light() {
        let wet = |sun: Vec3, moon: Vec3| {
            let sky = SkyFrame {
                moisture_level: 0.8,
                ice_level: 0.6,
                moon_rotation: glam::Quat::from_rotation_arc(Vec3::X, moon),
                ..SkyFrame::with_sun(sun)
            };
            Environment::from_eep(&sky, &WaterFrame::default(), glam::Vec2::ZERO, 96.0)
        };
        let day = wet(Vec3::new(0.0, 0.3, 0.95), Vec3::new(0.0, -0.3, -0.95));
        assert_eq!((day.sky.moisture_level, day.sky.ice_level), (0.8, 0.6));
        assert!(!day.textures[4].is_nil() && !day.textures[5].is_nil());
        let dark = wet(Vec3::new(0.0, 0.3, -0.95), Vec3::new(0.0, -0.3, -0.95));
        assert_eq!((dark.sky.moisture_level, dark.sky.ice_level), (0.0, 0.0));
        assert!(dark.textures[4].is_nil() && dark.textures[5].is_nil());
        let dry = Environment::from_sun(Vec3::new(0.0, 0.3, 0.95), 96.0);
        assert!(dry.textures[4].is_nil() && dry.textures[5].is_nil());
    }

    #[test]
    fn sky_log_throttle() {
        let mut log = SkyLog::default();
        let t0 = Instant::now();
        assert!(log.due(t0, 1));
        assert!(!log.due(t0 + Duration::from_secs(10), 1));
        // a new sky source logs at once
        assert!(log.due(t0 + Duration::from_secs(11), 2));
        assert!(!log.due(t0 + Duration::from_secs(40), 2));
        assert!(log.due(t0 + Duration::from_secs(41), 2));
    }

    #[test]
    fn object_light_is_normalized() {
        // EEP skies often carry sunlight_color above 1 (legacy x 3 scale)
        let n = normalized_light(Vec3::new(2.25, 2.4, 3.0));
        assert!((n - Vec3::new(0.75, 0.8, 1.0)).length() < 1e-6, "{n:?}");
        let dim = Vec3::new(0.7342, 0.7815, 0.8999);
        assert_eq!(normalized_light(dim), dim);
        assert_eq!(normalized_light(Vec3::new(-0.5, 0.2, 0.3)), Vec3::new(0.0, 0.2, 0.3));
    }

    #[test]
    fn colored_ambient_follows_the_setting_unless_forced_and_lights_hdr_skies_in_color() {
        assert!(!colored_ambient(None, false, 0));
        assert!(colored_ambient(None, true, 1));
        assert!(!colored_ambient(Some("0"), true, 0));
        assert!(colored_ambient(Some("1"), false, 1));
        assert!(colored_ambient(Some("alt"), false, 4));
        assert!(!colored_ambient(Some("alt"), true, 5));
        // a warm HDR sky: the ambient x 0.7 made linear, its tint kept
        let sky = SkyFrame {
            probe_ambiance: 1.0,
            ambient: Vec3::new(0.9, 0.6, 0.5),
            cloud_shadow: 0.0,
            ..SkyFrame::with_sun(midday_sun())
        };
        let grey = Environment::from_eep(&sky, &WaterFrame::default(), glam::Vec2::ZERO, 96.0);
        let colored = grey.with_colored_ambient(&sky, true);
        let expected = srgb_to_linear(Vec3::new(0.9, 0.6, 0.5) * 0.7);
        for c in [colored.zenith, colored.horizon, colored.ground] {
            assert!((c - expected).length() < 1e-5, "{c:?}");
        }
        assert!(colored.sky.colored_ambient);
        assert!(colored.zenith.x > colored.zenith.z && grey.zenith.x == grey.zenith.z);
        // off: unchanged
        let off = grey.with_colored_ambient(&sky, false);
        assert_eq!(off.zenith, grey.zenith);
        // classic and linear skies: the shaders take it, the hemisphere
        // colours (their IBL fallback, the water) stay as they are
        for (can_auto_adjust, probe_ambiance) in [(true, 0.0), (false, 0.0)] {
            let sky = SkyFrame {
                can_auto_adjust,
                probe_ambiance,
                ..sky
            };
            let plain = Environment::from_eep(&sky, &WaterFrame::default(), glam::Vec2::ZERO, 96.0);
            let colored = plain.with_colored_ambient(&sky, true);
            assert!(colored.sky.colored_ambient);
            assert_eq!(
                (colored.zenith, colored.horizon, colored.ground),
                (plain.zenith, plain.horizon, plain.ground)
            );
        }
    }
}
