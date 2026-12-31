//! Local visual water only. The simulator remains authoritative for motion.
//! A world-anchored height/velocity/foam field runs on the GPU; no readback.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use crate::water_sea::{Sea, SeaPoint, SwellPoint};
use bytemuck::{Pod, Zeroable};
use glam::Vec2;

pub const MAX_WATER_EVENTS: usize = 256;
pub const WATER_GROUND_SIZE: u32 = 64;
/// The sea grid (`WaterGround::sea`): cells a side and the metres it
/// covers around the camera, wider than the water field's so that shores
/// far out get their waves too. In the bathymetry texture below the 64
/// bathymetry rows.
pub const SEA_GRID: usize = 128;
/// Where the spectrum's maps start in the bathymetry texture (under the
/// two sea grids) and how many rows they take (`water_fx_ocean`).
const OCEAN_ROW: u32 = WATER_GROUND_SIZE + 2 * SEA_GRID as u32;
const OCEAN_ROWS: u32 = (crate::water_fft::OCEAN_TILES.len() * crate::water_fft::OCEAN_BLOCKS * crate::water_fft::OCEAN_N) as u32;
const _: () = assert!(crate::water_fft::OCEAN_N == SEA_GRID && OCEAN_ROW == 320);
/// Where the sea grid's differences start, under the spectrum's maps
/// (`sea_diffs`, read by `water_fx_sea_diffs`).
const SEA_DIFF_ROW: u32 = OCEAN_ROW + OCEAN_ROWS;
const _: () = assert!(SEA_DIFF_ROW == 1472);
/// Where the blurred copies of the spectrum's displacement start, under the
/// sea grid's differences, and the rows they take (water_fft.rs
/// `displacement_mips`, read by `water_fx_ocean_shape`).
const OCEAN_MIP_ROW: u32 = SEA_DIFF_ROW + SEA_GRID as u32;
const ALL_MIP_ROWS: u32 = (crate::water_fft::OCEAN_TILES.len() * crate::water_fft::OCEAN_MIP_ROWS) as u32;
// (common.wgsl `water_fx_ocean_level` reads them at 1600 + 64 c, the copy
// halved m times from column 128 - 2 (128 >> m), m up to 5)
const _: () = assert!(OCEAN_MIP_ROW == 1600 && crate::water_fft::OCEAN_MIP_ROWS == 64 && crate::water_fft::OCEAN_MIPS == 5);
/// Where the sea grids' ray labels start, under the blurred copies: per
/// cell the new grid's label offset and the previous grid's, then their
/// seams (`WaterGround::sea`'s last two; read by `water_fx_sea_label`).
const SEA_LABEL_ROW: u32 = OCEAN_MIP_ROW + ALL_MIP_ROWS;
const _: () = assert!(SEA_LABEL_ROW == 1792);
/// Where the far sea starts, under the ray labels (`FarSea`: per cell its
/// depth and packed exposure, then the previous one's; read by
/// `water_fx_far`).
const FAR_ROW: u32 = SEA_LABEL_ROW + SEA_GRID as u32;
const _: () = assert!(FAR_ROW == 1920);
pub const SEA_EXTENT: f32 = 512.0;
/// The far sea's side (m): `SEA_GRID` cells of 16 m.
pub const FAR_EXTENT: f32 = 2048.0;
const MAX_WATER_IMPULSES: usize = 192;

/// Whether `ground` holds a whole grid.
fn valid_ground(ground: &WaterGround) -> bool {
    ground.heights.len() == (WATER_GROUND_SIZE * WATER_GROUND_SIZE) as usize && ground.extent > 0.0
}

fn uses_fine_ocean(valid_ground: bool, flags: u32, quality: u8, maps: &crate::water_fft::OceanMaps) -> bool {
    valid_ground && flags & 1 != 0 && quality > 0 && crate::water_ocean_gpu::valid_spectrum(maps).is_some()
}
// Three connected quads per sheet instance; ordinary droplets use the first
// quad and collapse the others. Counts remain within the shared particle cap.
pub(crate) const WATER_PARTICLE_VERTICES: u32 = 18;

/// The crests' fuzz (env.wgsl `vs_water_crest_mist`): puffs scattered on
/// the water round the camera, three per instance, shown where the surface
/// breaks white; this many instances at the Sea panel's Spray of 1 and the
/// highest quality. (Most land on water that is not breaking: the shader
/// drops them before drawing anything.)
pub(crate) const CREST_MIST: u32 = 320;
/// The wind (m/s) it starts in: a fresh breeze (Beaufort 5).
pub(crate) const CREST_MIST_START: f32 = 8.0;

/// How many instances of the crests' fuzz to draw: as many as the Spray
/// asks (`spray`, 1 by default, 0 none), fewer at lower `quality`; none in
/// a lighter wind or with the splashes off (`on`).
pub(crate) fn crest_mist(sea: &Sea, spray: f32, quality: u8, on: bool) -> u32 {
    let spray = if spray.is_finite() { spray.clamp(0.0, 3.0) } else { 0.0 };
    if !on || sea.wind[2] < CREST_MIST_START {
        return 0;
    }
    let share = [0.4, 0.6, 0.8, 1.0][quality.min(3) as usize];
    (CREST_MIST as f32 * spray * share).round() as u32
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterEffects {
    pub enabled: bool,
    pub quality: u8,
    /// Share the viewer particle budget with scripted particles.
    pub particle_budget: u32,
    pub waves: bool,
    pub absorption: bool,
    pub fresnel: bool,
    pub wet_ground: bool,
    pub shore_foam: bool,
    pub contact_foam: bool,
    pub crest_foam: bool,
    pub interactions: bool,
    pub caustics: bool,
    pub splashes: bool,
    pub bubbles: bool,
    /// Avatars wet where they were in the water (the viewer's
    /// scene/avatar_wet.rs; no shader bit: a dry avatar has no wet memory).
    pub wet_avatars: bool,
    /// The wet look's settings (the Sea page's "Wet avatars"): how much
    /// darker (1 as drawn, up to 1.5) and how much shinier (up to 2) wet
    /// things get, the beads of water on sealed surfaces (object.wgsl `avatar_wet_on`)
    /// and the line where the water meets avatars and what stands in it
    /// (there, and env.wgsl `water_meniscus`); and, for the viewer
    /// (scene/avatar_wet.rs, avatar_drip.rs), the drips, whether others get
    /// wet or only the own avatar, how fast it dries (0 quick, 1 normal, 2
    /// slow) and the test water level (Debug Settings: the own avatar in
    /// water up to this share of its height, 0 none).
    pub wet_darken: f32,
    pub wet_shine: f32,
    pub wet_beads: bool,
    pub wet_line: bool,
    pub wet_drips: bool,
    pub wet_others: bool,
    pub wet_drying: u8,
    pub wet_test_level: f32,
    /// The foam texture's bindless slot (`RainLook::water_foam`), 0 for
    /// none.
    pub foam_texture: u32,
}

impl Default for WaterEffects {
    fn default() -> Self {
        Self {
            enabled: true,
            quality: 1,
            particle_budget: 4096,
            waves: true,
            absorption: true,
            fresnel: true,
            wet_ground: true,
            shore_foam: true,
            contact_foam: true,
            crest_foam: true,
            interactions: true,
            caustics: true,
            splashes: true,
            bubbles: true,
            wet_avatars: true,
            wet_darken: 1.0,
            wet_shine: 1.0,
            wet_beads: true,
            wet_line: true,
            wet_drips: true,
            wet_others: true,
            wet_drying: 1,
            wet_test_level: 0.0,
            foam_texture: 0,
        }
    }
}

/// `AURORA_WET_DEBUG=1`: the wet look tints what is wet by what its
/// material says it is (object.wgsl `avatar_wet_on`): red soaks it up,
/// green sealed, blue see-through; bright where beads sit.
pub fn wet_debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_WET_DEBUG").is_ok_and(|v| v.trim() == "1"))
}

/// The Sea page's Shine (0..2) as the shader takes it (object.wgsl
/// `avatar_wet_on`: 1 this viewer's own look, 2 Radiance's on every
/// surface, a blend between): its 100 % halfway to Radiance's, the human's
/// pick on the grid (2026-11-30), its 200 % Radiance's, scaled down below.
pub fn wet_shine_stage(shine: f32) -> f32 {
    if shine <= 1.0 {
        1.5 * shine
    } else {
        1.5 + 0.5 * (shine - 1.0).min(1.0)
    }
}

impl WaterEffects {
    /// The wet look's settings for the shader (object.wgsl `avatar_wet_on`,
    /// `water_fx.wet`): darkening (0..1.5), shine (`wet_shine_stage`), beads
    /// and the water line (0 or 1).
    pub fn wet_look(self) -> [f32; 4] {
        let share = |v: f32, top: f32| if v.is_finite() { v.clamp(0.0, top) } else { 1.0 };
        [
            share(self.wet_darken, 1.5),
            wet_shine_stage(share(self.wet_shine, 2.0)),
            f32::from(u8::from(self.wet_beads)),
            f32::from(u8::from(self.wet_line)),
        ]
    }
    pub fn flags(self) -> u32 {
        if !self.enabled {
            return 0;
        }
        [
            self.waves,
            self.shore_foam,
            self.contact_foam,
            self.crest_foam,
            self.interactions,
            self.caustics,
            self.splashes,
            self.bubbles,
            self.absorption,
            self.fresnel,
            self.wet_ground,
            // (bit 11) the wet look's debug view: AURORA_WET_DEBUG
            self.wet_avatars && wet_debug(),
        ]
        .iter()
        .enumerate()
        .fold(0, |bits, (i, on)| bits | (u32::from(*on) << i))
    }
    pub fn resolution(self) -> u32 {
        if self.flags() & 0x16 == 0 {
            return 1;
        }
        [128, 256, 384, 512][self.quality.min(3) as usize]
    }
    pub fn particle_count(self) -> u32 {
        [4, 6, 8, 12][self.quality.min(3) as usize]
    }
    pub fn range(self) -> f32 {
        [64.0, 80.0, 96.0, 128.0][self.quality.min(3) as usize]
    }
}

/// Height of the displayed macro surface for visual contacts and the camera.
/// Invert the Gerstner horizontal offset so the query uses rendered world XY.
/// Fine interaction ripples do not feed back into their own emitters.
/// `at`: where the sea is read there (`WaterGround::sea_point`).
pub fn surface_level(xy: Vec2, time: f32, settings: WaterEffects, sea: &Sea, level: f32, at: &SeaPoint) -> f32 {
    if !settings.enabled || !settings.waves {
        return level;
    }
    sea.surface(xy, time, (settings.quality.min(3) + 2).min(4) as usize, level, at)
}

/// What the water's particles may use of the particle limit `max` when
/// the region's own take `used`: what is left, but never less than a share
/// of their own (`WATER_PARTICLE_FLOOR`, within `max`). Without it, a
/// region at the limit left them a few particles, a different few each
/// frame: splashes and spray blinked in and out.
pub fn water_particle_budget(max: u32, used: u32) -> u32 {
    max.saturating_sub(used).max(WATER_PARTICLE_FLOOR.min(max))
}

/// The water particles' own share of the particle limit.
pub const WATER_PARTICLE_FLOOR: u32 = 1024;

/// Splash impact (0), sparse air release (1), obstacle footprint (2), or
/// displacement without particles (3), an intersecting avatar's surface wake (4),
/// a radial dive/cannonball sheet (5), a water-entry displacement ring (6),
/// a directed limb/bow fan (7), an anatomical surface strike (8), or the
/// spray of a wave crashing on a wall or a rock (9: motion xy off the face,
/// w its power; params x half the burst's width, w its seed), or the white
/// water it leaves (10: as 9, motion z the face's height above the water),
/// or drops dripping off a wet avatar (11: motion xyz the limb's, w how
/// many drops; params x their size, z where they stop falling, w seconds
/// between them), spray off the sea's crests (12: scene/water_spindrift.rs),
/// or an avatar's splash (13: motion xyz the part's velocity through the
/// water, w its size; params x what happened, scene/water_contacts.rs
/// `STEP`..`BODY`, w its seed).
/// Footprints are bounded approximations, not a replacement for mesh physics.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct WaterEvent {
    /// xyz world position, w birth time on FrameParams::time.
    pub position: [f32; 4],
    /// xyz velocity (obstacles: horizontal unit axis), w impulse strength.
    pub motion: [f32; 4],
    /// x radius / obstacle half length, y kind, z water height.
    /// w: obstacle half width, swept segment length (4), sheet span (5), or footfall flag (7/8).
    pub params: [f32; 4],
}

