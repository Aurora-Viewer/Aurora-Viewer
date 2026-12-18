// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/cloudsF.glsl
//     Copyright (C) 2005, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Volumetric clouds: a sky-attached layer raymarched in compute and
//! composited into the sky pass (shaders/clouds.wgsl), an Aurora choice
//! beside the Legacy Viewer's flat cloud layer (the Legacy path is the one
//! the sky shader already has; nothing here runs with the setting off).
//!
//! The layer sits at real cloud heights above the camera and follows it like
//! the Legacy Viewer's sky dome (`cloudsF.glsl`: the dome is drawn around the
//! camera), so it is never reached and never meets a build: it is sky,
//! behind everything. Its pattern is anchored to the world's horizontal
//! position (a little parallax when the camera moves), and shaped by the sky
//! settings the Legacy layer reads: the cloud texture and the density
//! parameters give the coverage (the weather map), `cloud_shadow` and the
//! density give the cloud type (height profile), the sun, moon and ambient
//! colours light them, `cloud_scale` sizes them and the scroll moves them.
//!
//! Per frame (Medium):
//!
//! 1. the weather map, drawn by the scene shader (env.wgsl
//!    `fs_cloud_weather`) only when its parameters changed ([`Params::weather_key`]);
//! 2. the noise textures: read from the shipped file (clouds_noise.rs) by a
//!    thread and uploaded the frame it is done, then nothing; when the file
//!    cannot be read, a slice of the base noise a frame for 16 frames;
//! 3. the trace: a quarter of the half resolution sky pixels, a march of 64
//!    steps (up to 96 at grazing angles; stills 128) with a light march per sample;
//! 4. the reconstruction: the half resolution image from the trace and the
//!    history, reprojected for the camera's rotation and its horizontal
//!    move, clamped to the trace's neighbourhood;
//! 5. in scene pass A, right after the sky: a full screen triangle blending
//!    `dst * T + L` ([`Clouds::draw`]). The haze, the stars, the moon and the
//!    sun already drawn are seen through the transmittance.
//!
//! Design: the Horizon Zero Dawn cloud model (Schneider & Vos, SIGGRAPH
//! 2015), Frostbite's energy conserving integration (Hillaire, SIGGRAPH
//! 2016).

use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// Side of the weather map. Must match env.wgsl `CLOUD_WEATHER_SIZE`.
pub const WEATHER_SIZE: u32 = 512;
const BASE_SIZE: u32 = 128;
const DETAIL_SIZE: u32 = 32;
const CURL_SIZE: u32 = 128;
/// Layers of the base noise made a frame.
const SLICE: u32 = 8;
/// Frames the base noise takes (`BASE_SIZE / SLICE`).
pub const NOISE_FRAMES: u32 = BASE_SIZE / SLICE;
/// The pattern repeats every `PERIOD_KM` km: a multiple of the base noise
/// (10.5 km across), the detail noise (0.5 km), the curl noise (3 km) and of the
/// weather tiles ([`tile_km`]), so that wrapping the camera's position in it
/// shows nothing.
const PERIOD_KM: f64 = 105.0;
/// The camera's offset in the pattern wraps every 64 periods:
/// the fields whose scale does not divide [`PERIOD_KM`] (the cloud types,
/// the towers, the reforming, the mid layer's and the cirrus's turned
/// noises) jumped at each wrap of a single period. f32 still holds half a
/// metre at 6,720 km.
pub const WRAP_KM: f64 = PERIOD_KM * 64.0;
/// Texels of the clouds' shadow map a side (clouds.wgsl
/// `gen_shadow`): 190 m each over its 24 km.
const SHADOW_PX: u32 = 128;
/// Texels of the ground map a side (`CloudGround::px`).
pub const GROUND_PX: u32 = 64;
/// Steps of the march and taps of the light march (Medium).
const STEPS: u32 = 64;
const LIGHT_STEPS: u32 = 5;
/// A still (a photo, a tile of one, a cube face) is traced once, with no
/// history: every pixel of the frame, more steps, and a few sub-samples whose
/// jitter is spread over the step grid.
const STILL_STEPS: u32 = 128;
const STILL_LIGHT_STEPS: u32 = 6;
const STILL_SAMPLES: u32 = 4;

/// A frame that is drawn once and read back (a photo, one tile of a tiled
/// photo, a face of a 360 degree photo): it is traced in full and takes no
/// part in the live history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StillSpec {
    /// The frame's first pixel in the whole image (0, 0 unless it is a
    /// tile): the jitter is keyed on the whole image's pixels, so that
    /// neighbouring tiles agree along their border.
    pub origin: (u32, u32),
}

/// The pixel of the whole photo that a tile starts at. `part` is the tile's
/// part of the photo in fractions (left, top, width, height: the renderer's
/// `photo_part`), `photo` the whole photo's size in pixels.
pub fn still_origin(part: [f32; 4], photo: (u32, u32)) -> (u32, u32) {
    let at = |fraction: f32, side: u32| (fraction.max(0.0) * side as f32).round() as u32;
    (at(part[0], photo.0), at(part[1], photo.1))
}

/// The Earth's radius (km): the layer's planet when the world is flat.
const EARTH_KM: f32 = crate::curvature::EARTH_RADIUS / 1000.0;

/// Seconds of wind per km of height a heap's top leans by.
const LEAN_S_PER_KM: f32 = 25.0;

/// The storm towers' tops and the tallest heap's (km): clouds.wgsl
/// TOWER_TOP and HEAP_MAX (a test pins them).
const TOWER_TOP_KM: f32 = 2.9;
const HEAP_MAX_KM: f32 = 2.15;

/// The low shell's top (km): the towers' when there are any, else the
/// tallest heap's (twice the layer's depth, up to HEAP_MAX_KM).
fn low_shell_top((bottom, top): (f32, f32), towers: f32) -> f32 {
    if towers > 0.001 {
        top.max(TOWER_TOP_KM)
    } else {
        (bottom + (top - bottom) * 2.0).min(HEAP_MAX_KM).max(top)
    }
}

/// Weather fronts' heading in the pattern (clouds.wgsl
/// `front_at`): the classic mid-latitude system, its fronts lying south-west
/// to north-east and moving east-south-east. Whole numbers, so that the
/// fronts repeat with the pattern (one system per 105 / √5 ≈ 47 km: within
/// the horizon of a small planet).
const FRONT_HEADING: [f32; 2] = [2.0, -1.0];
/// Systems passing a place per UTC day (one every 2 hours,
/// some 6.5 m/s against the pattern): a whole number, so that the clock's
/// wrap at midnight does not jump.
const FRONTS_PER_DAY: f32 = 12.0;

/// The fronts' uniform (clouds.wgsl `u.front`): heading, phase
/// and strength; 0 when off. With `front_at` (a demo), the phase puts the
/// camera that many km ahead of a cold front and the strength is negative.
fn front_uniform(l: &crate::types::CloudLayers, off: [f32; 2], time_s: f32) -> [f32; 4] {
    let strength = l.fronts.clamp(0.0, 1.0);
    if strength <= 0.0 {
        return [0.0; 4];
    }
    let [kx, ky] = FRONT_HEADING;
    match l.front_at {
        Some(at) => [
            kx,
            ky,
            ((off[0] * kx + off[1] * ky - at * kx.hypot(ky)) / PERIOD_KM as f32).rem_euclid(1.0),
            -strength,
        ],
        None => [kx, ky, (time_s * FRONTS_PER_DAY / 86_400.0).rem_euclid(1.0), strength],
    }
}

/// Mean density of the air (1 up to its base) between two
/// heights over the sea (km), as common.wgsl `air_mean`
/// ([`crate::curvature::thin_air`]).
fn air_mean_km(radius: Option<f32>, za: f32, zb: f32) -> f32 {
    let Some(radius) = radius else {
        return 1.0;
    };
    let (base, scale) = crate::curvature::thin_air(radius);
    let (base, h) = (base / 1000.0, scale / 1000.0);
    let a = (za.min(zb) - base).max(0.0);
    let b = (za.max(zb) - base).max(0.0);
    if b - a < 1e-3 {
        return (-a / h).exp();
    }
    (h * ((-a / h).exp() - (-b / h).exp()) / (b - a)).max(1e-3)
}

/// The layer's planet for planet curvature's radius (m): the same planet
/// as the sea's, within the radii the setting allows.
fn planet_km(radius: f32) -> f32 {
    if radius.is_finite() {
        radius.clamp(crate::curvature::radius_floor(), crate::curvature::RADIUS_MAX) / 1000.0
    } else {
        EARTH_KM
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CloudU {
    inv_vp: [[f32; 4]; 4],
    prev_vp: [[f32; 4]; 4],
    sun: [f32; 4],
    sun_col: [f32; 4],
    amb_col: [f32; 4],
    haze: [f32; 4],
    cam: [f32; 4],
    delta: [f32; 4],
    drift: [f32; 4],
    layer: [f32; 4],
    sizes: [u32; 4],
    misc: [u32; 4],
    gen_z: [u32; 4],
    planet: [f32; 4],
    scene: [f32; 4],
    wind: [f32; 4],
    layers: [f32; 4],
    seed: [f32; 4],
    aloft: [f32; 4],
    low: [f32; 4],
    front: [f32; 4],
    ground: [f32; 4],
}

/// What a frame gives the clouds, worked out from the sky ([`Params::new`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    /// Rotation-only view-projection and its inverse.
    pub vp: Mat4,
    pub inv_vp: Mat4,
    /// Direction towards the light (z-up).
    pub light: Vec3,
    /// Linear radiance of the light, and of the sky light, on a cloud.
    pub sun_col: Vec3,
    pub amb_col: Vec3,
    /// Haze the far clouds melt into (linear), and its distance of 1/e (km).
    pub haze: Vec3,
    pub haze_km: f32,
    /// The camera's position on the grid (km, horizontal).
    pub camera_km: [f64; 2],
    /// The pattern's offset (km): the density parameters' position, which
    /// holds the scroll.
    pub pattern_km: [f64; 2],
    /// Bottom and top of the layer above the camera (km), and its type.
    pub layer: (f32, f32),
    pub kind: f32,
    /// Side of a weather tile (km).
    pub tile_km: f32,
    pub extinction: f32,
    /// Hash of what the weather map is made of ([`weather_key`]).
    pub weather_key: u64,
    /// The radius of the planet the layer lies around (km): planet
    /// curvature's (curvature.rs), the Earth's when the world is flat.
    pub planet_km: f32,
    /// The camera's height above the sea (km), and whether the world is
    /// drawn curved: then the clouds go on under eye level, where the sky
    /// shows down to the sea's horizon.
    pub sea_below_km: f32,
    pub curved: bool,
    /// The layer lies at its heights over the sea, not over the
    /// camera. From half way up to its base the camera may be in it or
    /// above it: every pixel is traced, up to what the depth holds, and the
    /// clouds are drawn after the water, over the ground and the sea.
    pub over_geometry: bool,
    /// The projection's near plane (m), to read the depth as a distance.
    pub near_m: f32,
    /// The camera's view axis (z-up): the depth is a distance along it,
    /// also off the picture's centre (a photo's tiles, a VR eye).
    pub forward: Vec3,
    /// The layers at fixed heights over the sea (the camera at
    /// its own height among them); otherwise over the camera.
    pub pinned: bool,
    /// The wind at the low clouds (km/s), the clock (s), the
    /// layers beyond the region's one, and the drift of the mid layer and
    /// the cirrus beyond the low clouds' (km, wrapped in PERIOD_KM).
    pub wind_km_s: [f32; 2],
    pub time_s: f32,
    pub layers: crate::types::CloudLayers,
    pub aloft_km: [f32; 4],
    /// The Clouds card's own low clouds (clouds.wgsl `u.low`).
    pub low: [f32; 4],
    /// The ground under the clouds (`CloudsFrame::ground`).
    pub ground: Option<std::sync::Arc<crate::types::CloudGround>>,
}

impl Params {
    /// None when the Legacy layer would draw nothing: no cloud scale, no
    /// cloud texture yet, or a density of at most [`LAYER_MIN`]
    /// (`cloud_pos_density1.z`: the Legacy shader scales the cloud term by it
    /// before it saturates, ×10 then min 1, cloudsF.glsl under
    /// indra/newview/app_settings/shaders/class1/deferred).
    pub fn new(f: &crate::types::FrameParams, c: &crate::types::CloudsFrame, vp: Mat4, inv_vp: Mat4) -> Option<Params> {
        let origin_m = c.region_origin;
        let s = &f.sky;
        if !layer_drawn(s.cloud_scale, s.cloud_texture, s.cloud_pos_density1.z) {
            return None;
        }
        // The Clouds card's own shape for the low clouds
        let own = c.layers.own_low;
        let kind = if own {
            c.layers.kind.clamp(0.0, 1.0)
        } else {
            cloud_type(coverage(s.cloud_shadow))
        };
        // (with weather fronts, the low shell is the one of a mixed sky:
        // the fronts' clouds go from nimbostratus to heaps within it)
        let shell = layer_km(kind + (0.7 - kind) * c.layers.fronts.clamp(0.0, 1.0));
        let tile = tile_km(s.cloud_scale);
        let light = Lighting::new(s, f.sky_zenith);
        let cam = f.camera_pos;
        Some(Params {
            vp,
            inv_vp,
            light: s.light_norm,
            sun_col: light.sun,
            amb_col: light.ambient,
            haze: f.fog_color,
            // Thinner air, less haze (common.wgsl `air_mean`)
            haze_km: HAZE_KM
                / air_mean_km(
                    f.curvature.filter(|_| f.thin_air && c.pinned),
                    (cam.z - f.water_height) / 1000.0,
                    shell.0,
                ),
            camera_km: [(origin_m[0] + cam.x as f64) / 1000.0, (origin_m[1] + cam.y as f64) / 1000.0],
            // The map's y runs north and the density's y runs south, as v
            // does on the flat layer (`fs_cloud_weather`): its scroll
            // moves the clouds north for a positive Y, as in the Second Life
            // viewer (#6068). The wind's drift moves it too, the other way to the
            // clouds.
            pattern_km: [
                s.cloud_pos_density1.x as f64 * tile as f64 - c.wind_km[0],
                -(s.cloud_pos_density1.y as f64) * tile as f64 - c.wind_km[1],
            ],
            layer: shell,
            kind,
            over_geometry: c.pinned && ((cam.z - f.water_height) / 1000.0) > shell.0 * 0.5,
            pinned: c.pinned,
            near_m: f.near,
            forward: f.view.inverse().transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z),
            wind_km_s: c.wind_m_s.map(|v| v / 1000.0),
            time_s: c.time_s,
            layers: c.layers,
            aloft_km: {
                // the wind aloft is faster, but the mid layer and the
                // cirrus are drawn three to four times lower than they fly
                // (2.2 and 2.9 km for some 4 and 9 km): their drift across
                // the sky as it looks from below, the mid layer's as the
                // low clouds', the cirrus's 0.8 of it (beyond them: the low
                // drift is in the pattern)
                let w = |f: f64, i: usize| (-c.wind_km[i] * (f - 1.0)).rem_euclid(WRAP_KM) as f32;
                [w(1.0, 0), w(1.0, 1), w(0.8, 0), w(0.8, 1)]
            },
            planet_km: f.curvature.map_or(EARTH_KM, planet_km),
            sea_below_km: ((cam.z - f.water_height) / 1000.0).max(0.0),
            curved: f.curvature.is_some(),
            tile_km: tile,
            extinction: extinction(s.cloud_pos_density1.z) * if own { c.layers.thickness.clamp(0.2, 3.0) } else { 1.0 },
            low: {
                let trimmed = if c.layers.trimmed { 1.0 } else { 0.0 };
                if own {
                    [1.0, c.layers.cover.clamp(0.0, 1.0) - coverage(s.cloud_shadow), 1.0 - kind, trimmed]
                } else {
                    [0.0, 0.0, 1.0, trimmed]
                }
            },
            ground: c.ground.clone(),
            weather_key: weather_key(
                s.cloud_shadow,
                s.cloud_pos_density1.z,
                s.cloud_pos_density2.z,
                s.cloud_texture,
                c.texture_size,
                c.texture_revision,
            ),
        })
    }

    /// The offset of the pattern against the layer (km), wrapped in the
    /// period the noises repeat with ([`PERIOD_KM`]).
    pub fn offset_km(&self) -> [f32; 2] {
        [0, 1].map(|i| (self.camera_km[i] + self.pattern_km[i]).rem_euclid(WRAP_KM) as f32)
    }
}

/// `AURORA_CLOUDS_DEBUG=weather`: the weather map's coverage instead of the
/// clouds; `slice`: vertical slices of the density, for measuring the aspect
/// of the heaps; `ground`: the ground map (`CloudGround`) under
/// the ray's entry into the layer, red the land, blue the sea, green its
/// height (0: the clouds).
fn debug_view() -> u32 {
    static VIEW: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *VIEW.get_or_init(|| match std::env::var("AURORA_CLOUDS_DEBUG").as_deref().map(str::trim) {
        Ok("weather") => 1,
        Ok("slice") => 2,
        Ok("ground") => 3,
        _ => 0,
    })
}

/// Distance at which a cloud melts into the haze (km).
const HAZE_KM: f32 = 40.0;