/// Rain prototype: the terrain's height in a square around the camera
/// (`RAIN_GROUND_SIZE` cells a side, row by row from `origin`), for the
/// puddles that gather in its dips. Empty: none.
#[derive(Debug, Clone, Default)]
pub struct RainGround {
    pub origin: [f32; 2],
    pub extent: f32,
    pub heights: std::sync::Arc<[f32]>,
}

pub const RAIN_GROUND_SIZE: u32 = 256;
/// Rain prototype: cells a side of the wetness memory (`fs_rain_wet_update`).
pub const RAIN_WET_SIZE: u32 = 512;

/// The wetness memory's two textures (`wet_textures`): the one drawn each
/// frame and its view, the copy the next frame and the wet ground read and
/// its view.
pub(crate) type WetTextures = (wgpu::Texture, wgpu::TextureView, wgpu::Texture, wgpu::TextureView);

/// The wetness memory's two textures `size` texels a side.
pub(crate) fn wet_textures(device: &wgpu::Device, size: u32) -> WetTextures {
    let wet = |label, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // x the height reached, y how wet, z how deep the snow lies
            format: wgpu::TextureFormat::Rgba32Float,
            usage,
            view_formats: &[],
        })
    };
    let target = wet(
        "rain wetness (drawn)",
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let target_view = target.create_view(&Default::default());
    let read = wet("rain wetness", wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
    let read_view = read.create_view(&Default::default());
    (target, target_view, read, read_view)
}

/// Deep snow's textures, made and dropped together (`WaterGpu::install_base`):
/// its base map, its grid points' reading of it and the ground under them,
/// its triangles judged, its points' pillows and banks.
pub(crate) struct SnowBaseTextures {
    pub base: WetTextures,
    pub points: WetTextures,
    pub ground: WetTextures,
    pub cells: WetTextures,
    pub pillow: WetTextures,
    pub bank: WetTextures,
}

impl SnowBaseTextures {
    /// Their size while deep snow is drawn (`full`), one texel otherwise.
    pub(crate) fn new(device: &wgpu::Device, full: bool) -> Self {
        let (base, wide, tall, cells_wide, cells_tall) = if full {
            (SNOW_BASE_SIZE, SNOW_POINTS_WIDE, SNOW_POINTS_TALL, SNOW_CELLS_WIDE, SNOW_CELLS_TALL)
        } else {
            (1, 1, 1, 1, 1)
        };
        Self {
            base: wet_textures(device, base),
            points: points_textures(device, wide, tall),
            ground: points_textures(device, wide, tall),
            cells: points_textures(device, cells_wide, cells_tall),
            pillow: points_textures(device, wide, tall),
            bank: points_textures(device, wide, tall),
        }
    }
}

/// Deep snow's grid points' two textures, `wide` by `tall` (`fs_snow_points`):
/// the one drawn each frame and the copy the deep snow's vertices read.
pub(crate) fn points_textures(device: &wgpu::Device, wide: u32, tall: u32) -> WetTextures {
    let points = |label, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: wide,
                height: tall,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage,
            view_formats: &[],
        })
    };
    let target = points(
        "deep snow points (drawn)",
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let target_view = target.create_view(&Default::default());
    let read = points(
        "deep snow points",
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    let read_view = read.create_view(&Default::default());
    (target, target_view, read, read_view)
}

/// The footprints' map's two textures `size` texels a side: the one drawn
/// each frame and its view, the copy the shaders read and its view (x how
/// deep a print presses, y the snow pushed up round it).
pub(crate) fn trail_textures(device: &wgpu::Device, size: u32) -> WetTextures {
    let trail = |label, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg16Float,
            usage,
            view_formats: &[],
        })
    };
    let target = trail(
        "snow footprints (drawn)",
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let target_view = target.create_view(&Default::default());
    let read = trail(
        "snow footprints",
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    let read_view = read.create_view(&Default::default());
    (target, target_view, read, read_view)
}

/// Snow footprints: texels a side of the trail map (`fs_snow_trail_update`)
/// and the metres it covers around the camera (1.6 cm a texel over 32 m,
/// 3 cm over 64: at 1024, 6 cm a texel there, half a sole's width, and every
/// print's walls came out in ragged streaks).
pub const SNOW_TRAIL_SIZE: u32 = 2048;
pub const SNOW_TRAIL_EXTENT: f32 = 32.0;
/// Deep snow's base map: texels a side, and the metres a texel (8 cm).
pub const SNOW_BASE_SIZE: u32 = 1024;
/// Deep snow's grid points (`fs_snow_points`): one texel each, as wide as
/// the most cells a side plus one (High's 192), as tall as that for each of
/// the most squares (8).
pub const SNOW_POINTS_WIDE: u32 = 193;
pub const SNOW_POINTS_TALL: u32 = 193 * 8;
/// Deep snow's grid triangles (`fs_snow_cells`): two texels a cell.
pub const SNOW_CELLS_WIDE: u32 = 192 * 2;
pub const SNOW_CELLS_TALL: u32 = 192 * 8;
pub const SNOW_BASE_TEXEL: f32 = 0.08;

#[derive(Debug, Clone, Default)]
pub struct WaterGround {
    pub region: u64,
    pub origin: [f32; 2],
    pub extent: f32,
    /// ground height, water height; unknown cells are deep void water.
    pub heights: std::sync::Arc<[[f32; 2]]>,
    /// What the waves read, `SEA_GRID` cells a side over `sea_extent` m
    /// from `sea_origin` (scene/water_shelter.rs): per cell the wave depth
    /// (the depth smoothed over a few metres, land below 0 down to
    /// `-LAND_DEPTH`, water bounded by `OPEN_DEPTH`, so that no step of the
    /// bed, a region edge or a cell of unknown ground raises a wall of
    /// water), how calm what stands in the water keeps it (1 open, less
    /// around a pier, a hull, a wall) and the clearance (m) up to the
    /// lowest underside above the water (a deck, a floor on stilts).
    /// Then the swell's ray label's offset from the open sea's plane
    /// across its way (m, water_shelter.rs `refract`: the swell's sets lie
    /// along it) and the seam where its two arms cross in an island's lee
    /// (0 to 1: the sets fade out there).
    /// Empty: open, deep water everywhere.
    pub sea: std::sync::Arc<[[f32; 8]]>,
    /// The grid baked before it, as `sea` (all of it: its depth, its
    /// shelter, its refraction offset, exposure, ray label and seam), faded out over a few
    /// seconds (`Sea::shore[0]`, 0 the old grid, 1 the new) so that a new
    /// grid never snaps the swell nor calms or roughens a patch of sea at
    /// once (a prim entering or leaving the shelter did, a pop). Empty:
    /// the new grid alone.
    pub sea_prev: std::sync::Arc<[[f32; 8]]>,
    pub sea_origin: [f32; 2],
    pub sea_extent: f32,
    /// The sea past that grid, out to about a kilometre.
    pub far: FarSea,
    /// The spectrum's maps of the wind sea this frame (water_fft.rs,
    /// `SeaDriver::maps`; empty: none), uploaded under the sea grids.
    pub ocean: std::sync::Arc<crate::water_fft::OceanMaps>,
}

/// The sea round the sea grid, coarse (the viewer's scene/water_far.rs):
/// the waves calm towards distant shores and behind distant land, where they
/// ran over it as open sea. Past it, open sea.
#[derive(Debug, Clone, Default)]
pub struct FarSea {
    /// `SEA_GRID` cells a side over `FAR_EXTENT` m from `origin`: the wave
    /// depth, how much of the swell comes there and the chop, as in
    /// `WaterGround::sea`. Empty: open sea all over.
    pub cells: std::sync::Arc<[[f32; 3]]>,
    /// The one before, on the same cells, fading out.
    pub prev: std::sync::Arc<[[f32; 3]]>,
    pub origin: [f32; 2],
    /// How far that fade has gone (0 the one before, 1 this one).
    pub blend: f32,
}

/// Open water to the waves, as `FarSea::cells`.
pub const OPEN_SEA: [f32; 3] = [OPEN_DEPTH, 1.0, 1.0];

impl FarSea {
    pub fn is_empty(&self) -> bool {
        self.cells.len() != SEA_GRID * SEA_GRID
    }

    /// The sea at `xy`, bilinear, as `water_fx_far`.
    pub fn at(&self, xy: Vec2) -> [f32; 3] {
        let Some(mut now) = bilinear(&self.cells, SEA_GRID, self.origin, FAR_EXTENT, xy) else {
            return OPEN_SEA;
        };
        if self.blend < 1.0
            && let Some(old) = bilinear(&self.prev, SEA_GRID, self.origin, FAR_EXTENT, xy)
        {
            for k in 0..3 {
                now[k] = old[k] + (now[k] - old[k]) * self.blend;
            }
        }
        now
    }

    /// What a point `past` m out of the sea grid shows, `edge` being the
    /// grid's cell nearest to it: what stands in the water there goes over
    /// `EDGE_FADE`, its depth and exposure turn into the far sea's over
    /// `FAR_FADE` (without one, into the open sea's over `EDGE_FADE`). The
    /// travel's and the ray label's offsets go on.
    pub fn past_edge(&self, mut edge: [f32; 8], xy: Vec2, past: f32) -> [f32; 8] {
        if past <= 0.0 {
            return edge;
        }
        let ramp = |over: f32| {
            let t = (past / over).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let out = ramp(EDGE_FADE);
        let (sea, to) = if self.is_empty() {
            (OPEN_SEA, out)
        } else {
            (self.at(xy), ramp(FAR_FADE))
        };
        for (k, value, t) in [
            (0, sea[0], to),
            (1, 1.0, out),
            (2, OPEN_CLEARANCE, out),
            (4, sea[1], to),
            (5, sea[2], to),
            (7, 0.0, out),
        ] {
            edge[k] += (value - edge[k]) * t;
        }
        edge
    }
}

/// The clearance of a cell with nothing above its water, and the most any
/// cell keeps: low enough that it blends over a cell into a deck's beside
/// it; it caps no sea, however high (`Sea::clearance_cap`).
pub const OPEN_CLEARANCE: f32 = 6.0;
/// Water this deep is open sea to the waves (m); land counts down to
/// `-LAND_DEPTH` (where the swash runs up).
pub const OPEN_DEPTH: f32 = 20.0;
pub const LAND_DEPTH: f32 = 3.0;
/// Outside the grid, its edge fades into open sea over this (m).
pub const EDGE_FADE: f32 = 120.0;
/// Its depth and exposure fade into the far sea's (`FarSea`) over this (m):
/// the two are about the same there, both made from the same land.
pub const FAR_FADE: f32 = 32.0;

/// One cell of the sea grid as the bathymetry texture's w holds it (the
/// calm in 1/255, the clearance in centimetres): exact in an f32, decoded
/// texel by texel before the shaders' bilinear mix (`water_fx_sea_texel`).
pub fn pack_shelter(calm: f32, clearance: f32) -> f32 {
    let calm = (calm.clamp(0.0, 1.0) * 255.0).round();
    let clearance = (clearance.clamp(0.0, OPEN_CLEARANCE) * 100.0).round();
    clearance * 256.0 + calm
}

/// A cell's swell reach and chop as the texture keeps them (1/255 each),
/// decoded texel by texel before any mix (`water_fx_exposure`).
pub fn pack_exposure(reach: f32, chop: f32) -> f32 {
    (reach.clamp(0.0, 1.0) * 255.0).round() * 256.0 + (chop.clamp(0.0, 1.0) * 255.0).round()
}

/// `pack_exposure`'s quantization, for the CPU's copy of the grid.
pub fn quantize_exposure(reach: f32, chop: f32) -> [f32; 2] {
    let v = pack_exposure(reach, chop);
    let high = (v / 256.0).floor();
    [high / 255.0, (v - high * 256.0) / 255.0]
}

/// `pack_shelter`'s quantization, for the CPU's copy of the grid.
pub fn quantize_shelter(calm: f32, clearance: f32) -> [f32; 2] {
    let v = pack_shelter(calm, clearance);
    let high = (v / 256.0).floor();
    [(v - high * 256.0) / 255.0, high / 100.0]
}

impl WaterGround {
    /// Camera-local macro waterline, sharing the displayed swell and shore
    /// damping with visual contacts. Never replace the region's physical plane.
    pub fn camera_level(&self, xy: Vec2, time: f32, settings: WaterEffects, sea: &Sea, fallback: f32) -> f32 {
        if self.heights.len() != 4096 || !self.extent.is_finite() || self.extent <= 0.0 {
            return fallback;
        }
        let [ground, level] = self.sample(xy).unwrap_or([fallback - 20.0, fallback]);
        surface_level(xy, time, settings, sea, level, &self.sea_point(xy, sea, level - ground))
    }

    /// Where the sea is read at `xy`: the wave depth and the swell's travel
    /// with their gradients two cells either side, the sea the shelter leaves
    /// (`Sea::shelter_scale`) and the refracted main swell, as
    /// `water_fx_sea_at`; open water `depth` deep without a grid.
    pub fn sea_point(&self, xy: Vec2, sea: &Sea, depth: f32) -> SeaPoint {
        let d0 = Vec2::new(sea.trains[0][0], sea.trains[0][1]);
        let ocean = (!self.ocean.texels.is_empty()).then(|| self.ocean.clone());
        let Some([d, calm, clearance, travel, reach, chop, travel_prev, along, seam]) = self.sea_cell(xy, d0, sea.shore[0]) else {
            return SeaPoint {
                ocean,
                ..SeaPoint::open(depth)
            };
        };
        let h = (self.sea_extent / SEA_GRID as f32 * 2.0).max(0.25);
        let at = |o: Vec2| {
            self.sea_cell(xy + o, d0, sea.shore[0])
                .unwrap_or([d, calm, clearance, travel, reach, chop, travel_prev, along, seam])
        };
        let (e, w, n, s) = (at(Vec2::X * h), at(-Vec2::X * h), at(Vec2::Y * h), at(-Vec2::Y * h));
        let slope = Vec2::new(e[0] - w[0], n[0] - s[0]) / (2.0 * h);
        // the travel's gradient: the way the swell goes, and how much
        // shorter it is than in open water (1 to 6 times), in both grids of
        // a crossfade
        let k0 = sea.trains[0][2];
        let blend = sea.shore[0];
        let wave_of = |k: usize| travel_wave(Vec2::new(e[k] - w[k], n[k] - s[k]) / (2.0 * h), d0) * k0;
        let (next, prev) = (wave_of(3), wave_of(6));
        let mut wave = prev.lerp(next, blend);
        if wave.length() < 0.5 * k0 {
            wave = if blend >= 0.5 { next } else { prev };
        }
        let anchor = Vec2::new(sea.frame[0], sea.frame[1]);
        // where the swell does not reach, the wind sea's own wave, running
        // downwind (`Sea::main`)
        let lake = crate::water_sea::lake_share(reach);
        let (phase, wave, [turn, fade]) = if lake > 0.5 {
            let (dir, k, _) = sea.lake_wave();
            (k * (xy - anchor).dot(dir), dir * k, [0.0, 1.0])
        } else {
            let mixed = travel_prev + (travel - travel_prev) * blend;
            (
                k0 * (mixed + (Vec2::from_array(self.sea_origin) - anchor).dot(d0)),
                wave,
                // a new grid's waves fade in over the old one's
                crate::water_sea::crossfade(k0 * (travel - travel_prev), blend),
            )
        };
        // the swash runs up a slope only from the sea at its foot: with no
        // water downhill past the shoreline (a bowl in an island, its floor
        // above the water), the slope is taken as flat (same as
        // `water_fx_sea_at`)
        let fall = slope.length();
        let mut runup = 1.0 - crate::water_sea::smoothstep(8.0, 16.0, (-depth).max(0.0) / fall.max(1e-4));
        let slope = if depth < 0.3 && fall > 1e-4 {
            let to = (-depth / fall.max(0.01)).clamp(0.0, 60.0) + 8.0;
            let below = self.sea_cell(xy + slope / fall * to, d0, sea.shore[0]).map_or(1.0, |c| c[0]);
            if below < 0.02 { Vec2::ZERO } else { slope }
        } else {
            slope
        };
        // and how far up the land: round the camera by the real ground
        // (faded in over the fine ground's last 12 %, as the shader's bed)
        let uv = (xy - Vec2::from_array(self.origin)) / self.extent.max(1.0);
        let inside = crate::water_sea::smoothstep(0.0, 0.12, uv.x.min(uv.y).min(1.0 - uv.x).min(1.0 - uv.y));
        if inside > 0.0 && depth < 0.9 {
            runup += (self.runup(xy, wave) - runup) * inside;
        }
        // (no surf nor swash on the distant shores: `far`)
        let lo = Vec2::from_array(self.sea_origin);
        let past = xy.distance(xy.clamp(lo, lo + Vec2::splat(self.sea_extent)));
        // (none without a far sea: the open sea's, as `water_fx_sea_at`)
        let far = if self.far.is_empty() {
            0.0
        } else {
            crate::water_sea::smoothstep(0.0, FAR_FADE, past)
        };
        runup *= 1.0 - far;
        SeaPoint {
            depth: d,
            slope,
            shelter: calm.clamp(0.0, 1.0),
            cap: sea.clearance_cap(clearance),
            swell: Some(SwellPoint {
                phase,
                wave,
                shadow: reach,
                chop,
                lake,
                turn,
                fade,
                along,
                seam,
            }),
            ocean,
            bed: depth,
            runup,
            far,
        }
    }

    /// The sea grid at `xy` (depth, calm, clearance, travel, shadow, chop),
    /// bilinear, the previous grid faded out by `blend`, but for the travel:
    /// the new grid's, and last the previous one's, whose waves crossfade;
    /// outside the grid its nearest edge, fading into the far sea
    /// (`FarSea::past_edge`). The travel is the plane wave along `d0` (the
    /// swell now) plus the grid's refraction offset. Last the ray label's
    /// offset (its edge's going on past the grid, as the travel's) and the seam.
    fn sea_cell(&self, xy: Vec2, d0: Vec2, blend: f32) -> Option<[f32; 9]> {
        if self.sea.len() != SEA_GRID * SEA_GRID || !self.sea_extent.is_finite() || self.sea_extent <= 0.0 || !xy.is_finite() {
            return None;
        }
        let lo = Vec2::from_array(self.sea_origin);
        let inside = xy.clamp(lo, lo + Vec2::splat(self.sea_extent));
        let mut v = bilinear(&self.sea, SEA_GRID, self.sea_origin, self.sea_extent, inside)?;
        let mut offset_prev = v[3];
        if let Some(old) = bilinear(&self.sea_prev, SEA_GRID, self.sea_origin, self.sea_extent, inside) {
            offset_prev = old[3];
            for k in [0, 1, 2, 4, 5, 6, 7] {
                v[k] = old[k] + (v[k] - old[k]) * blend;
            }
        }
        let cell = self.far.past_edge(v, xy, xy.distance(inside));
        // the travel: the plane wave along the swell now, and the grid's
        // refraction offset, its edge's going on past the grid (faded out
        // there, the swell's delay was squeezed into the fade: a line of
        // short waves round the grid)
        let plane = (xy - lo).dot(d0);
        Some([
            cell[0],
            cell[1],
            cell[2],
            plane + v[3],
            cell[4],
            cell[5],
            plane + offset_prev,
            cell[6],
            cell[7],
        ])
    }

    /// How much of the swash reaches `xy` (0..1) by the real ground, `wave`
    /// the way the waves come in (`water_fx_runup`): none up a face steeper
    /// than about 45°, none higher than any swash runs (1.6 m) nor behind a
    /// ridge that high, else by the distance to the real water stepping 2 m
    /// at a time toward the waves for 16 m, whole within 8 m.
    fn runup(&self, xy: Vec2, wave: Vec2) -> f32 {
        use crate::water_sea::smoothstep;
        // (open water past the fine ground, as water_fx_bed)
        let bed = |q: Vec2| self.sample(q).unwrap_or([-20.0, 0.0]);
        let [g, w] = bed(xy);
        if g - w > 1.6 {
            return 0.0;
        }
        let r = 1.5;
        let gx = bed(xy + Vec2::X * r)[0] - bed(xy - Vec2::X * r)[0];
        let gy = bed(xy + Vec2::Y * r)[0] - bed(xy - Vec2::Y * r)[0];
        let face = 1.0 - smoothstep(0.8, 1.5, Vec2::new(gx, gy).length() / (2.0 * r));
        let mut last = w - g;
        if face <= 0.0 || last > 0.05 {
            return face;
        }
        let seaward = -wave / wave.length().max(1e-4);
        for i in 1..=8 {
            let [g, w] = bed(xy + seaward * (2.0 * i as f32));
            let depth = w - g;
            if depth < -1.6 {
                return 0.0;
            }
            if depth > 0.05 {
                let t = ((0.05 - last) / (depth - last).max(1e-4)).clamp(0.0, 1.0);
                return face * (1.0 - smoothstep(8.0, 16.0, 2.0 * (i as f32 - 1.0 + t)));
            }
            last = depth;
        }
        0.0
    }

    /// Same bilinear bathymetry reconstruction as water_fx_bed. Contacts must
    /// meet the displayed, shore-damped surface rather than a finer CPU bed.
    pub fn sample(&self, xy: Vec2) -> Option<[f32; 2]> {
        if self.heights.len() != 4096 {
            return None;
        }
        bilinear(&self.heights, 64, self.origin, self.extent, xy)
    }
}

/// The swell's way and how much shorter it is than in open water, from its
/// travel's gradient (same as `water_travel_wave`).
fn travel_wave(grad: Vec2, d0: Vec2) -> Vec2 {
    let len = grad.length();
    if len > 0.2 {
        grad / len.max(1e-4) * len.clamp(1.0, 6.0)
    } else {
        d0
    }
}

/// The sea grid's wave depth and swell travel (`WaterGround::sea`)
/// differenced two cells either side of each cell: x, y the depth's along
/// x and y, z, w the travel's. `water_fx_sea_at` takes the slope and the
/// swell's way from these, read bilinearly, instead of reading the grid
/// four more times two cells either side of the point: a bilinear read is
/// linear in the cells, and two cells on it keeps the same weights, so the
/// two are the same away from the grid's edges (2 cells in: the shader
/// keeps the four reads there, and while the previous grid fades out).
/// The cells by the edges take their nearest cells' values.
fn sea_diffs(sea: &[[f32; 8]]) -> Vec<[f32; 4]> {
    let n = SEA_GRID as i32;
    if sea.len() != SEA_GRID * SEA_GRID {
        return vec![[0.0; 4]; SEA_GRID * SEA_GRID];
    }
    let at = |x: i32, y: i32| sea[(y.clamp(0, n - 1) * n + x.clamp(0, n - 1)) as usize];
    (0..n)
        .flat_map(|y| (0..n).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (e, w, north, south) = (at(x + 2, y), at(x - 2, y), at(x, y + 2), at(x, y - 2));
            [e[0] - w[0], north[0] - south[0], e[3] - w[3], north[3] - south[3]]
        })
        .collect()
}

/// A `size`-square grid of `extent` metres from `origin`, read bilinearly
/// between cell centres as the shaders do (water_fx_bed, water_fx_sea_cell).
fn bilinear<const N: usize>(grid: &[[f32; N]], size: usize, origin: [f32; 2], extent: f32, xy: Vec2) -> Option<[f32; N]> {
    if grid.len() != size * size || !extent.is_finite() || extent <= 0.0 || !xy.is_finite() {
        return None;
    }
    let uv = (xy - Vec2::from_array(origin)) / extent;
    if uv.cmplt(Vec2::ZERO).any() || uv.cmpgt(Vec2::ONE).any() {
        return None;
    }
    let n = size as u32;
    let cell = (uv * size as f32 - Vec2::splat(0.5)).clamp(Vec2::ZERO, Vec2::splat((n - 1) as f32));
    let i = cell.floor().as_uvec2();
    let j = (i + glam::UVec2::ONE).min(glam::UVec2::splat(n - 1));
    let f = cell.fract();
    let at = |x: u32, y: u32| grid[(y * n + x) as usize];
    let (a, b, c, d) = (at(i.x, i.y), at(j.x, i.y), at(i.x, j.y), at(j.x, j.y));
    Some(std::array::from_fn(|k| {
        let top = a[k] + (b[k] - a[k]) * f.x;
        let bottom = c[k] + (d[k] - c[k]) * f.x;
        top + (bottom - top) * f.y
    }))
}

/// Particle emitters occupy the prefix read by the instanced particle shader.
/// Ripples remain available to compute without generating invisible billboards;
/// newest emitters take priority when the shared particle budget is exhausted.
fn pack_events(events: &[WaterEvent], settings: WaterEffects, packed: &mut [WaterEvent]) -> (usize, usize) {
    let flags = settings.flags();
    let particle = |e: &&WaterEvent| {
        (matches!(e.params[1], 0.0 | 5.0 | 7.0 | 9.0 | 10.0 | 11.0 | 12.0 | 13.0) && flags & 64 != 0)
            || (e.params[1] == 1.0 && flags & 128 != 0)
    };
    let recent = &events[events.len().saturating_sub(packed.len())..];
    let mut n = 0;
    for e in recent.iter().rev().filter(particle) {
        packed[n] = *e;
        n += 1;
    }
    let emitters = n;
    for e in recent.iter().rev().filter(|e| !particle(e) && !matches!(e.params[1], 4.0 | 8.0)) {
        packed[n] = *e;
        n += 1;
    }
    for e in recent.iter().rev().filter(|e| matches!(e.params[1], 4.0 | 8.0)) {
        packed[n] = *e;
        n += 1;
    }
    (n, emitters)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    area: [f32; 4],     // origin xy, extent, inverse texel size
    previous: [f32; 4], // old origin xy, reset, dt
    clock: [f32; 4],    // now, previous time, fine-wake origin xy
    counts: [u32; 4],   // events, contacts, flags, quality
    sea_area: [f32; 4], // sea grid origin xy, extent, caustics' focus
    sea: Sea,           // the wind's sea (water_sea.rs, WaterSea)
    fine: [f32; 4],     // the GPU's finer maps: on, the cascades' tiles (water_ocean_gpu.rs); the foam texture's slot
    wet: [f32; 4],      // the wet look: darkening, shine, beads, water line (WaterEffects::wet_look)
    far: [f32; 4],      // the far sea: origin xy, extent (0: none), its fade (FarSea)
}

pub(crate) struct WaterGpu {
    pub view: wgpu::TextureView,
    pub caustics_view: wgpu::TextureView,
    wake: crate::water_wake::WakeGpu,
    /// The wind sea's finer maps (frame group binding 45), made the first
    /// time the waves are on (`prepare`); `ocean_placeholder` is bound until
    /// then.
    ocean_gpu: Option<crate::water_ocean_gpu::OceanGpu>,
    ocean_placeholder: wgpu::TextureView,
    event_count: u32,
    caustics_pipeline: wgpu::RenderPipeline,
    caustics_group: wgpu::BindGroup,
    textures: [wgpu::Texture; 2],
    pub uniform: wgpu::Buffer,
    pub events: wgpu::Buffer,
    ground: wgpu::Texture,
    pub ground_view: wgpu::TextureView,
    rain_ground: wgpu::Texture,
    pub rain_ground_view: wgpu::TextureView,
    rain_ground_snapshot: Option<std::sync::Arc<[f32]>>,
    /// Where the uploaded rain ground is: origin x, y, extent (0: none).
    pub rain_area: [f32; 3],
    /// Rain prototype: the wetness memory, drawn into `rain_wet_target`
    /// each frame and copied into `rain_wet` (frame group binding 27),
    /// which the next update and the wet ground read.
    pub rain_wet_target: wgpu::Texture,
    pub rain_wet_target_view: wgpu::TextureView,
    pub rain_wet: wgpu::Texture,
    pub rain_wet_view: wgpu::TextureView,
    /// Its texels a side (`resize_wet`): 4 a metre, over the renderer's
    /// memory square.
    pub rain_wet_size: u32,
    /// Snow footprints: how deep the snow is pressed down (R), drawn into
    /// `snow_trail_target` and copied into `snow_trail` (frame binding 28).
    pub snow_trail_target: wgpu::Texture,
    pub snow_trail_target_view: wgpu::TextureView,
    pub snow_trail: wgpu::Texture,
    pub snow_trail_view: wgpu::TextureView,
    /// What deep snow lies on round my avatar (`fs_snow_base`): drawn into
    /// `snow_base_target` and copied into `snow_base` (frame binding 39).
    pub snow_base_target: wgpu::Texture,
    pub snow_base_target_view: wgpu::TextureView,
    pub snow_base: wgpu::Texture,
    pub snow_base_view: wgpu::TextureView,
    /// Texels a side of the footprints' map and of deep snow's base map:
    /// `SNOW_TRAIL_SIZE` and `SNOW_BASE_SIZE` while they are drawn, 1
    /// otherwise.
    pub snow_trail_size: u32,
    pub snow_base_size: u32,
    /// Deep snow's grid points (`fs_snow_points`): drawn into
    /// `snow_points_target` and copied into `snow_points` (frame binding
    /// 40); made and dropped with the base map.
    pub snow_points_target: wgpu::Texture,
    pub snow_points_target_view: wgpu::TextureView,
    pub snow_points: wgpu::Texture,
    pub snow_points_view: wgpu::TextureView,
    /// The same points' ground (`fs_snow_points`' second output): drawn
    /// into `snow_ground_target`, copied into `snow_ground` (frame binding
    /// 41).
    pub snow_ground_target: wgpu::Texture,
    pub snow_ground_target_view: wgpu::TextureView,
    pub snow_ground: wgpu::Texture,
    pub snow_ground_view: wgpu::TextureView,
    /// Deep snow's grid triangles judged this frame (`fs_snow_cells`):
    /// drawn into `snow_cells_target`, copied into `snow_cells` (frame
    /// binding 42).
    pub snow_cells_target: wgpu::Texture,
    pub snow_cells_target_view: wgpu::TextureView,
    pub snow_cells: wgpu::Texture,
    pub snow_cells_view: wgpu::TextureView,
    /// Deep snow's grid points' shape (`fs_snow_point_shape`): pillows and
    /// banks, drawn into the targets and copied (frame bindings 43, 44).
    pub snow_pillow_target: wgpu::Texture,
    pub snow_pillow_target_view: wgpu::TextureView,
    pub snow_pillow: wgpu::Texture,
    pub snow_pillow_view: wgpu::TextureView,
    pub snow_bank_target: wgpu::Texture,
    pub snow_bank_target_view: wgpu::TextureView,
    pub snow_bank: wgpu::Texture,
    pub snow_bank_view: wgpu::TextureView,
    ground_snapshot: Option<std::sync::Arc<[[f32; 2]]>>,
    sea_snapshot: Option<std::sync::Arc<[[f32; 8]]>>,
    sea_prev_snapshot: Option<std::sync::Arc<[[f32; 8]]>>,
    ocean_snapshot: Option<std::sync::Arc<crate::water_fft::OceanMaps>>,
    /// The far sea uploaded: this one and the one before.
    far_snapshot: Option<[std::sync::Arc<[[f32; 3]]>; 2]>,
    group: wgpu::BindGroup,
    pipeline: wgpu::ComputePipeline,
    size: u32,
    /// Whether the bathymetry texture has the sea's rows (enhanced water on).
    sea_rows: bool,
    origin: Vec2,
    last_time: Option<f32>,
    region: u64,
    flags: u32,
    quality: u8,
    pub particles: u32,
    /// Instances of the crests' fuzz this frame (`crest_mist`).
    pub crest_mist: u32,
    /// Which one this is (`WATER_MADE`): a reload's shaders are for it only.
    made: u64,
}

/// The water's shaders (water_sim, water_caustics, water_wake) and the
/// groups their own layouts bind, apart from the textures they work on: a
/// shader reload (shader_reload.rs) makes them again for the same textures,
/// so the ripples, the wetness memory and the snow trails go on.
pub(crate) struct WaterShaders {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    caustics_pipeline: wgpu::RenderPipeline,
    caustics_group: wgpu::BindGroup,
    wake: crate::water_wake::WakeGpu,
}

/// What [`WaterShaders`] bind, taken from a [`WaterGpu`] for a worker thread.
#[derive(Clone)]
pub(crate) struct WaterBindings {
    uniform: wgpu::Buffer,
    events: wgpu::Buffer,
    view: wgpu::TextureView,
    output: wgpu::TextureView,
    ground_view: wgpu::TextureView,
    /// The [`WaterGpu`] they come from (`WaterGpu::made`).
    made: u64,
}

impl WaterBindings {
    pub fn shaders(&self, device: &wgpu::Device) -> WaterShaders {
        WaterShaders::new(device, &self.uniform, &self.events, &self.view, &self.output, &self.ground_view)
    }
}

/// The water simulation's source (water_sim.wgsl).
pub(crate) fn sim_source() -> std::borrow::Cow<'static, str> {
    crate::water_shader_source(&["water_sim.wgsl"], include_str!("shaders/water_sim.wgsl"))
}

/// The caustics' source (water_spectrum.wgsl, water_caustics.wgsl):
/// built once from the spectrum's one copy (lib.rs) and the caustics
/// file's, so neither is stored twice in the binary.
static CAUSTICS_SOURCE: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| format!("{}\n{}", crate::water_spectrum_wgsl(), include_str!("shaders/water_caustics.wgsl")));

pub(crate) fn caustics_source() -> std::borrow::Cow<'static, str> {
    crate::water_shader_source(&["water_spectrum.wgsl", "water_caustics.wgsl"], &CAUSTICS_SOURCE)
}

/// Tells the [`WaterGpu`]s apart: a resize makes a new one.
static WATER_MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl WaterShaders {
    fn new(
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
        events: &wgpu::Buffer,
        view: &wgpu::TextureView,
        output: &wgpu::TextureView,
        ground_view: &wgpu::TextureView,
    ) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("water simulation"),
            source: wgpu::ShaderSource::Wgsl(sim_source()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("water simulation"),
            layout: None,
            module: &module,
            entry_point: Some("simulate"),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water simulation"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: events.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(output),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(ground_view),
                },
            ],
        });
        let caustics_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("refracted water caustics"),
            source: wgpu::ShaderSource::Wgsl(caustics_source()),
        });
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let caustics_pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("refracted water caustics"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &caustics_shader,
                entry_point: Some("vs_caustic"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &caustics_shader,
                entry_point: Some("fs_caustic"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: Some(wgpu::BlendState {
                        color: additive,
                        alpha: additive,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let caustics_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("caustics controls"),
            layout: &caustics_pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let wake = crate::water_wake::WakeGpu::new(device, uniform, events, ground_view);
        Self {
            pipeline,
            group,
            caustics_pipeline,
            caustics_group,
            wake,
        }
    }
}

impl WaterGpu {
    /// What its shaders bind, for a reload on a worker thread.
    pub fn bindings(&self) -> WaterBindings {
        WaterBindings {
            uniform: self.uniform.clone(),
            events: self.events.clone(),
            view: self.view.clone(),
            output: self.textures[1].create_view(&Default::default()),
            ground_view: self.ground_view.clone(),
            made: self.made,
        }
    }

    /// Takes reloaded shaders made from its own [`bindings`](Self::bindings);
    /// false (and nothing changed) when it was made again meanwhile (a
    /// resize): its shaders may be older than the reload.
    pub fn set_shaders(&mut self, from: &WaterBindings, shaders: WaterShaders) -> bool {
        if from.made != self.made {
            return false;
        }
        self.pipeline = shaders.pipeline;
        self.group = shaders.group;
        self.caustics_pipeline = shaders.caustics_pipeline;
        self.caustics_group = shaders.caustics_group;
        self.wake = shaders.wake;
        true
    }

    /// Rain prototype: the terrain heights around the camera, when they
    /// changed.
    pub fn upload_rain_ground(&mut self, queue: &wgpu::Queue, ground: &RainGround) {
        let n = (RAIN_GROUND_SIZE * RAIN_GROUND_SIZE) as usize;
        if ground.heights.len() != n || ground.extent.is_nan() || ground.extent <= 0.0 {
            self.rain_area = [0.0; 3];
            return;
        }
        self.rain_area = [ground.origin[0], ground.origin[1], ground.extent];
        if self
            .rain_ground_snapshot
            .as_ref()
            .is_some_and(|old| std::sync::Arc::ptr_eq(old, &ground.heights))
        {
            return;
        }
        self.rain_ground_snapshot = Some(ground.heights.clone());
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.rain_ground,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(ground.heights.as_ref()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(RAIN_GROUND_SIZE * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: RAIN_GROUND_SIZE,
                height: RAIN_GROUND_SIZE,
                depth_or_array_layers: 1,
            },
        );
    }

    /// The footprints' map at `size` texels a side (`trail_textures`).
    pub(crate) fn install_trail(&mut self, made: WetTextures, size: u32) {
        let (target, target_view, read, read_view) = made;
        self.snow_trail_target = target;
        self.snow_trail_target_view = target_view;
        self.snow_trail = read;
        self.snow_trail_view = read_view;
        self.snow_trail_size = size;
    }

    /// Deep snow's base map at `size` texels a side (`wet_textures`), and its
    /// grid points' textures (`points_textures`) with it.
    pub(crate) fn install_base(&mut self, made: SnowBaseTextures, size: u32) {
        let SnowBaseTextures {
            base: made,
            points,
            ground,
            cells,
            pillow,
            bank,
        } = made;
        let (target, target_view, read, read_view) = pillow;
        self.snow_pillow_target = target;
        self.snow_pillow_target_view = target_view;
        self.snow_pillow = read;
        self.snow_pillow_view = read_view;
        let (target, target_view, read, read_view) = bank;
        self.snow_bank_target = target;
        self.snow_bank_target_view = target_view;
        self.snow_bank = read;
        self.snow_bank_view = read_view;
        let (target, target_view, read, read_view) = cells;
        self.snow_cells_target = target;
        self.snow_cells_target_view = target_view;
        self.snow_cells = read;
        self.snow_cells_view = read_view;
        let (target, target_view, read, read_view) = ground;
        self.snow_ground_target = target;
        self.snow_ground_target_view = target_view;
        self.snow_ground = read;
        self.snow_ground_view = read_view;
        let (target, target_view, read, read_view) = points;
        self.snow_points_target = target;
        self.snow_points_target_view = target_view;
        self.snow_points = read;
        self.snow_points_view = read_view;
        let (target, target_view, read, read_view) = made;
        self.snow_base_target = target;
        self.snow_base_target_view = target_view;
        self.snow_base = read;
        self.snow_base_view = read_view;
        self.snow_base_size = size;
    }

    /// The wetness memory at `size` texels a side (`wet_textures`, made by
    /// the renderer under its video memory check), its old one dropped (the
    /// renderer starts its texels again and binds the new views).
    pub(crate) fn install_wet(&mut self, made: WetTextures, size: u32) {
        let (target, target_view, read, read_view) = made;
        self.rain_wet_target = target;
        self.rain_wet_target_view = target_view;
        self.rain_wet = read;
        self.rain_wet_view = read_view;
        self.rain_wet_size = size;
    }

    /// `sea_rows`: the bathymetry texture with the sea grids' and the
    /// spectrum's rows (some 3.9 MB), only while enhanced water is on:
    /// nothing writes them otherwise (`prepare`), and the texel or so of the
    /// texture made in their place reads as that never written, zero.
    pub fn new(device: &wgpu::Device, size: u32, sea_rows: bool) -> Self {
        let textures = std::array::from_fn(|index| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water ripple/foam field"),
                size: wgpu::Extent3d {
                    width: size,
                    height: if index == 0 { size * 2 } else { size },
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        });
        let view = textures[0].create_view(&Default::default());
        let output = textures[1].create_view(&Default::default());
        let ground = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water bathymetry"),
            // the 64 bathymetry rows, then the sea grid's (SEA_GRID wide),
            // then the previous sea grid's, fading out, then the spectrum's
            // maps (water_fft.rs, OCEAN_N wide: per cascade its displacement,
            // its slopes, then its lingering foam), then the sea grid's
            // differences (`sea_diffs`), then the displacement's blurred
            // copies for the mesh (`displacement_mips`), then the grids'
            // ray labels (`SEA_LABEL_ROW`)
            size: if sea_rows {
                wgpu::Extent3d {
                    width: SEA_GRID as u32,
                    height: FAR_ROW + SEA_GRID as u32,
                    depth_or_array_layers: 1,
                }
            } else {
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                }
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // bathymetry: ground, water; sea grid: wave depth, packed
            // shelter (pack_shelter)
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let uniform = crate::gpu_alloc::buffer_init(
            device,
            "water effects",
            bytemuck::bytes_of(&Uniform::zeroed()),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let events = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water interaction events"),
            size: (MAX_WATER_EVENTS * std::mem::size_of::<WaterEvent>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ground_view = ground.create_view(&Default::default());
        let rain_ground = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rain ground heights"),
            size: wgpu::Extent3d {
                width: RAIN_GROUND_SIZE,
                height: RAIN_GROUND_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let rain_ground_view = rain_ground.create_view(&Default::default());
        let (rain_wet_target, rain_wet_target_view, rain_wet, rain_wet_view) = wet_textures(device, RAIN_WET_SIZE);
        // (one texel a side until snow lies: `Renderer` makes them their
        // size while they are drawn: 32 MB the footprints' map, about 90 MB
        // deep snow's, `SnowBaseTextures`)
        let (snow_trail_target, snow_trail_target_view, snow_trail, snow_trail_view) = trail_textures(device, 1);
        let (snow_base_target, snow_base_target_view, snow_base, snow_base_view) = wet_textures(device, 1);
        let (snow_points_target, snow_points_target_view, snow_points, snow_points_view) = points_textures(device, 1, 1);
        let (snow_ground_target, snow_ground_target_view, snow_ground, snow_ground_view) = points_textures(device, 1, 1);
        let (snow_cells_target, snow_cells_target_view, snow_cells, snow_cells_view) = points_textures(device, 1, 1);
        let (snow_pillow_target, snow_pillow_target_view, snow_pillow, snow_pillow_view) = points_textures(device, 1, 1);
        let (snow_bank_target, snow_bank_target_view, snow_bank, snow_bank_view) = points_textures(device, 1, 1);
        let caustics = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("refracted water light"),
            size: wgpu::Extent3d {
                width: 256,
                height: 256,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let caustics_view = caustics.create_view(&Default::default());
        let WaterShaders {
            pipeline,
            group,
            caustics_pipeline,
            caustics_group,
            wake,
        } = WaterShaders::new(device, &uniform, &events, &view, &output, &ground_view);
        Self {
            wake,
            ocean_gpu: None,
            ocean_placeholder: crate::water_ocean_gpu::placeholder(device),
            event_count: 0,
            view,
            caustics_view,
            caustics_pipeline,
            caustics_group,
            textures,
            uniform,
            events,
            ground,
            ground_view,
            rain_ground,
            rain_ground_view,
            rain_ground_snapshot: None,
            rain_area: [0.0; 3],
            rain_wet_target,
            rain_wet_target_view,
            rain_wet,
            rain_wet_view,
            rain_wet_size: RAIN_WET_SIZE,
            snow_trail_target,
            snow_trail_target_view,
            snow_trail,
            snow_trail_view,
            snow_base_target,
            snow_base_target_view,
            snow_base,
            snow_base_view,
            snow_trail_size: 1,
            snow_base_size: 1,
            snow_points_target,
            snow_points_target_view,
            snow_points,
            snow_points_view,
            snow_ground_target,
            snow_ground_target_view,
            snow_ground,
            snow_ground_view,
            snow_cells_target,
            snow_cells_target_view,
            snow_cells,
            snow_cells_view,
            snow_pillow_target,
            snow_pillow_target_view,
            snow_pillow,
            snow_pillow_view,
            snow_bank_target,
            snow_bank_target_view,
            snow_bank,
            snow_bank_view,
            ground_snapshot: None,
            sea_snapshot: None,
            sea_prev_snapshot: None,
            ocean_snapshot: None,
            far_snapshot: None,
            group,
            pipeline,
            size,
            sea_rows,
            origin: Vec2::ZERO,
            last_time: None,
            region: 0,
            flags: 0,
            quality: 0,
            particles: 0,
            crest_mist: 0,
            made: WATER_MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// What this one, just made for a new size or sea (`prepare`), takes
    /// from the one it replaces: what neither sizes. The finer sea maps,
    /// while the sea is on (not made again with their five pipelines; freed
    /// when off), and the weather's textures with their sizes: the rain's
    /// ground heights, the wetness memory, the footprints' map and deep
    /// snow's. Made again, these were back at one texel for the rest of a
    /// frame the renderer had planned at their size (the footprints' pass
    /// drew into a 1x1 target, a validation error that drops the frame), and
    /// the wet and snowy ground was forgotten. Every field is named, so that
    /// one added later is kept or left by choice.
    fn keep_from(&mut self, old: Self, sea_rows: bool) {
        let Self {
            ocean_gpu,
            rain_ground,
            rain_ground_view,
            rain_ground_snapshot,
            rain_area,
            rain_wet_target,
            rain_wet_target_view,
            rain_wet,
            rain_wet_view,
            rain_wet_size,
            snow_trail_target,
            snow_trail_target_view,
            snow_trail,
            snow_trail_view,
            snow_base_target,
            snow_base_target_view,
            snow_base,
            snow_base_view,
            snow_trail_size,
            snow_base_size,
            snow_points_target,
            snow_points_target_view,
            snow_points,
            snow_points_view,
            snow_ground_target,
            snow_ground_target_view,
            snow_ground,
            snow_ground_view,
            snow_cells_target,
            snow_cells_target_view,
            snow_cells,
            snow_cells_view,
            snow_pillow_target,
            snow_pillow_target_view,
            snow_pillow,
            snow_pillow_view,
            snow_bank_target,
            snow_bank_target_view,
            snow_bank,
            snow_bank_view,
            // sized by the resolution or the sea, or the water's own state:
            // made again
            view: _,
            caustics_view: _,
            wake: _,
            ocean_placeholder: _,
            event_count: _,
            caustics_pipeline: _,
            caustics_group: _,
            textures: _,
            uniform: _,
            events: _,
            ground: _,
            ground_view: _,
            ground_snapshot: _,
            sea_snapshot: _,
            sea_prev_snapshot: _,
            ocean_snapshot: _,
            far_snapshot: _,
            group: _,
            pipeline: _,
            size: _,
            sea_rows: _,
            origin: _,
            last_time: _,
            region: _,
            flags: _,
            quality: _,
            particles: _,
            crest_mist: _,
            made: _,
        } = old;
        self.ocean_gpu = ocean_gpu.filter(|_| sea_rows);
        self.rain_ground = rain_ground;
        self.rain_ground_view = rain_ground_view;
        self.rain_ground_snapshot = rain_ground_snapshot;
        self.rain_area = rain_area;
        self.install_wet((rain_wet_target, rain_wet_target_view, rain_wet, rain_wet_view), rain_wet_size);
        self.install_trail(
            (snow_trail_target, snow_trail_target_view, snow_trail, snow_trail_view),
            snow_trail_size,
        );
        self.install_base(
            SnowBaseTextures {
                base: (snow_base_target, snow_base_target_view, snow_base, snow_base_view),
                points: (snow_points_target, snow_points_target_view, snow_points, snow_points_view),
                ground: (snow_ground_target, snow_ground_target_view, snow_ground, snow_ground_view),
                cells: (snow_cells_target, snow_cells_target_view, snow_cells, snow_cells_view),
                pillow: (snow_pillow_target, snow_pillow_target_view, snow_pillow, snow_pillow_view),
                bank: (snow_bank_target, snow_bank_target_view, snow_bank, snow_bank_view),
            },
            snow_base_size,
        );
    }

    /// Whether this frame draws the wind sea's finer maps and they are not
    /// made yet: `install_ocean` takes them. Without them the surface keeps
    /// the CPU's maps, so a full video memory may refuse them.
    pub(crate) fn wants_ocean(&self, settings: WaterEffects, ground: &WaterGround) -> bool {
        self.ocean_gpu.is_none() && uses_fine_ocean(valid_ground(ground), settings.flags(), settings.quality, &ground.ocean)
    }

    /// Install the finer maps, made and checked by the renderer (the frame
    /// groups then take them in place of the placeholder).
    pub(crate) fn install_ocean(&mut self, made: crate::water_ocean_gpu::OceanGpu) {
        self.ocean_gpu = Some(made);
    }

    /// Resize before the renderer checks whether the world can draw. A changed
    /// atlas requires new frame groups even when the fine sea is off.
    pub(crate) fn resize(&mut self, device: &wgpu::Device, settings: WaterEffects, ground: &WaterGround) -> Result<bool, ()> {
        let resolution = if valid_ground(ground) { settings.resolution() } else { 1 };
        let sea_rows = settings.flags() != 0;
        if self.size == resolution && self.sea_rows == sea_rows {
            return Ok(false);
        }
        let (made, refused) = crate::gpu_alloc::scoped(device, || Self::new(device, resolution, sea_rows));
        if refused {
            return Err(());
        }
        let old = std::mem::replace(self, made);
        self.keep_from(old, sea_rows);
        Ok(true)
    }

    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        settings: WaterEffects,
        time: f32,
        eye: Vec2,
        ground: &WaterGround,
        sea: &Sea,
        spray: f32,
        events: &[WaterEvent],
        contacts: &[WaterEvent],
    ) {
        let valid_ground = valid_ground(ground);
        let origin = Vec2::from_array(ground.origin);
        let extent = ground.extent.max(1.0);
        let reset = self.region != ground.region
            || self.last_time.is_none()
            || time < self.last_time.unwrap_or(time)
            || self.origin.distance(origin) >= extent;
        let previous_time = self.last_time.unwrap_or(time);
        let dt = (time - previous_time).clamp(0.0, 1.0 / 30.0);
        let mut packed = [WaterEvent::default(); MAX_WATER_IMPULSES];
        let (n, emitters) = pack_events(events, settings, &mut packed);
        let wakes = packed[..n].iter().filter(|e| matches!(e.params[1], 4.0 | 8.0)).count();
        let regular = n - wakes;
        let c = contacts.len().min(MAX_WATER_EVENTS - n);
        // Compute sees only impulses and obstacles. Fine historical segments
        // follow those ranges, so the coarse simulation never loops over them.
        self.event_count = (n + c) as u32;
        if regular > 0 {
            queue.write_buffer(&self.events, 0, bytemuck::cast_slice(&packed[..regular]));
        }
        if c > 0 {
            queue.write_buffer(
                &self.events,
                (regular * std::mem::size_of::<WaterEvent>()) as u64,
                bytemuck::cast_slice(&contacts[..c]),
            );
        }
        if wakes > 0 {
            queue.write_buffer(
                &self.events,
                ((regular + c) * std::mem::size_of::<WaterEvent>()) as u64,
                bytemuck::cast_slice(&packed[regular..n]),
            );
        }
        let flags = settings.flags();
        // Low reads only the CPU's maps: nothing is uploaded for it, and the
        // finer maps are not made before they are drawn (`wants_ocean`)
        let uses_fine = uses_fine_ocean(valid_ground, flags, settings.quality, &ground.ocean);
        if let Some(ocean) = &mut self.ocean_gpu {
            if uses_fine {
                ocean.prepare(queue, &ground.ocean);
            } else {
                ocean.ready = false;
            }
        }
        let u = Uniform {
            area: [origin.x, origin.y, extent, self.size as f32 / extent],
            previous: [
                self.origin.x,
                self.origin.y,
                if reset {
                    1.0
                } else if (self.flags ^ flags) & 6 != 0 {
                    2.0
                } else {
                    0.0
                },
                dt,
            ],
            clock: {
                let cell = 32.0 / self.size as f32;
                let fine_origin = (eye / cell).floor() * cell - Vec2::splat(16.0);
                [time, previous_time, fine_origin.x, fine_origin.y]
            },
            counts: [
                regular as u32,
                c as u32,
                if valid_ground { flags } else { 0 },
                settings.quality.min(3) as u32,
            ],
            sea_area: [
                ground.sea_origin[0],
                ground.sea_origin[1],
                ground.sea_extent.max(1.0),
                crate::water_sea::caustic_focus(sea.frame[3], sea.look[1]),
            ],
            sea: *sea,
            fine: [
                if self.ocean_gpu.as_ref().is_some_and(|o| o.ready) {
                    1.0
                } else {
                    0.0
                },
                crate::water_fft::OCEAN_TILES[1],
                crate::water_fft::FINE_TILE,
                // (a bindless slot, exact as a float)
                settings.foam_texture as f32,
            ],
            wet: settings.wet_look(),
            far: [
                ground.far.origin[0],
                ground.far.origin[1],
                if ground.far.is_empty() { 0.0 } else { FAR_EXTENT },
                ground.far.blend.clamp(0.0, 1.0),
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
        if valid_ground
            && flags != 0
            && self
                .ground_snapshot
                .as_ref()
                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &ground.heights))
        {
            self.ground_snapshot = Some(ground.heights.clone());
            let texels: Vec<[f32; 4]> = ground.heights.iter().map(|&[g, w]| [g, w, 0.0, 0.0]).collect();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(WATER_GROUND_SIZE * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: WATER_GROUND_SIZE,
                    height: WATER_GROUND_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
        // (the ray labels hold both grids': made again with either)
        let mut labels_due = false;
        if flags != 0
            && ground.sea.len() == SEA_GRID * SEA_GRID
            && self
                .sea_snapshot
                .as_ref()
                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &ground.sea))
        {
            self.sea_snapshot = Some(ground.sea.clone());
            labels_due = true;
            let texels: Vec<[f32; 4]> = ground
                .sea
                .iter()
                .map(|&[depth, calm, clear, travel, reach, chop, _, _]| {
                    [depth, pack_shelter(calm, clear), travel, pack_exposure(reach, chop)]
                })
                .collect();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: WATER_GROUND_SIZE,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SEA_GRID as u32 * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: SEA_GRID as u32,
                    height: SEA_GRID as u32,
                    depth_or_array_layers: 1,
                },
            );
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: SEA_DIFF_ROW,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&sea_diffs(&ground.sea)),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SEA_GRID as u32 * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: SEA_GRID as u32,
                    height: SEA_GRID as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        if flags != 0
            && self
                .sea_prev_snapshot
                .as_ref()
                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &ground.sea_prev))
        {
            self.sea_prev_snapshot = Some(ground.sea_prev.clone());
            labels_due = true;
            // (none: the new grid's own values, so the fade changes nothing)
            let texels: Vec<[f32; 4]> = if ground.sea_prev.len() == SEA_GRID * SEA_GRID {
                ground
                    .sea_prev
                    .iter()
                    .map(|&[depth, calm, clear, offset, reach, chop, _, _]| {
                        [offset, pack_exposure(reach, chop), depth, pack_shelter(calm, clear)]
                    })
                    .collect()
            } else {
                ground
                    .sea
                    .iter()
                    .map(|c| [c[3], pack_exposure(c[4], c[5]), c[0], pack_shelter(c[1], c[2])])
                    .collect()
            };
            if texels.len() == SEA_GRID * SEA_GRID {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.ground,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: WATER_GROUND_SIZE + SEA_GRID as u32,
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(&texels),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(SEA_GRID as u32 * 16),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: SEA_GRID as u32,
                        height: SEA_GRID as u32,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        if labels_due && ground.sea.len() == SEA_GRID * SEA_GRID {
            // the new grid's ray label and seam, beside the previous one's
            // (none: the new grid's again, so the fade changes nothing)
            let prev = if ground.sea_prev.len() == SEA_GRID * SEA_GRID {
                &ground.sea_prev
            } else {
                &ground.sea
            };
            let texels: Vec<[f32; 4]> = ground.sea.iter().zip(prev.iter()).map(|(c, p)| [c[6], p[6], c[7], p[7]]).collect();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: SEA_LABEL_ROW,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SEA_GRID as u32 * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: SEA_GRID as u32,
                    height: SEA_GRID as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        if flags != 0
            && !ground.far.is_empty()
            && self.far_snapshot.as_ref().is_none_or(|[now, prev]| {
                !std::sync::Arc::ptr_eq(now, &ground.far.cells) || !std::sync::Arc::ptr_eq(prev, &ground.far.prev)
            })
        {
            self.far_snapshot = Some([ground.far.cells.clone(), ground.far.prev.clone()]);
            // (none before it: its own values, so the fade changes nothing)
            let prev = if ground.far.prev.len() == ground.far.cells.len() {
                &ground.far.prev
            } else {
                &ground.far.cells
            };
            let texels: Vec<[f32; 4]> = ground
                .far
                .cells
                .iter()
                .zip(prev.iter())
                .map(|(c, p)| [c[0], pack_exposure(c[1], c[2]), p[0], pack_exposure(p[1], p[2])])
                .collect();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: FAR_ROW, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SEA_GRID as u32 * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: SEA_GRID as u32,
                    height: SEA_GRID as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        if flags != 0
            && ground.ocean.texels.len() == OCEAN_ROWS as usize * crate::water_fft::OCEAN_N
            && self
                .ocean_snapshot
                .as_ref()
                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &ground.ocean))
        {
            self.ocean_snapshot = Some(ground.ocean.clone());
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.ground,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: OCEAN_ROW, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&ground.ocean.texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(crate::water_fft::OCEAN_N as u32 * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: crate::water_fft::OCEAN_N as u32,
                    height: OCEAN_ROWS,
                    depth_or_array_layers: 1,
                },
            );
            if ground.ocean.mips.len() == ALL_MIP_ROWS as usize * crate::water_fft::OCEAN_N {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.ground,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: OCEAN_MIP_ROW,
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(&ground.ocean.mips),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(crate::water_fft::OCEAN_N as u32 * 16),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: crate::water_fft::OCEAN_N as u32,
                        height: ALL_MIP_ROWS,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        self.particles = if flags & 0xc0 != 0 {
            // (whole events only: a cut through one drew part of a splash)
            let per = settings.particle_count().max(1);
            (emitters as u32 * per).min(settings.particle_budget / per * per)
        } else {
            0
        };
        self.crest_mist = crest_mist(sea, spray, settings.quality, valid_ground && flags & 0xc0 != 0);
        self.flags = if valid_ground { flags } else { 0 };
        self.quality = settings.quality.min(3);
        self.region = ground.region;
        self.origin = origin;
        self.last_time = Some(time);
    }

    /// The wind sea's finer maps (frame group binding 45), or their
    /// placeholder before the waves were first on.
    pub fn ocean_view(&self) -> &wgpu::TextureView {
        self.ocean_gpu.as_ref().map_or(&self.ocean_placeholder, |o| &o.view)
    }

    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(ocean) = &self.ocean_gpu {
            ocean.encode(encoder);
        }
        if self.flags & 32 != 0 {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("refracted water light"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.caustics_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.caustics_pipeline);
            pass.set_bind_group(0, &self.caustics_group, &[]);
            let n = [96, 160, 224, 256][self.quality as usize];
            pass.draw(0..6, 0..n * n * 3);
        }
        if self.size == 1 {
            return;
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water ripples and foam"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups(self.size.div_ceil(8), self.size.div_ceil(8), 1);
        }
        self.wake.encode(
            encoder,
            &self.view,
            self.size,
            if self.flags & 16 != 0 { self.event_count } else { 0 },
        );
        encoder.copy_texture_to_texture(
            self.textures[1].as_image_copy(),
            self.textures[0].as_image_copy(),
            wgpu::Extent3d {
                width: self.size,
                height: self.size,
                depth_or_array_layers: 1,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fine_ocean_requires_drawable_gpu_detail() {
        use super::uses_fine_ocean;
        use crate::water_fft::{FINE_N, FineSpectrum, OceanMaps};
        use std::sync::Arc;

        let mut maps = OceanMaps::default();
        assert!(!uses_fine_ocean(true, 1, 1, &maps));
        maps.fine = Some(Arc::new(FineSpectrum::default()));
        assert!(!uses_fine_ocean(true, 1, 1, &maps));
        maps.fine = Some(Arc::new(FineSpectrum {
            texels: vec![[0.0; 4]; 2 * FINE_N * FINE_N],
        }));
        assert!(!uses_fine_ocean(true, 1, 0, &maps));
        assert!(!uses_fine_ocean(true, 2, 1, &maps));
        assert!(!uses_fine_ocean(false, 1, 1, &maps));
        assert!(uses_fine_ocean(true, 1, 1, &maps));
        assert!(uses_fine_ocean(true, 1, 3, &maps));
    }

    /// The differences read bilinearly are the grid's own, differenced two
    /// cells either side, read bilinearly (`water_fx_sea_at`'s fast way).
    #[test]
    fn the_sea_grid_s_differences_match_reading_it_two_cells_either_side() {
        use super::{SEA_EXTENT, SEA_GRID, bilinear, sea_diffs};
        use glam::Vec2;
        let n = SEA_GRID;
        let sea: Vec<[f32; 8]> = (0..n * n)
            .map(|k| {
                let (x, y) = ((k % n) as f32, (k / n) as f32);
                [
                    (x * 0.37).sin() * 5.0 + y * 0.1,
                    0.0,
                    0.0,
                    (y * 0.21).cos() * 3.0 + x * x * 0.01,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                ]
            })
            .collect();
        let diffs = sea_diffs(&sea);
        let origin = [-100.0, 40.0];
        let h = SEA_EXTENT / 64.0;
        for p in [Vec2::new(10.3, 300.7), Vec2::new(-60.0, 100.0), Vec2::new(311.9, 371.2)] {
            let read = |q: Vec2| bilinear(&sea, n, origin, SEA_EXTENT, q).expect("inside");
            let (e, w, north, south) = (
                read(p + Vec2::X * h),
                read(p - Vec2::X * h),
                read(p + Vec2::Y * h),
                read(p - Vec2::Y * h),
            );
            let want = [e[0] - w[0], north[0] - south[0], e[3] - w[3], north[3] - south[3]];
            let got = bilinear(&diffs, n, origin, SEA_EXTENT, p).expect("inside");
            for k in 0..4 {
                assert!((got[k] - want[k]).abs() < 1e-3, "{p} {k}: {} {}", got[k], want[k]);
            }
        }
    }

    #[test]
    fn the_shine_s_default_is_halfway_to_radiance_s_and_its_top_radiance_s() {
        assert_eq!(super::wet_shine_stage(0.0), 0.0);
        assert_eq!(super::wet_shine_stage(1.0), 1.5, "100 %: halfway");
        assert_eq!(super::wet_shine_stage(2.0), 2.0, "200 %: Radiance's");
        assert!(
            (super::wet_shine_stage(2.0 / 3.0) - 1.0).abs() < 1e-6,
            "this viewer's own at two thirds"
        );
        assert_eq!(super::WaterEffects::default().wet_look()[1], 1.5);
    }

    use super::*;

    #[test]
    fn the_crests_fuzz_needs_a_breeze_and_the_spray() {
        let mut sea = Sea::default();
        sea.wind[2] = 14.0;
        assert_eq!(crest_mist(&sea, 1.0, 3, true), CREST_MIST);
        assert_eq!(crest_mist(&sea, 2.0, 3, true), 2 * CREST_MIST);
        assert!(crest_mist(&sea, 1.0, 0, true) < CREST_MIST);
        assert_eq!(crest_mist(&sea, 0.0, 3, true), 0);
        assert_eq!(crest_mist(&sea, f32::NAN, 3, true), 0);
        assert_eq!(crest_mist(&sea, 1.0, 3, false), 0);
        sea.wind[2] = 6.0;
        assert_eq!(crest_mist(&sea, 1.0, 3, true), 0);
    }

    /// Two branches that each take the next free slot merge without a
    /// conflict, and the frame's layout is then refused as the viewer starts,
    /// which draws no world and says the video memory is full
    /// (`layer_direct_tex` and `water_fine`, both 36, 2026-12-02; deep snow's
    /// `snow_base` in env.wgsl and `water_fine`, both 39, 2026-12-08). The
    /// scene's shaders are read together for the frame group (0), which they
    /// share; their other groups are each pipeline's own.
    #[test]
    fn the_shared_shader_gives_each_slot_to_one_resource() {
        let mut seen = std::collections::HashMap::new();
        let sources = [
            ("common.wgsl", crate::common_wgsl()),
            ("env.wgsl", crate::env_wgsl()),
            ("object.wgsl", crate::object_wgsl()),
        ];
        for (file, source) in sources {
            for line in source.lines() {
                let line = line.trim_start();
                let shared = file == "common.wgsl" || line.starts_with("@group(0)");
                if !line.starts_with("@group(") || !shared {
                    continue;
                }
                let Some((slot, rest)) = line.split_once(" var") else { continue };
                let name = rest.split(':').next().unwrap_or(rest).trim().to_owned();
                if let Some((first, at)) = seen.insert(slot.to_owned(), (name.clone(), file))
                    && first != name
                {
                    panic!("{slot} is both {first} ({at}) and {name} ({file})");
                }
            }
        }
        assert!(seen.len() > 20, "the bindings were not read: {}", seen.len());
    }

    #[test]
    fn the_swash_runs_up_a_beach_but_not_a_wall_nor_far_inland_nor_over_a_ridge() {
        // 64 cells of 2 m, the water at 20 m, the sea toward -x, the waves
        // running +x
        let ground = |height: fn(f32) -> f32| WaterGround {
            origin: [0.0; 2],
            extent: 128.0,
            heights: (0..4096)
                .map(|i| [20.0 + height(((i % 64) as f32 + 0.5) * 2.0), 20.0])
                .collect::<Vec<_>>()
                .into(),
            ..Default::default()
        };
        let wave = Vec2::X * 0.1;
        let at = |g: &WaterGround, x: f32| g.runup(Vec2::new(x, 64.0), wave);
        // a beach rising 1 in 20 from x = 40
        let beach = ground(|x| (x - 40.0) * 0.05);
        assert!(at(&beach, 46.0) > 0.99, "near the water: {}", at(&beach, 46.0));
        assert!(at(&beach, 38.0) > 0.99, "in the water: {}", at(&beach, 38.0));
        let mid = at(&beach, 52.0);
        assert!(mid > 0.0 && mid < 1.0, "fading 12 m up: {mid}");
        assert_eq!(at(&beach, 60.0), 0.0, "20 m up the beach");
        // flat ground a little over the water, past the swash's run
        assert_eq!(at(&ground(|x| if x < 40.0 { -1.0 } else { 0.2 }), 70.0), 0.0);
        // a sheer wall from the water
        assert_eq!(at(&ground(|x| (x - 40.0).max(-1.0) * 2.0), 40.5), 0.0, "up a wall");
        // low ground behind a ridge 2 m high
        let ridge = ground(|x| match x {
            x if x < 40.0 => -1.0,
            x if x < 46.0 => 2.0,
            _ => 0.2,
        });
        assert_eq!(at(&ridge, 50.0), 0.0, "behind a ridge");
    }

    /// A grid whose waves come later than the old one's: what is read half
    /// way is the sum of the two grids' waves, not a wave between them.
    #[test]
    fn the_sea_grids_waves_crossfade_where_they_differ() {
        let cell = |travel: f32| [20.0, 1.0, 6.0, travel, 1.0, 1.0, 0.0, 0.0];
        let grid = |travel: f32| -> std::sync::Arc<[[f32; 8]]> { vec![cell(travel); SEA_GRID * SEA_GRID].into() };
        let ground = WaterGround {
            sea: grid(37.0),
            sea_prev: grid(0.0),
            sea_extent: SEA_EXTENT,
            ..Default::default()
        };
        let xy = Vec2::splat(200.0);
        let read = |blend: f32| {
            let mut sea = Sea::default();
            sea.shore[0] = blend;
            let s = ground.sea_point(xy, &sea, 20.0).swell.expect("swell");
            (s.phase + s.turn, s.fade, s.wave)
        };
        let ((old, one, _), (new, all, _)) = (read(0.0), read(1.0));
        assert!((one - 1.0).abs() < 1e-5 && (all - 1.0).abs() < 1e-5);
        for b in [0.25, 0.5, 0.75] {
            let (phase, fade, wave) = read(b);
            for i in 0..8 {
                let t = i as f32 * 0.8;
                let sum = (1.0 - b) * (old - t).sin() + b * (new - t).sin();
                assert!((sum - fade * (phase - t).sin()).abs() < 2e-3, "b {b}");
            }
            assert!(wave.length() > 0.0);
        }
    }

    /// Past the sea grid the waves go by the far sea: they end at a shore
    /// there, without a step at the grid's edge, nor a swash.
    #[test]
    fn the_waves_past_the_sea_grid_end_at_the_far_sea_s_shores() {
        let cell = [20.0, 1.0, 6.0, 0.0, 1.0, 1.0, 0.0, 0.0];
        // land from x = 640 on, a slope up to it from 576
        let far: Vec<[f32; 3]> = (0..SEA_GRID * SEA_GRID)
            .map(|i| {
                let x = -768.0 + ((i % SEA_GRID) as f32 + 0.5) * 16.0;
                [((640.0 - x) * 0.3).clamp(-LAND_DEPTH, OPEN_DEPTH), 0.5, 0.5]
            })
            .collect();
        let mut ground = WaterGround {
            sea: vec![cell; SEA_GRID * SEA_GRID].into(),
            sea_extent: SEA_EXTENT,
            far: FarSea {
                cells: far.into(),
                origin: [-768.0; 2],
                blend: 1.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut sea = Sea::default();
        sea.shore[0] = 1.0;
        let at = |g: &WaterGround, x: f32| g.sea_point(Vec2::new(x, 256.0), &sea, 20.0);
        let exposed = |p: &SeaPoint| p.swell.as_ref().expect("swell").shadow;
        assert_eq!(exposed(&at(&ground, 511.0)), 1.0, "the grid's own");
        let edge = at(&ground, 513.0);
        assert!((edge.depth - 20.0).abs() < 0.1 && exposed(&edge) > 0.95, "no step");
        assert!((exposed(&at(&ground, 550.0)) - 0.5).abs() < 0.01, "the far sea's");
        let land = at(&ground, 700.0);
        assert!(land.depth < 0.0 && land.runup == 0.0, "{} {}", land.depth, land.runup);
        // (in the shallows before it the waves end without breaking)
        let shallows = at(&ground, 632.0);
        assert!(shallows.depth > 0.5 && shallows.far == 1.0 && at(&ground, 511.0).far == 0.0);
        assert_eq!(at(&ground, 3000.0).depth, OPEN_DEPTH, "open past it");
        // half faded in, half way
        ground.far.prev = vec![OPEN_SEA; SEA_GRID * SEA_GRID].into();
        ground.far.blend = 0.5;
        assert!((exposed(&at(&ground, 550.0)) - 0.75).abs() < 0.01);
        // without one, open sea as it was
        ground.far = FarSea::default();
        assert_eq!(at(&ground, 700.0).depth, OPEN_DEPTH);
        assert_eq!(at(&ground, 700.0).far, 0.0);
    }

    #[test]
    fn camera_waterline_follows_crests_and_troughs_and_respects_flat_modes() {
        let ground = WaterGround {
            origin: [0.0; 2],
            extent: 256.0,
            heights: vec![[0.0, 20.0]; 4096].into(),
            ..Default::default()
        };
        let xy = Vec2::new(43.0, 118.0);
        for quality in 0..4 {
            let settings = WaterEffects {
                quality,
                ..Default::default()
            };
            let levels: Vec<_> = (0..200)
                .map(|i| ground.camera_level(xy, i as f32 * 0.1, settings, &Sea::default(), 99.0))
                .collect();
            assert!(
                levels.iter().any(|level| *level > 20.15),
                "crests must submerge a camera above native water"
            );
            assert!(
                levels.iter().any(|level| *level < 19.85),
                "troughs must uncover a camera below native water"
            );
            for flat in [
                WaterEffects {
                    enabled: false,
                    ..settings
                },
                WaterEffects { waves: false, ..settings },
            ] {
                assert_eq!(ground.camera_level(xy, 7.3, flat, &Sea::default(), 99.0), 20.0);
            }
        }
        assert_eq!(
            WaterGround::default().camera_level(xy, 7.3, WaterEffects::default(), &Sea::default(), 20.0),
            20.0
        );
        let shallow = WaterGround {
            heights: vec![[19.95, 20.0]; 4096].into(),
            ..ground
        };
        assert_eq!(shallow.camera_level(xy, 7.3, WaterEffects::default(), &Sea::default(), 20.0), 20.0);
    }

    /// Made again for the ground's size (the first frame in a region) or
    /// the sea, the water keeps the weather's maps at the size the renderer
    /// made them: its frame was planned for them (`keep_from`).
    #[test]
    fn the_weather_maps_outlive_the_water_made_again() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        // as the renderer starts it, then the maps snow makes
        let mut gpu = WaterGpu::new(&device, 1, false);
        gpu.install_trail(trail_textures(&device, SNOW_TRAIL_SIZE), SNOW_TRAIL_SIZE);
        gpu.install_base(SnowBaseTextures::new(&device, true), SNOW_BASE_SIZE);
        let wet = RAIN_WET_SIZE * 2;
        gpu.install_wet(wet_textures(&device, wet), wet);
        let ground = WaterGround {
            region: 1,
            origin: [-80.0; 2],
            extent: 160.0,
            heights: vec![[0.0, 20.0]; 4096].into(),
            ..Default::default()
        };
        let settings = WaterEffects::default();
        assert_ne!(settings.resolution(), 1);
        assert_eq!(gpu.resize(&device, settings, &ground), Ok(true));
        assert_eq!(gpu.resize(&device, settings, &ground), Ok(false));
        gpu.prepare(&queue, settings, 10.0, Vec2::ZERO, &ground, &Sea::default(), 1.0, &[], &[]);
        assert_eq!(gpu.size, settings.resolution(), "made again");
        assert_eq!(gpu.snow_trail_size, SNOW_TRAIL_SIZE);
        assert_eq!(gpu.snow_trail.width(), SNOW_TRAIL_SIZE);
        assert_eq!(gpu.snow_trail_target.width(), SNOW_TRAIL_SIZE);
        assert_eq!(gpu.snow_base_size, SNOW_BASE_SIZE);
        assert_eq!(gpu.snow_base.width(), SNOW_BASE_SIZE);
        assert_eq!(gpu.snow_points.width(), SNOW_POINTS_WIDE);
        assert_eq!(gpu.rain_wet_size, wet);
        assert_eq!(gpu.rain_wet.width(), wet);
    }

    #[test]
    fn furrow_atlas_has_a_trough_and_outgoing_shoulders_without_particles_or_foam() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut gpu = WaterGpu::new(&device, 256, true);
        let mut settings = WaterEffects {
            waves: false,
            shore_foam: false,
            contact_foam: false,
            crest_foam: false,
            caustics: false,
            splashes: false,
            bubbles: false,
            ..Default::default()
        };
        let ground = WaterGround {
            region: 1,
            origin: [-80.0; 2],
            extent: 160.0,
            heights: vec![[0.0, 20.0]; 4096].into(),
            ..Default::default()
        };
        let mut events: Vec<_> = (0..25)
            .map(|i| {
                let age = i as f32 * 0.08;
                WaterEvent {
                    position: [-age * 1.5, 0.0, 19.94, 10.0 - age],
                    motion: [1.5, 0.0, 0.0, 0.3],
                    params: [0.35, 4.0, 20.0, 0.12],
                }
            })
            .collect();
        events.push(WaterEvent {
            position: [4.0, 0.0, 20.0, 9.8],
            motion: [0.0, 0.0, -2.0, 0.3],
            params: [0.07, 8.0, 20.0, 0.0],
        });
        events.push(WaterEvent {
            position: [4.0, 4.0, 20.0, 9.8],
            motion: [0.0, 0.0, -2.0, 0.3],
            params: [0.07, 8.0, 20.0, 1.0],
        });
        // Read the production atlas as f32 on the GPU, avoiding a second Rust
        // implementation of the wake or assumptions about half-float storage.
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("furrow atlas regression probe"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
@group(0) @binding(0) var atlas:texture_2d<f32>;
@group(0) @binding(1) var<storage,read_write> result:array<vec4<f32>>;
@compute @workgroup_size(8,8)
fn probe(@builtin(global_invocation_id) id:vec3<u32>) {
    result[id.y*256u+id.x]=textureLoad(atlas,vec2<i32>(id.xy)+vec2<i32>(0,256),0);
}"#
                .into(),
            ),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let bytes = 256 * 256 * 16;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(bytes),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&gpu.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        for (enabled, bed, level) in [(true, 0.0, 20.0), (false, 0.0, 20.0), (true, 21.0, 20.0), (true, 0.0, 22.0)] {
            let ground = WaterGround {
                heights: vec![[bed, level]; 4096].into(),
                ..ground.clone()
            };
            settings.interactions = enabled;
            settings.shore_foam = !enabled; // Keep the same atlas allocation while disabling interactions.
            gpu.resize(&device, settings, &ground).expect("water atlas");
            gpu.prepare(&queue, settings, 10.0, Vec2::ZERO, &ground, &Sea::default(), 1.0, &events, &[]);
            assert_eq!(gpu.particles, 0);
            let mut encoder = device.create_command_encoder(&Default::default());
            gpu.encode(&mut encoder);
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(32, 32, 1);
            }
            encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
            queue.submit([encoder.finish()]);
            readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("atlas readback"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
            let mapped = readback.get_mapped_range(..).expect("mapped atlas");
            let samples = crate::readback::f32x4s(&mapped);
            assert!(samples.iter().flatten().all(|v| v.is_finite()));
            if enabled && bed == 0.0 && level == 20.0 {
                let at = |x: f32, y: f32| samples[((y + 16.0) * 8.0) as usize * 256 + ((x + 16.0) * 8.0) as usize];
                assert!(
                    at(4.0, 0.125)[2] > 0.005,
                    "a small vertical hand/head strike has its own expanding ring"
                );
                assert!(
                    at(4.0, 4.125)[2] > 0.003 && at(4.0, 4.125)[2] < at(4.0, 0.125)[2] * 0.8,
                    "a footfall makes a shallower local ring, not a large water-entry wave"
                );
                assert!(at(-0.25, 0.0)[2] < -0.02, "a real depression behind the body: {:?}", at(-0.25, 0.0));
                assert!(at(-0.5, 0.5)[2] > 0.004, "raised shoulder: {:?}", at(-0.5, 0.5));
                assert!(at(-1.5, 1.0)[2] > 0.001, "older waves spread outward");
                assert!(at(-0.5, 0.25)[1] > 0.01, "normal tilts up the side of the furrow");
                assert!(
                    samples.iter().all(|p| p[2].abs() < 0.2 && p[3] == 0.0),
                    "bounded displacement, independently disabled foam"
                );
            } else {
                assert!(
                    samples.iter().flatten().all(|v| *v == 0.0),
                    "disabled interactions, dry ground and another water level cannot retain a furrow"
                );
            }
            drop(mapped);
            readback.unmap();
        }
        // a fresh gale's sea, anchored away from the origin, an epoch behind,
        // read at 64 points four times (each quality)
        const PROBES: u32 = 256;
        let mut driver = crate::water_sea::SeaDriver::default();
        driver.advance(3.0, Vec2::new(4.0, 1.0), Vec2::new(-30.0, 12.0));
        let sea = driver.advance(5.0, Vec2::new(14.0, 6.0), Vec2::new(-28.0, 13.0));
        let sea_buffer = crate::gpu_alloc::buffer_init(&device, "sea", bytemuck::bytes_of(&sea), wgpu::BufferUsages::UNIFORM);
        let source = format!(
            "{}\n{}",
            crate::water_spectrum_wgsl(),
            r#"
@group(0) @binding(0) var<storage,read_write> result:array<vec4<f32>>;
@group(0) @binding(1) var<uniform> sea:WaterSea;
@compute @workgroup_size(1)
fn probe(@builtin(global_invocation_id) id:vec3<u32>) {
    let query=id.x/4u; let quality=id.x%4u;
    let xy=vec2<f32>(f32(query)*13.7-20.0,f32(query)*2.3);
    let time=7.3+f32(query)*0.4;
    let depth=array<f32,5>(0.2,1.6,6.0,-0.25,1.2)[query%5u];
    // a beach, a flat, a shoal's flank, the sand above the still water
    // (the swash, its backwash's sheet) and the foot of a rock face
    let slope=array<vec2<f32>,5>(vec2<f32>(0.08,0.0),vec2<f32>(0.0),vec2<f32>(0.02,-0.015),vec2<f32>(0.06,0.02),vec2<f32>(-0.7,0.2))[query%5u];
    var at:WaterSeaAt;
    at.depth=depth;at.slope=slope;at.bed=depth;at.runup=1.0;
    at.far=array<f32,4>(0.0,0.0,0.4,1.0)[query%4u];
    at.shelter=array<f32,2>(1.0,0.4)[query%2u];
    at.cap=array<f32,3>(1.0,0.7,0.2)[query%3u];
    // a refracted swell: its phase at xy, wave vector and shadow
    at.phase=f32(query)*0.77;
    at.wave=array<vec2<f32>,3>(vec2<f32>(0.07,0.02),vec2<f32>(-0.05,0.11),vec2<f32>(0.2,-0.03))[query%3u];
    // (where the swell does not reach, a lake: the wind sea's own wave)
    at.shadow=array<f32,4>(1.0,0.5,0.0,0.05)[query%4u];
    at.lake=water_lake_share(at.shadow);
    at.turn=f32(query%3u)*1.3;at.fade=1.0-0.3*f32(query%4u);
    at.chop=array<f32,3>(1.0,0.6,0.3)[query%3u];
    // its ray label's offset and seam (the sets along its rays)
    at.along=array<f32,3>(0.0,12.5,-30.0)[query%3u];
    at.seam=array<f32,2>(0.0,0.4)[query%2u];
    var here=at;
    var p=xy;
    for(var i=0u;i<3u;i++){here.phase=at.phase+dot(at.wave,p-xy);p=xy-water_sea(p,time,quality,sea,here,water_ocean_none(),0.0).offset.xy;}
    here.phase=at.phase+dot(at.wave,p-xy);
    result[id.x]=vec4<f32>(20.0+water_sea(p,time,quality,sea,here,water_ocean_none(),0.0).offset.z,0.0,0.0,0.0);
}
"#
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("CPU contact / rendered swell agreement"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: sea_buffer.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(PROBES, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, u64::from(PROBES) * 16);
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, ..u64::from(PROBES) * 16, |r| r.expect("swell readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
        let mapped = readback.get_mapped_range(..u64::from(PROBES) * 16).expect("mapped swell");
        let samples = crate::readback::f32x4s(&mapped);
        for (index, sample) in samples.iter().enumerate() {
            let query = index / 4;
            let quality = (index % 4) as u8;
            let xy = Vec2::new(query as f32 * 13.7 - 20.0, query as f32 * 2.3);
            let time = 7.3 + query as f32 * 0.4;
            let ground = 20.0 - [0.2, 1.6, 6.0, -0.25, 1.2][query % 5];
            let settings = WaterEffects {
                quality,
                ..Default::default()
            };
            let at = SeaPoint {
                depth: 20.0 - ground,
                slope: [
                    Vec2::new(0.08, 0.0),
                    Vec2::ZERO,
                    Vec2::new(0.02, -0.015),
                    Vec2::new(0.06, 0.02),
                    Vec2::new(-0.7, 0.2),
                ][query % 5],
                shelter: [1.0, 0.4][query % 2],
                cap: [1.0, 0.7, 0.2][query % 3],
                swell: Some(SwellPoint {
                    phase: query as f32 * 0.77,
                    wave: [Vec2::new(0.07, 0.02), Vec2::new(-0.05, 0.11), Vec2::new(0.2, -0.03)][query % 3],
                    shadow: [1.0, 0.5, 0.0, 0.05][query % 4],
                    chop: [1.0, 0.6, 0.3][query % 3],
                    lake: crate::water_sea::lake_share([1.0, 0.5, 0.0, 0.05][query % 4]),
                    turn: (query % 3) as f32 * 1.3,
                    fade: 1.0 - 0.3 * (query % 4) as f32,
                    along: [0.0, 12.5, -30.0][query % 3],
                    seam: [0.0, 0.4][query % 2],
                }),
                ocean: None,
                bed: 20.0 - ground,
                runup: 1.0,
                far: [0.0, 0.0, 0.4, 1.0][query % 4],
            };
            let cpu = surface_level(xy, time, settings, &sea, 20.0, &at);
            assert!(
                (cpu - sample[0]).abs() < 0.0003,
                "CPU contact must meet rendered water: {cpu} vs {}",
                sample[0]
            );
            assert_eq!(
                surface_level(xy, time, WaterEffects { waves: false, ..settings }, &sea, 20.0, &at),
                20.0
            );
        }
        drop(mapped);
        readback.unmap();
    }
    #[test]
    fn the_water_keeps_its_share_of_particles_in_a_region_full_of_them() {
        assert_eq!(water_particle_budget(8192, 100), 8092);
        // a region at the limit: the water still has its share, steady
        assert_eq!(water_particle_budget(8192, 8192), WATER_PARTICLE_FLOOR);
        assert_eq!(water_particle_budget(8192, 8180), WATER_PARTICLE_FLOOR);
        // never past the limit itself
        assert_eq!(water_particle_budget(500, 500), 500);
    }

    #[test]
    fn entry_sheets_and_surface_fans_are_in_the_particle_prefix_but_rings_are_not() {
        let events: Vec<_> = [6.0, 5.0, 1.0, 0.0, 7.0]
            .into_iter()
            .map(|kind| WaterEvent {
                params: [0.2, kind, 20.0, 0.0],
                ..Default::default()
            })
            .collect();
        let mut packed = [WaterEvent::default(); 5];
        assert_eq!(pack_events(&events, WaterEffects::default(), &mut packed), (5, 4));
        assert!(packed[..4].iter().all(|e| e.params[1] != 6.0));
        let settings = WaterEffects {
            splashes: false,
            ..Default::default()
        };
        assert_eq!(pack_events(&events, settings, &mut packed), (5, 1));
        assert_eq!(packed[0].params[1], 1.0);
    }

    #[test]
    fn effects_disable_independently_and_bound_work() {
        let mut s = WaterEffects::default();
        assert_eq!(s.flags(), 2047);
        s.bubbles = false;
        assert_eq!(s.flags(), 1919);
        s.quality = 255;
        assert_eq!(s.resolution(), 512);
        s.enabled = false;
        assert_eq!(s.flags(), 0);
        assert_eq!(s.resolution(), 1);
    }

    #[test]
    fn only_enabled_particle_emitters_occupy_the_draw_prefix() {
        let event = |kind, time| WaterEvent {
            params: [0.2, kind, 0.0, 0.0],
            position: [0.0, 0.0, 0.0, time],
            ..Default::default()
        };
        let events = [event(0.0, 1.0), event(3.0, 2.0), event(1.0, 3.0), event(3.0, 4.0)];
        let mut packed = [WaterEvent::default(); 4];
        let mut settings = WaterEffects::default();
        assert_eq!(pack_events(&events, settings, &mut packed), (4, 2));
        assert_eq!([packed[0].position[3], packed[1].position[3]], [3.0, 1.0]);
        settings.bubbles = false;
        assert_eq!(pack_events(&events, settings, &mut packed), (4, 1));
        assert_eq!(packed[0].params[1], 0.0);
        settings.splashes = false;
        assert_eq!(pack_events(&events, settings, &mut packed), (4, 0));
        assert_eq!(pack_events(&events, WaterEffects::default(), &mut packed[..2]), (2, 1));
        assert_eq!(packed[0].position[3], 3.0);
    }
}