/// The weather map's coverage at a point (`fs_cloud_weather`, env.wgsl): the
/// cloud texture's value `n1` and its detail tap `detail`, the sky's
/// `cloud_pos_density2.z` (`detail_weight`) and `cloud_shadow`. Legacy
/// Viewer terms (`alpha1` of cloudsF.glsl: `density = 2 (cloud_shadow -
/// 0.25)` shifts the noise the cover is cut from), cut with a soft ramp so
/// that the 3D shape, not the map, draws the cloud's edge.
#[cfg(test)]
fn weather_coverage(n1: f32, detail: f32, detail_weight: f32, cloud_shadow: f32) -> f32 {
    let smooth = |lo: f32, hi: f32, x: f32| {
        let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let density = 2.0 * (cloud_shadow - 0.25);
    let fine = (n1 - 0.5) + (detail - 0.5) * detail_weight * 0.35;
    let wc0 = smooth(-0.05, 0.45, fine + density);
    let gc = smooth(0.0, 1.0, ((cloud_shadow - 0.1) / 0.56).clamp(0.0, 1.0));
    let wc1 = 0.55 + 0.45 * smooth(-0.25, 0.25, fine);
    let sheet = ((gc - 0.5) * 2.0).clamp(0.0, 1.0);
    let compressed = wc0.min(HEAP_KNEE) + (wc0 - HEAP_KNEE).max(0.0) * HEAP_SLOPE;
    let heaps = compressed + (wc0 - compressed) * sheet;
    heaps + (wc1 - heaps) * sheet
}

/// Where the heaps' cover starts to rise slowly, and how slowly, before the
/// sheet takes over (env.wgsl `HEAP_KNEE`, `HEAP_SLOPE`): broken cumulus keeps
/// its gaps. The cover tops out at `HEAP_KNEE + (1 - HEAP_KNEE) * HEAP_SLOPE`.
#[cfg(test)]
const HEAP_KNEE: f32 = 0.4;
#[cfg(test)]
const HEAP_SLOPE: f32 = 0.2;

/// The cover class of a sky's `cloud_shadow`, which gives the cloud type: the
/// mean cover of the weather map over the demo's stand-in cloud texture
/// (tileable value noise, mean 0.46, spread 0.21; the real texture is a grid
/// asset) is [`weather_coverage`] averaged, 0.01, 0.06, 0.14, 0.29, 0.58,
/// 0.72, 0.75 for 0.1, 0.2, 0.27, 0.36, 0.44, 0.5, 0.6 (the heaps' cap keeps
/// it under this ladder until the sheet takes over); this smoothstep is the
/// ladder.
pub fn coverage(cloud_shadow: f32) -> f32 {
    let t = ((cloud_shadow - 0.1) / 0.56).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The type of the clouds of a sky with this `cloud_shadow`.
pub fn type_of_shadow(cloud_shadow: f32) -> f32 {
    cloud_type(coverage(cloud_shadow))
}

/// The type of the clouds from the cover: 0 stratus (a grey sheet), 0.5
/// stratocumulus, 1 cumulus, with no step in between.
pub fn cloud_type(coverage: f32) -> f32 {
    let t = ((0.86 - coverage) / (0.86 - 0.38)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Bottom and top of the layer above the camera for a type (km, real
/// meteorological heights, WMO cloud atlas): stratus 0.4–0.9, stratocumulus
/// 0.6–1.25, fair-weather cumulus 1.2–2.0 (a heap is wider than tall; the
/// towers of congestus and cumulonimbus, to 6 and 12 km, come with their
/// own type later).
pub fn layer_km(kind: f32) -> (f32, f32) {
    let pick = |lo: f32, mid: f32, hi: f32| {
        if kind < 0.5 {
            lo + (mid - lo) * kind * 2.0
        } else {
            mid + (hi - mid) * (kind - 0.5) * 2.0
        }
    };
    (pick(0.4, 0.6, 1.2), pick(0.9, 1.25, 2.0))
}

/// Side of the weather tile (km): the Legacy tile (12.6 km at the default
/// scale 0.42, a quarter of the dome) taken wider for the layer's height,
/// scaled by `cloud_scale` within [0.5, 2] and rounded so that
/// [`PERIOD_KM`] holds a whole number of tiles.
pub fn tile_km(cloud_scale: f32) -> f32 {
    let wanted = PERIOD_KM / 8.0 * (cloud_scale / 0.42).clamp(0.5, 2.0) as f64;
    let n = (PERIOD_KM / wanted).round().max(1.0);
    (PERIOD_KM / n) as f32
}

/// Below this the Legacy layer is taken as off (a cloud scale or a density).
const LAYER_MIN: f32 = 0.001;

/// Whether the Legacy layer draws anything: a cloud scale of at least
/// [`LAYER_MIN`], a cloud texture and a density above [`LAYER_MIN`].
fn layer_drawn(cloud_scale: f32, cloud_texture: u32, density: f32) -> bool {
    cloud_scale >= LAYER_MIN && cloud_texture != 0 && density > LAYER_MIN
}

/// CPU mirror of the step count of `march` in shaders/clouds.wgsl (kept in
/// sync by `the_step_count_matches_the_shader`).
#[cfg(test)]
fn march_steps(steps: u32, len_km: f32) -> u32 {
    steps.max(((len_km / 0.3).ceil() as u32).min(96))
}

/// Extinction scale from the Legacy density (`cloud_pos_density1.z`, 1 by
/// default): thicker clouds, more opaque, fading out to nothing at 0 (the
/// layer is not drawn at all below 0.001, see [`Params::new`]).
pub fn extinction(density: f32) -> f32 {
    density.clamp(0.0, 1.5)
}

/// The light on a cloud, linear and scaled like the sky.
pub struct Lighting {
    pub sun: Vec3,
    pub ambient: Vec3,
}

fn srgb_to_linear(c: Vec3) -> Vec3 {
    let f = |x: f32| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
    Vec3::new(f(c.x), f(c.y), f(c.z))
}

impl Lighting {
    /// The Legacy layer's terms (`sky_clouds`, common.wgsl): the sun light
    /// attenuated along its path through the atmosphere (low sun, red
    /// light), tinted by the cloud colour; the ambient (cloud shadow lifts
    /// it) tinted the same; both in the sky's sRGB-like space, made linear
    /// and scaled as the sky is.
    pub fn new(s: &crate::types::SkyParams, zenith: Vec3) -> Lighting {
        let off_axis = 1.0 / (s.light_norm.z * 2.0).max(1e-6);
        let light_atten = (s.blue_density + Vec3::splat(s.haze_density * 0.25)) * s.density_multiplier * s.max_y;
        let atten = (-light_atten * off_axis).to_array().map(f32::exp);
        // The haze between the camera and the layer, at a typical view of 40
        // degrees (the Legacy layer takes its own per pixel): it dims the lit
        // cloud (`combined_haze`) and adds the sky's colour below it
        // (`additiveColorBelowCloud`), which is what tints a Legacy cloud
        // blue (cloudsF.glsl).
        let sin_view = 0.64_f32;
        let combined = s.blue_density.abs() + Vec3::splat(s.haze_density.abs());
        let blue_w = s.blue_density / combined.max(Vec3::splat(1e-6));
        let haze_w = s.haze_density / combined.max(Vec3::splat(1e-6));
        let dist = s.max_y / sin_view * s.density_multiplier;
        let ch = Vec3::from((-combined * dist).to_array().map(f32::exp)).powf(0.5);
        let tmp_amb = s.ambient + (Vec3::ONE - s.ambient).max(Vec3::ZERO) * s.cloud_shadow * 0.5;
        let view_axis = 1.0 / (sin_view + s.light_norm.z).max(1e-6);
        let sun_below = s.sunlight * Vec3::from((-light_atten * view_axis).to_array().map(f32::exp)) * (1.0 - s.cloud_shadow);
        let glow = if s.sun_moon_glow_factor < 1.0 {
            0.0
        } else {
            s.glow.x.max(0.0).powf(s.glow.z) * s.sun_moon_glow_factor + 0.25
        };
        let below = s.blue_horizon * blue_w * (sun_below + tmp_amb) + s.haze_horizon * haze_w * (sun_below * glow + tmp_amb);
        let sun = (s.sunlight * Vec3::from(atten)).min(Vec3::ONE) * s.cloud_color * ch;
        let ambient = tmp_amb * s.cloud_color * ch + below * (Vec3::ONE - ch);
        // the Legacy layer also takes the light the sky scatters below it
        // (`add_below_cloud`): the sky's own colour, the hemisphere light of
        // the frame (`zenith`, linear), takes its place, tinted by the cloud
        let albedo = (s.cloud_color * 2.0).min(Vec3::ONE);
        Lighting {
            sun: srgb_to_linear((sun * 2.0).min(Vec3::splat(2.0))) * s.hdr_scale,
            ambient: srgb_to_linear((ambient * 2.0).min(Vec3::splat(2.0))) * s.hdr_scale + zenith * albedo,
        }
    }
}

/// The base noise is made in slices of [`SLICE`] layers, the small noises on
/// the first frame: what a frame since the setting was turned on makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoiseStep {
    /// The detail and curl noises are made this frame.
    pub small: bool,
    /// First layer of the base noise's slice, if one is made.
    pub base_z: Option<u32>,
}

pub fn noise_step(frame: u32) -> NoiseStep {
    NoiseStep {
        small: frame == 0,
        base_z: (frame < NOISE_FRAMES).then_some(frame * SLICE),
    }
}

/// Hash of what the weather map is made of: the Legacy cloud parameters it
/// reads and the cloud texture (its slot, its size, which grows while it
/// loads, and its revision: a reload of the same size). The map is drawn
/// again only when it changes.
pub fn weather_key(
    cloud_shadow: f32,
    density1: f32,
    density2: f32,
    texture_slot: u32,
    texture_size: (u32, u32),
    texture_revision: u64,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for v in [
        cloud_shadow.to_bits(),
        density1.to_bits(),
        density2.to_bits(),
        texture_slot,
        texture_size.0,
        texture_size.1,
        texture_revision as u32,
        (texture_revision >> 32) as u32,
    ] {
        h = (h ^ v as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

/// Textures that depend on the size of the image.
struct Sized {
    size: (u32, u32),
    trace: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// The half resolution image, one being written while the other is read.
    history: [wgpu::TextureView; 2],
    /// The image at full resolution, upsampled by depth, when
    /// the clouds are drawn over the scene (clouds.wgsl `upsample`); made
    /// only while they lie at fixed heights (`Params::pinned`), the only
    /// way they get there: 66 MB at 4K.
    full: Option<wgpu::TextureView>,
}

struct Pipelines {
    gen_base: wgpu::ComputePipeline,
    gen_detail: wgpu::ComputePipeline,
    gen_curl: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    trace_still: wgpu::ComputePipeline,
    recon: wgpu::ComputePipeline,
    shadow: wgpu::ComputePipeline,
    upsample: wgpu::ComputePipeline,
}

pub(crate) struct Clouds {
    module: wgpu::ShaderModule,
    pipelines: Pipelines,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    base: wgpu::TextureView,
    detail: wgpu::TextureView,
    curl: wgpu::TextureView,
    weather: wgpu::TextureView,
    weather_key: Option<u64>,
    /// The sunlight the clouds leave on the ground around the
    /// camera (clouds.wgsl `gen_shadow`, common.wgsl `cloud_sun`).
    shadow: wgpu::TextureView,
    /// The ground the clouds form over (`CloudGround`), and the
    /// revision of it last written.
    ground_tex: wgpu::Texture,
    ground: wgpu::TextureView,
    ground_rev: Option<u64>,
    /// Frames of noise generation made; [`NOISE_FRAMES`] when complete.
    noise_frames: u32,
    /// The thread reading the shipped noise file, until it answers.
    loading: Option<std::sync::mpsc::Receiver<Result<crate::clouds_noise::Noise, String>>>,
    sized: Option<Sized>,
    /// The full resolution image of a still, kept for the frames of the
    /// same photo and dropped by the first live frame after it.
    still: Option<((u32, u32), wgpu::TextureView)>,
    /// The history written last (index into `Sized::history`), if valid.
    latest: Option<usize>,
    prev_vp: Mat4,
    prev_camera_km: [f64; 2],
    prev_height_km: f32,
    drawn_over_geometry: bool,
    frame: u32,
    layout: wgpu::BindGroupLayout,
    composite: Vec<((u32, Option<wgpu::TextureFormat>, bool), wgpu::RenderPipeline)>,
    composite_group: Option<wgpu::BindGroup>,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 3],
    dimension: wgpu::TextureDimension,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: size[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format,
        usage,
        view_formats: &[],
    })
}

impl Clouds {
    pub fn new(device: &wgpu::Device) -> Clouds {
        use wgpu::TextureDimension::{D2, D3};
        use wgpu::TextureFormat::Rgba8Unorm;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds"),
            // (AURORA_DEMO_WATER_SHADERS=1 reads it from the source folder
            // in the demo: tune without a build)
            source: wgpu::ShaderSource::Wgsl(crate::water_shader_source(&["clouds.wgsl"], include_str!("shaders/clouds.wgsl"))),
        });
        let compute = |entry: &'static str| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let pipelines = Pipelines {
            gen_base: compute("gen_base"),
            gen_detail: compute("gen_detail"),
            gen_curl: compute("gen_curl"),
            trace: compute("trace"),
            trace_still: compute("trace_still"),
            recon: compute("recon"),
            shadow: compute("gen_shadow"),
            upsample: compute("upsample"),
        };
        let noise = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let base = texture(device, "cloud base noise", [BASE_SIZE; 3], D3, Rgba8Unorm, noise);
        let detail = texture(device, "cloud detail noise", [DETAIL_SIZE; 3], D3, Rgba8Unorm, noise);
        let curl = texture(device, "cloud curl noise", [CURL_SIZE, CURL_SIZE, 1], D2, Rgba8Unorm, noise);
        let weather_tex = texture(
            device,
            "cloud weather map",
            [WEATHER_SIZE, WEATHER_SIZE, 1],
            D2,
            Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let shadow_tex = texture(
            device,
            "cloud shadow",
            [SHADOW_PX, SHADOW_PX, 1],
            D2,
            Rgba8Unorm,
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let ground_tex = texture(
            device,
            "cloud ground",
            [GROUND_PX, GROUND_PX, 1],
            D2,
            Rgba8Unorm,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clouds"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clouds"),
            size: std::mem::size_of::<CloudU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // the composite's group: the uniform and the image (read texel by
        // texel: clouds.wgsl `read_samples`)
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds composite"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        Clouds {
            module,
            pipelines,
            uniform,
            sampler,
            base: view(&base),
            detail: view(&detail),
            curl: view(&curl),
            weather: view(&weather_tex),
            weather_key: None,
            shadow: view(&shadow_tex),
            ground: view(&ground_tex),
            ground_tex,
            ground_rev: None,
            noise_frames: 0,
            loading: None,
            sized: None,
            still: None,
            latest: None,
            prev_vp: Mat4::IDENTITY,
            prev_camera_km: [0.0; 2],
            prev_height_km: 0.0,
            drawn_over_geometry: false,
            frame: 0,
            layout,
            composite: Vec::new(),
            composite_group: None,
        }
    }

    /// The clouds' shadow map (common.wgsl `cloud_sun`).
    pub fn shadow_view(&self) -> &wgpu::TextureView {
        &self.shadow
    }

    /// Starts reading the shipped noise file, once the textures it goes
    /// into are made (a refused `new` starts no thread).
    pub fn start_noise_read(&mut self) {
        if self.loading.is_none() && self.noise_frames == 0 {
            self.loading = Some(Self::read_noise());
        }
    }

    /// The targets for `size` (a still's, or the live ones) are made
    /// (`ensure_targets` would make nothing).
    /// `full`: with the full resolution image of the clouds over the scene
    /// (`Params::pinned`).
    pub fn has_targets(&self, size: (u32, u32), still: bool, full: bool) -> bool {
        let size = (size.0.max(2), size.1.max(2));
        if still {
            self.still.as_ref().is_some_and(|(s, _)| *s == size)
        } else {
            self.sized.as_ref().is_some_and(|s| s.size == size && (!full || s.full.is_some()))
        }
    }

    /// Drops the full resolution image while the clouds cannot be drawn
    /// over the scene (`full` false: not at fixed heights).
    pub fn keep_full(&mut self, full: bool) {
        if !full && let Some(s) = self.sized.as_mut() {
            s.full = None;
        }
    }

    /// Makes the targets for `size`, if not made (the renderer calls it
    /// inside an error scope: renderer.rs `cloud_targets`). A still keeps
    /// its own image: the live history, its size and its camera stay as the
    /// last live frame left them, so that the first live frame after the
    /// photo does not flash.
    pub fn ensure_targets(&mut self, device: &wgpu::Device, size: (u32, u32), still: bool, full: bool) {
        let size = (size.0.max(2), size.1.max(2));
        if self.has_targets(size, still, full) {
            return;
        }
        if still {
            use wgpu::TextureFormat::Rgba16Float;
            let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
            let view = texture(
                device,
                "cloud still",
                [size.0, size.1, 1],
                wgpu::TextureDimension::D2,
                Rgba16Float,
                usage,
            )
            .create_view(&Default::default());
            self.still = Some((size, view));
        } else {
            match self.sized.as_mut().filter(|s| s.size == size) {
                // (only the full resolution image is missing)
                Some(s) => s.full = Some(Self::make_full(device, size)),
                None => {
                    self.sized = Some(Self::make_sized(device, size, full));
                    self.latest = None;
                }
            }
        }
    }

    /// Drops the size-bound targets (they were refused, or half made).
    pub fn release_targets(&mut self) {
        self.sized = None;
        self.still = None;
        self.latest = None;
        self.composite_group = None;
    }

    /// The noise is complete: the clouds can be drawn this frame.
    pub fn ready(&self) -> bool {
        self.noise_frames >= NOISE_FRAMES
    }

    /// Reads the noise file off the frame thread.
    fn read_noise() -> std::sync::mpsc::Receiver<Result<crate::clouds_noise::Noise, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("cloud-noise".into()).spawn({
            let tx = tx.clone();
            move || {
                let start = std::time::Instant::now();
                let noise = crate::clouds_noise::load();
                if noise.is_ok() {
                    log::info!("cloud noise: file read and unpacked in {} ms", start.elapsed().as_millis());
                }
                let _ = tx.send(noise);
            }
        });
        if let Err(e) = spawned {
            let _ = tx.send(Err(format!("cloud noise: no thread: {e}")));
        }
        rx
    }

    /// Takes the noise file's textures if the thread is done: uploaded, they
    /// replace the 16 frames of generation; unreadable, the generation
    /// starts (logged). Returns true while the thread is still reading.
    fn poll_noise(&mut self, queue: &wgpu::Queue) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.loading else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return true,
            Ok(Ok(noise)) => {
                let write = |view: &wgpu::TextureView, bytes: &[u8], size: [u32; 3]| {
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: view.texture(),
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        bytes,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(size[0] * 4),
                            rows_per_image: Some(size[1]),
                        },
                        wgpu::Extent3d {
                            width: size[0],
                            height: size[1],
                            depth_or_array_layers: size[2],
                        },
                    );
                };
                write(&self.base, &noise.base, [BASE_SIZE; 3]);
                write(&self.detail, &noise.detail, [DETAIL_SIZE; 3]);
                write(&self.curl, &noise.curl, [CURL_SIZE, CURL_SIZE, 1]);
                self.noise_frames = NOISE_FRAMES;
            }
            Ok(Err(e)) => log::warn!("{e}; the cloud noise is generated on the GPU instead"),
            Err(TryRecvError::Disconnected) => log::warn!("cloud noise: the reader stopped; generating on the GPU instead"),
        }
        self.loading = None;
        false
    }

    /// The weather map must be drawn again for `key` (the first time, or the
    /// parameters changed).
    pub fn weather_stale(&self, key: u64) -> bool {
        self.weather_key != Some(key)
    }

    pub fn weather_drawn(&mut self, key: u64) {
        self.weather_key = Some(key);
    }

    pub fn weather_target(&self) -> &wgpu::TextureView {
        &self.weather
    }

    /// Records the noise slice, the trace and the reconstruction. `depth` is
    /// the single sample depth of the prepass (the sky is what it left at 0);
    /// `size` the image's, in pixels.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        p: &Params,
        depth: &wgpu::TextureView,
        size: (u32, u32),
        still: Option<StillSpec>,
    ) {
        let size = (size.0.max(2), size.1.max(2));
        // (the targets are made, checked, before: `ensure_targets`. A live
        // frame drops the still of the photo before it)
        self.composite_group = None;
        if still.is_none() {
            self.still = None;
        }
        let reading = self.poll_noise(queue);
        // (while the file is read, nothing is generated: it is usually done
        // within a frame or two, and the generation is the fallback)
        let step = if reading {
            NoiseStep {
                small: false,
                base_z: None,
            }
        } else {
            noise_step(self.noise_frames)
        };
        let [ox, oy] = p.offset_km();
        let moved = [0, 1].map(|i| (p.camera_km[i] - self.prev_camera_km[i]) as f32);
        let (hw, hh) = (size.0 / 2, size.1 / 2);
        let reproject = self.latest.is_some() && still.is_none();
        let u = CloudU {
            inv_vp: p.inv_vp.to_cols_array_2d(),
            prev_vp: self.prev_vp.to_cols_array_2d(),
            sun: p.light.extend(0.0).to_array(),
            sun_col: p.sun_col.extend(0.0).to_array(),
            amb_col: p.amb_col.extend(0.0).to_array(),
            haze: p.haze.extend(p.haze_km).to_array(),
            cam: [ox, oy, p.forward.x, p.forward.y],
            delta: [
                moved[0],
                moved[1],
                if p.pinned { p.sea_below_km - self.prev_height_km } else { 0.0 },
                1.0,
            ],
            drift: [0.0, 0.0, p.tile_km, p.extinction],
            layer: [p.layer.0, p.layer.1, p.kind, debug_view() as f32],
            sizes: [size.0, size.1, hw, hh],
            misc: match still {
                Some(_) => [0, STILL_STEPS, STILL_LIGHT_STEPS, 0],
                None => [self.frame, STEPS, LIGHT_STEPS, u32::from(reproject)],
            },
            // (the noise slice, then a still's origin and sub-samples)
            gen_z: match still {
                Some(s) => [step.base_z.unwrap_or(0), s.origin.0, s.origin.1, STILL_SAMPLES],
                None => [step.base_z.unwrap_or(0), 0, 0, 0],
            },
            planet: [p.planet_km, p.sea_below_km, f32::from(u8::from(p.curved)), 0.0],
            scene: [
                p.near_m,
                f32::from(u8::from(p.over_geometry)),
                if p.pinned { p.sea_below_km } else { 0.0 },
                p.forward.z,
            ],
            wind: [p.wind_km_s[0], p.wind_km_s[1], p.time_s, LEAN_S_PER_KM],
            layers: [p.layers.variety, p.layers.towers, p.layers.mid, p.layers.high],
            // (w: the cirrus streaks' heading, a fixed one: the upper wind is
            // steady, and turned with the gusts they swung)
            seed: [
                p.layers.seed_km[0],
                p.layers.seed_km[1],
                low_shell_top(p.layer, p.layers.towers.max(p.layers.fronts)),
                (p.layers.seed_km[0] * 0.0599).rem_euclid(std::f32::consts::TAU),
            ],
            aloft: p.aloft_km,
            low: p.low,
            front: front_uniform(&p.layers, [ox, oy], p.time_s),
            // (its centre against the camera, km, z-up horizontal)
            ground: match p.ground.as_deref().filter(|g| g.px == GROUND_PX) {
                Some(g) => [
                    (g.centre_m[0] / 1000.0 - p.camera_km[0]) as f32,
                    (g.centre_m[1] / 1000.0 - p.camera_km[1]) as f32,
                    g.km,
                    1.0,
                ],
                None => [0.0; 4],
            },
        };
        if let Some(g) = p
            .ground
            .as_deref()
            .filter(|g| g.px == GROUND_PX && self.ground_rev != Some(g.revision))
            && g.texels.len() == (GROUND_PX * GROUND_PX * 4) as usize
        {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &g.texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(GROUND_PX * 4),
                    rows_per_image: Some(GROUND_PX),
                },
                wgpu::Extent3d {
                    width: GROUND_PX,
                    height: GROUND_PX,
                    depth_or_array_layers: 1,
                },
            );
            self.ground_rev = Some(g.revision);
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
        let group = |pipeline: &wgpu::ComputePipeline, label: &str, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &pipeline.get_bind_group_layout(0),
                entries,
            })
        };
        let tv = wgpu::BindingResource::TextureView;
        let mut pass = |label: &'static str, pipeline: &wgpu::ComputePipeline, bind: wgpu::BindGroup, groups: [u32; 3]| {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
        };
        if step.small {
            pass(
                "cloud detail noise",
                &self.pipelines.gen_detail,
                group(&self.pipelines.gen_detail, "detail", &[entry(2, tv(&self.detail))]),
                [DETAIL_SIZE / 4; 3],
            );
            pass(
                "cloud curl noise",
                &self.pipelines.gen_curl,
                group(&self.pipelines.gen_curl, "curl", &[entry(3, tv(&self.curl))]),
                [CURL_SIZE / 8, CURL_SIZE / 8, 1],
            );
        }
        if step.base_z.is_some() {
            pass(
                "cloud base noise",
                &self.pipelines.gen_base,
                group(
                    &self.pipelines.gen_base,
                    "base",
                    &[entry(0, self.uniform.as_entire_binding()), entry(1, tv(&self.base))],
                ),
                [BASE_SIZE / 4, BASE_SIZE / 4, SLICE / 4],
            );
        }
        // (the clouds are drawn from the frame after the last slice: the
        // sky shader keeps the Legacy layer until then)
        let shown = self.ready();
        if !reading {
            self.noise_frames = (self.noise_frames + 1).min(NOISE_FRAMES);
        }
        if still.is_none() {
            self.frame += 1;
        }
        if !shown {
            return;
        }
        // (a still's own: it is composited after the water as the live view
        // would be, its trace stopping at the depth)
        self.drawn_over_geometry = p.over_geometry;
        // The clouds' shadow on the ground, for the scene passes of this
        // frame
        pass(
            "cloud shadow",
            &self.pipelines.shadow,
            group(
                &self.pipelines.shadow,
                "cloud shadow",
                &[
                    entry(0, self.uniform.as_entire_binding()),
                    entry(5, tv(&self.base)),
                    entry(6, tv(&self.detail)),
                    entry(7, tv(&self.curl)),
                    entry(8, tv(&self.weather)),
                    entry(9, wgpu::BindingResource::Sampler(&self.sampler)),
                    entry(20, tv(&self.shadow)),
                    entry(21, tv(&self.ground)),
                ],
            ),
            [SHADOW_PX / 8, SHADOW_PX / 8, 1],
        );
        if still.is_some() {
            let Some((_, target)) = self.still.as_ref().filter(|(s, _)| *s == size) else {
                return;
            };
            pass(
                "cloud still",
                &self.pipelines.trace_still,
                group(
                    &self.pipelines.trace_still,
                    "trace still",
                    &[
                        entry(0, self.uniform.as_entire_binding()),
                        entry(5, tv(&self.base)),
                        entry(6, tv(&self.detail)),
                        entry(7, tv(&self.curl)),
                        entry(8, tv(&self.weather)),
                        entry(9, wgpu::BindingResource::Sampler(&self.sampler)),
                        entry(16, tv(target)),
                        entry(19, tv(depth)),
                        entry(21, tv(&self.ground)),
                    ],
                ),
                [size.0.div_ceil(8), size.1.div_ceil(8), 1],
            );
            self.composite_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds composite"),
                layout: &self.layout,
                entries: &[entry(0, self.uniform.as_entire_binding()), entry(15, tv(target))],
            }));
            return;
        }
        let Some(sized) = self.sized.as_ref().filter(|s| s.size == size) else {
            return;
        };
        let write = self.latest.map_or(0, |i| 1 - i);
        let read = self.latest.unwrap_or(1 - write);
        let ts = (hw.div_ceil(2), hh.div_ceil(2));
        pass(
            "cloud trace",
            &self.pipelines.trace,
            group(
                &self.pipelines.trace,
                "trace",
                &[
                    entry(0, self.uniform.as_entire_binding()),
                    entry(5, tv(&self.base)),
                    entry(6, tv(&self.detail)),
                    entry(7, tv(&self.curl)),
                    entry(8, tv(&self.weather)),
                    entry(9, wgpu::BindingResource::Sampler(&self.sampler)),
                    entry(10, tv(&sized.trace)),
                    entry(11, tv(&sized.depth)),
                    entry(19, tv(depth)),
                    entry(21, tv(&self.ground)),
                ],
            ),
            [ts.0.div_ceil(8), ts.1.div_ceil(8), 1],
        );
        pass(
            "cloud reconstruction",
            &self.pipelines.recon,
            group(
                &self.pipelines.recon,
                "recon",
                &[
                    entry(0, self.uniform.as_entire_binding()),
                    entry(13, tv(&sized.trace)),
                    entry(14, tv(&sized.depth)),
                    entry(15, tv(&sized.history[read])),
                    entry(16, tv(&sized.history[write])),
                    entry(19, tv(depth)),
                ],
            ),
            [hw.div_ceil(8), hh.div_ceil(8), 1],
        );
        // Over the scene, upsampled by depth at full resolution
        // (the composite reads it texel by texel, as the half resolution one)
        let full = sized.full.as_ref().filter(|_| p.over_geometry);
        if let Some(full) = full {
            pass(
                "cloud upsampling",
                &self.pipelines.upsample,
                group(
                    &self.pipelines.upsample,
                    "upsample",
                    &[
                        entry(0, self.uniform.as_entire_binding()),
                        entry(15, tv(&sized.history[write])),
                        entry(19, tv(depth)),
                        entry(22, tv(full)),
                    ],
                ),
                [size.0.div_ceil(8), size.1.div_ceil(8), 1],
            );
        }
        let image = full.unwrap_or(&sized.history[write]);
        self.composite_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds composite"),
            layout: &self.layout,
            entries: &[entry(0, self.uniform.as_entire_binding()), entry(15, tv(image))],
        }));
        self.latest = Some(write);
        self.prev_vp = p.vp;
        self.prev_camera_km = p.camera_km;
        self.prev_height_km = p.sea_below_km;
    }

    /// Whether this frame's clouds are drawn after the water
    /// (scene pass B) rather than over the sky in scene pass A.
    pub fn over_geometry(&self) -> bool {
        self.drawn_over_geometry
    }

    fn make_full(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
        let both = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        texture(
            device,
            "cloud full",
            [size.0, size.1, 1],
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba16Float,
            both,
        )
        .create_view(&Default::default())
    }

    fn make_sized(device: &wgpu::Device, size: (u32, u32), full: bool) -> Sized {
        use wgpu::TextureDimension::D2;
        use wgpu::TextureFormat::Rgba16Float;
        let (hw, hh) = (size.0 / 2, size.1 / 2);
        let ts = (hw.div_ceil(2), hh.div_ceil(2));
        let both = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = |label: &str, w: u32, h: u32| texture(device, label, [w, h, 1], D2, Rgba16Float, both).create_view(&Default::default());
        Sized {
            size,
            trace: view("cloud trace", ts.0, ts.1),
            depth: view("cloud trace depth", ts.0, ts.1),
            history: [view("cloud history 0", hw, hh), view("cloud history 1", hw, hh)],
            full: full.then(|| Self::make_full(device, size)),
        }
    }

    /// Makes the composite pipeline for the scene pass's sample count,
    /// G-buffer (`gbuf`: its format) and base colour (Ray Reconstruction's),
    /// if not made yet: before the pass begins.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        samples: u32,
        gbuf: Option<wgpu::TextureFormat>,
        albedo: bool,
        color: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) {
        if self.composite.iter().any(|(k, _)| *k == (samples, gbuf, albedo)) {
            return;
        }
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clouds composite"),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        // dst * T + L, the colour channels only: the scene's alpha holds the
        // glow amount
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::SrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let mut targets = vec![Some(wgpu::ColorTargetState {
            format: color,
            blend: Some(blend),
            write_mask: wgpu::ColorWrites::COLOR,
        })];
        if let Some(format) = gbuf {
            targets.push(Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            }));
            if albedo {
                targets.push(Some(wgpu::ColorTargetState {
                    format: crate::renderer::ALBEDO_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                }));
            }
        }
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("clouds composite"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs_clouds"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(if gbuf.is_some() { "fs_clouds_g" } else { "fs_clouds" }),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        self.composite.push(((samples, gbuf, albedo), pipeline));
    }

    /// Draws the clouds over the sky in scene pass A, if [`Self::encode`]
    /// made them this frame. `prepare` has been called for these `samples`.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, samples: u32, gbuf: Option<wgpu::TextureFormat>, albedo: bool) {
        let key = (samples, gbuf, albedo);
        let (Some(group), Some((_, pipeline))) = (&self.composite_group, self.composite.iter().find(|(k, _)| *k == key)) else {
            return;
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The clouds were not recorded this frame: nothing to draw. A still
    /// leaves the live history alone.
    pub fn skipped(&mut self, still: bool) {
        self.composite_group = None;
        drop_live(still, &mut self.latest, &mut self.still);
    }
}

/// What a skipped frame forgets: a live one drops the history and the
/// still image of the last photo; a still (a photo's frame) leaves both.
fn drop_live<T>(still: bool, latest: &mut Option<usize>, kept_still: &mut Option<T>) {
    if !still {
        *latest = None;
        *kept_still = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value of `const <name>: f32 = <value>;` in a shader source.
    fn wgsl_const(src: &str, name: &str) -> f32 {
        let head = format!("const {name}: f32 = ");
        let line = src
            .lines()
            .find_map(|l| l.trim().strip_prefix(head.as_str()))
            .unwrap_or_else(|| panic!("{name} not found"));
        line.trim_end_matches(';').trim().parse().unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    #[test]
    fn the_shaders_constants_match_the_cpu_ones() {
        let clouds = include_str!("shaders/clouds.wgsl");
        let common = include_str!("shaders/common.wgsl");
        assert_eq!(wgsl_const(clouds, "TOWER_TOP"), TOWER_TOP_KM);
        assert_eq!(wgsl_const(clouds, "HEAP_MAX"), HEAP_MAX_KM);
        // the shadow map is made over as many km as the scene reads it over
        assert_eq!(wgsl_const(clouds, "CLOUD_SHADOW_KM") * 1000.0, wgsl_const(common, "CLOUD_SHADOW_M"));
    }

    #[test]
    fn the_low_shell_reaches_the_towers_or_the_tallest_heaps() {
        // towers: up to their tops
        assert_eq!(low_shell_top((1.2, 2.0), 0.5), TOWER_TOP_KM);
        // heaps: twice the layer's depth, under the heaps' ceiling
        assert!((low_shell_top((0.4, 0.9), 0.0) - 1.4).abs() < 1e-6);
        assert_eq!(low_shell_top((1.2, 2.0), 0.0), HEAP_MAX_KM);
        // never under the layer's own top
        assert_eq!(low_shell_top((1.2, 2.5), 0.0), 2.5);
    }

    #[test]
    fn the_fronts_move_with_the_clock_or_hold_a_demo_place() {
        let mut l = crate::types::CloudLayers::default();
        assert_eq!(front_uniform(&l, [3.0, 4.0], 1000.0), [0.0; 4], "off: nothing");
        l.fronts = 2.0;
        let u = front_uniform(&l, [3.0, 4.0], 0.0);
        assert_eq!((u[0], u[1], u[3]), (FRONT_HEADING[0], FRONT_HEADING[1], 1.0), "strength clamped");
        // the phase runs once a system and wraps at midnight with the clock
        let half = 86_400.0 / FRONTS_PER_DAY / 2.0;
        assert!((front_uniform(&l, [0.0; 2], half)[2] - 0.5).abs() < 1e-4);
        assert!(front_uniform(&l, [0.0; 2], 86_399.9)[2] > 0.99 || front_uniform(&l, [0.0; 2], 86_399.9)[2] < 0.01);
        // a demo's place: still, the camera that far ahead of a cold front
        l.front_at = Some(0.0);
        let u = front_uniform(&l, [3.0, 4.0], 0.0);
        assert!(u[3] < 0.0, "placed against the camera");
        let k = FRONT_HEADING[0].hypot(FRONT_HEADING[1]);
        let s = 3.0 * FRONT_HEADING[0] + 4.0 * FRONT_HEADING[1];
        assert!(((s / PERIOD_KM as f32).rem_euclid(1.0) - u[2]).abs() < 1e-5);
        l.front_at = Some(10.0);
        let v = front_uniform(&l, [3.0, 4.0], 5000.0);
        assert!((((s - 10.0 * k) / PERIOD_KM as f32).rem_euclid(1.0) - v[2]).abs() < 1e-5);
    }

    #[test]
    fn a_skipped_live_frame_drops_the_history_and_the_still() {
        let (mut latest, mut kept) = (Some(1), Some(()));
        drop_live(true, &mut latest, &mut kept);
        assert_eq!((latest, kept), (Some(1), Some(())), "a still leaves both");
        drop_live(false, &mut latest, &mut kept);
        assert_eq!((latest, kept), (None, None));
    }

    /// `jitter_still` of the shader.
    fn still_jitter(p: (u32, u32), s: u32, n: u32) -> f32 {
        let ign = (52.982_918 * (0.06711056 * p.0 as f32 + 0.00583715 * p.1 as f32).fract()).fract();
        (ign + s as f32 / n as f32).fract()
    }

    #[test]
    fn a_tile_starts_at_its_pixel_of_the_photo() {
        assert_eq!(still_origin([0.0, 0.0, 1.0, 1.0], (1920, 1080)), (0, 0));
        // the middle tile of a 3 x 3 grid of a 1000 x 700 photo
        let part = [334.0 / 1000.0, 233.0 / 700.0, 333.0 / 1000.0, 234.0 / 700.0];
        assert_eq!(still_origin(part, (1000, 700)), (334, 233));
    }

    #[test]
    fn the_jitter_follows_the_photo_pixel_not_the_tile() {
        // the pixel (400, 250) of a photo, seen from the tile that starts at
        // (334, 233) or from the one that starts at (300, 200)
        let a = (334 + 66, 233 + 17);
        let b = (300 + 100, 200 + 50);
        assert_eq!(a, b);
        for s in 0..STILL_SAMPLES {
            assert_eq!(still_jitter(a, s, STILL_SAMPLES), still_jitter(b, s, STILL_SAMPLES));
            assert!((0.0..1.0).contains(&still_jitter(a, s, STILL_SAMPLES)));
        }
        // the sub-samples are spread over the step grid
        let j: Vec<f32> = (0..STILL_SAMPLES).map(|s| still_jitter(a, s, STILL_SAMPLES)).collect();
        assert!(j.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn the_step_count_matches_the_shader() {
        let src = include_str!("shaders/clouds.wgsl");
        assert!(src.contains("let n = max(steps, min(u32(ceil(len / STEP_MAX_KM)), 96u));"));
        assert!(src.contains("const STEP_MAX_KM: f32 = 0.3;"));
        assert_eq!(march_steps(STILL_STEPS, 20.0), 128);
        assert_eq!(march_steps(STILL_STEPS, 28.8), 128);
        assert_eq!(march_steps(STEPS, 28.8), 96);
        assert_eq!(march_steps(STEPS, 100.0), 96);
        assert_eq!(march_steps(STEPS, 10.0), 64);
        assert_eq!(march_steps(STEPS, 1.0), 64);
    }

    #[test]
    fn the_uniform_matches_the_shader() {
        // U in shaders/clouds.wgsl: 2 mat4x4 + 8 vec4 + 3 vec4<u32> + 1 vec4
        // (+ 8 vec4: scene .. ground)
        assert_eq!(std::mem::size_of::<CloudU>(), 2 * 64 + 8 * 16 + 3 * 16 + 16 + 8 * 16);
        let src = include_str!("shaders/clouds.wgsl");
        assert!(src.contains("sizes: vec4u") && src.contains("gen: vec4u") && src.contains("planet: vec4f"));
    }

    #[test]
    fn the_weather_size_matches_the_scene_shader() {
        let env = crate::env_wgsl();
        assert!(env.contains(&format!("const CLOUD_WEATHER_SIZE: f32 = {WEATHER_SIZE}.0;")));
        assert!(env.contains(&format!("const HEAP_KNEE: f32 = {HEAP_KNEE};")));
        assert!(env.contains(&format!("const HEAP_SLOPE: f32 = {HEAP_SLOPE};")));
    }

    #[test]
    fn the_noise_is_made_in_sixteen_slices_then_left_alone() {
        let steps: Vec<_> = (0..NOISE_FRAMES + 2).map(noise_step).collect();
        assert!(steps[0].small && !steps[1].small);
        let slices: Vec<u32> = steps.iter().filter_map(|s| s.base_z).collect();
        assert_eq!(slices, (0..NOISE_FRAMES).map(|i| i * SLICE).collect::<Vec<_>>());
        assert_eq!(
            slices.last().copied(),
            Some(BASE_SIZE - SLICE),
            "the last slice ends at the texture's edge"
        );
        assert!(steps[NOISE_FRAMES as usize].base_z.is_none() && !steps[NOISE_FRAMES as usize].small);
    }

    /// Quantiles of a normal law (mean, deviation), clipped to [0, 1]: a
    /// deterministic stand-in for the cloud texture's values.
    fn normal_grid(mean: f32, sd: f32, n: usize) -> Vec<f32> {
        // Abramowitz-Stegun 26.2.23 inverse of the normal CDF
        let z = |p: f32| {
            let q = if p < 0.5 { p } else { 1.0 - p };
            let t = (-2.0 * q.ln()).sqrt();
            let v = t - (2.515517 + 0.802853 * t + 0.010328 * t * t) / (1.0 + 1.432788 * t + 0.189269 * t * t + 0.001308 * t * t * t);
            if p < 0.5 { -v } else { v }
        };
        (0..n)
            .map(|i| (mean + sd * z((i as f32 + 0.5) / n as f32)).clamp(0.0, 1.0))
            .collect()
    }

    #[test]
    fn the_cover_follows_the_weather_map() {
        // the texture's statistics (mean 0.46, spread 0.21), its detail tap alike
        let main = normal_grid(0.46, 0.21, 48);
        let detail = normal_grid(0.46, 0.21, 48);
        let mean_cover = |shadow: f32| {
            let mut sum = 0.0;
            for n in &main {
                for d in &detail {
                    sum += weather_coverage(*n, *d, 1.0, shadow);
                }
            }
            sum / (main.len() * detail.len()) as f32
        };
        // The map follows the cover class: the heaps' knee (`HEAP_KNEE`)
        // keeps it below `coverage()` (the ladder of the cloud types) while
        // the sky is broken, a sheet's map is a uniform 0.55 to 1.
        let (mut last, mut last_map) = (-1.0, -1.0);
        for shadow in [0.1_f32, 0.2, 0.27, 0.36, 0.44, 0.5, 0.6] {
            let (map, fit) = (mean_cover(shadow), coverage(shadow));
            assert!(map >= last_map, "the map's cover grows with the shadow");
            assert!(
                shadow > 0.5 || (map - fit).abs() < 0.16,
                "cloud_shadow {shadow}: map {map}, coverage() {fit}"
            );
            assert!(shadow < 0.5 || map > 0.7, "a closed sky: map {map}");
            assert!(fit > last, "coverage() grows with the shadow");
            (last, last_map) = (fit, map);
        }
        // no cloud texture value gives cloud under a clear sky, all of them a closed one
        assert_eq!(weather_coverage(0.5, 0.5, 1.0, 0.0), 0.0);
        assert!(weather_coverage(0.5, 0.5, 1.0, 0.9) > 0.7);
        // heaps keep their gaps: no cover above the cap before the sheet
        assert!(weather_coverage(0.9, 0.9, 1.0, 0.37) <= HEAP_KNEE + (1.0 - HEAP_KNEE) * HEAP_SLOPE + 1e-6);
    }

    #[test]
    fn the_cover_gives_the_type() {
        // a fair sky is cumulus, a broken one stratocumulus-ish, a closed one stratus
        assert_eq!(cloud_type(0.3), 1.0);
        assert_eq!(cloud_type(0.95), 0.0);
        let broken = cloud_type(coverage(0.45));
        assert!(broken > 0.3 && broken < 1.0, "{broken}");
        // no step: monotonic
        let mut last = 1.0;
        for i in 0..=100 {
            let t = cloud_type(i as f32 / 100.0);
            assert!(t <= last + 1e-6);
            last = t;
        }
        // the Legacy default sky (cloud_shadow 0.27) is a fair sky
        assert!(coverage(0.27) < 0.3 && cloud_type(coverage(0.27)) > 0.9);
        assert_eq!(coverage(-1.0), 0.0);
        assert_eq!(coverage(5.0), 1.0);
    }

    #[test]
    fn the_layers_follow_the_real_heights() {
        assert_eq!(layer_km(0.0), (0.4, 0.9));
        assert_eq!(layer_km(1.0), (1.2, 2.0));
        let sc = layer_km(0.5);
        assert!((sc.0 - 0.6).abs() < 1e-6 && (sc.1 - 1.25).abs() < 1e-6);
        for i in 0..=20 {
            let (b, t) = layer_km(i as f32 / 20.0);
            assert!(b > 0.0 && t > b);
        }
    }

    #[test]
    fn the_weather_tiles_fill_the_period() {
        for scale in [0.0, 0.1, 0.42, 0.75, 1.0, 5.0] {
            let tile = tile_km(scale) as f64;
            let n = PERIOD_KM / tile;
            assert!((n - n.round()).abs() < 1e-4, "{scale}: {tile} km is {n} tiles of the period");
            assert!((5.0..=55.0).contains(&tile), "{tile}");
        }
        // bigger scale, bigger clouds
        assert!(tile_km(0.84) > tile_km(0.42));
    }

    #[test]
    fn the_period_holds_every_noise() {
        for km in [10.5, 5.0, 0.5, 3.0] {
            let n = PERIOD_KM / km;
            assert!((n - n.round()).abs() < 1e-9, "{km}");
        }
    }

    #[test]
    fn the_weather_map_is_drawn_again_only_for_a_change() {
        let k = weather_key(0.27, 1.0, 1.0, 12, (256, 256), 5);
        assert_eq!(k, weather_key(0.27, 1.0, 1.0, 12, (256, 256), 5));
        for other in [
            weather_key(0.28, 1.0, 1.0, 12, (256, 256), 5),
            weather_key(0.27, 0.9, 1.0, 12, (256, 256), 5),
            weather_key(0.27, 1.0, 0.9, 12, (256, 256), 5),
            weather_key(0.27, 1.0, 1.0, 13, (256, 256), 5),
            // the texture grew while it loaded
            weather_key(0.27, 1.0, 1.0, 12, (512, 512), 5),
            // the same texture, loaded again at the same size
            weather_key(0.27, 1.0, 1.0, 12, (256, 256), 6),
            weather_key(0.27, 1.0, 1.0, 12, (256, 256), 5 + (1 << 32)),
        ] {
            assert_ne!(k, other);
        }
    }

    fn sky() -> crate::types::SkyParams {
        crate::types::SkyParams::default()
    }

    #[test]
    fn the_light_follows_the_sun_and_the_cloud_colour() {
        let noon = Lighting::new(
            &crate::types::SkyParams {
                light_norm: Vec3::new(0.0, 0.3, 0.95).normalize(),
                ..sky()
            },
            Vec3::splat(0.2),
        );
        let dusk = Lighting::new(
            &crate::types::SkyParams {
                light_norm: Vec3::new(0.0, 0.95, 0.12).normalize(),
                ..sky()
            },
            Vec3::splat(0.2),
        );
        assert!(noon.sun.is_finite() && noon.ambient.is_finite());
        assert!(noon.sun.min_element() > 0.0);
        // the low sun reaches the clouds redder and dimmer
        assert!(dusk.sun.z / dusk.sun.x < noon.sun.z / noon.sun.x);
        assert!(dusk.sun.element_sum() < noon.sun.element_sum());
        // black clouds take no light
        let black = Lighting::new(
            &crate::types::SkyParams {
                cloud_color: Vec3::ZERO,
                ..sky()
            },
            Vec3::splat(0.2),
        );
        assert_eq!(black.sun, Vec3::ZERO);
        // only the sky's haze below them is left (as the Legacy layer's
        // `additiveColorBelowCloud`), blue
        assert!(
            black.ambient.z > black.ambient.x && black.ambient.max_element() < 0.1,
            "{:?}",
            black.ambient
        );
        // the sun below the horizon (night): the sun light is gone
        let night = Lighting::new(
            &crate::types::SkyParams {
                light_norm: Vec3::new(0.0, 0.0, -0.1),
                ..sky()
            },
            Vec3::splat(0.2),
        );
        assert!(night.sun.max_element() < 1e-6);
    }

    #[test]
    fn the_cloud_colour_tints_the_light() {
        let red = Lighting::new(
            &crate::types::SkyParams {
                cloud_color: Vec3::new(0.9, 0.2, 0.2),
                ..sky()
            },
            Vec3::ZERO,
        );
        assert!(red.sun.x > 2.0 * red.sun.z, "{:?}", red.sun);
        assert!(red.ambient.x > red.ambient.z, "{:?}", red.ambient);
    }

    #[test]
    fn no_density_draws_no_layer() {
        assert!(layer_drawn(0.42, 1, 1.0));
        assert!(layer_drawn(0.42, 1, 0.05));
        assert!(!layer_drawn(0.42, 1, 0.0));
        assert!(!layer_drawn(0.42, 1, 0.001));
        assert!(!layer_drawn(0.0, 1, 1.0));
        assert!(!layer_drawn(0.42, 0, 1.0));
    }

    #[test]
    fn extinction_fades_to_nothing_with_the_density() {
        assert_eq!(extinction(0.0), 0.0);
        assert_eq!(extinction(-1.0), 0.0);
        let mut last = -1.0;
        for i in 0..=40 {
            let e = extinction(i as f32 * 0.05);
            assert!(e >= last, "{e} < {last} at {i}");
            last = e;
        }
        assert_eq!(extinction(1.0), 1.0);
        assert_eq!(extinction(9.0), 1.5);
    }

    #[test]
    fn the_offset_wraps_in_the_period() {
        let p = Params {
            vp: Mat4::IDENTITY,
            inv_vp: Mat4::IDENTITY,
            light: Vec3::Z,
            sun_col: Vec3::ONE,
            amb_col: Vec3::ONE,
            haze: Vec3::ONE,
            haze_km: 40.0,
            camera_km: [1000.0 * WRAP_KM + 3.0, -2.0],
            pattern_km: [0.5, 0.0],
            layer: (1.2, 3.0),
            kind: 1.0,
            tile_km: 26.25,
            extinction: 1.0,
            weather_key: 0,
            planet_km: EARTH_KM,
            sea_below_km: 0.0,
            curved: false,
            over_geometry: false,
            pinned: false,
            near_m: 0.1,
            forward: Vec3::NEG_Y,
            wind_km_s: [0.0; 2],
            time_s: 0.0,
            layers: crate::types::CloudLayers::default(),
            aloft_km: [0.0; 4],
            low: [0.0, 0.0, 1.0, 0.0],
            ground: None,
        };
        let [x, y] = p.offset_km();
        assert!((x - 3.5).abs() < 1e-3, "{x}");
        assert!((y - (WRAP_KM as f32 - 2.0)).abs() < 1e-3, "{y}");
    }

    #[test]
    fn the_clouds_shader_is_valid_for_vulkan_and_metal() {
        let source = include_str!("shaders/clouds.wgsl");
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        // what the drivers get: Vulkan's SPIR-V and Metal's MSL, one entry
        // point at a time (as wgpu writes them)
        for ep in &module.entry_points {
            let spv = naga::back::spv::PipelineOptions {
                shader_stage: ep.stage,
                entry_point: ep.name.clone(),
            };
            naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), Some(&spv))
                .unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
            let msl = naga::back::msl::PipelineOptions {
                entry_point: Some((ep.stage, ep.name.clone())),
                ..Default::default()
            };
            naga::back::msl::write_string(
                &module,
                &info,
                &naga::back::msl::Options {
                    lang_version: (2, 4),
                    ..Default::default()
                },
                &msl,
            )
            .unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
        }
        assert_eq!(module.entry_points.len(), 11);
    }
}
