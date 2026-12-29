//! AURORA_DEMO_NEON_ROOM=1: a closed room on the open patch at (100, 100)
//! that shows the traced global illumination (AURORA_RT_GI=1) against the
//! Legacy Viewer's light:
//! - a wide doorway in its south wall lets the sky in: its light bounces
//!   into the room, whose far corners stay in the shade of the roof (the
//!   probes' sight of the sky);
//! - its north wall is red: the floor and the sphere near it take its
//!   colour;
//! - a strip of pink PBR emissive along its east wall and a cyan tube in a
//!   corner light the walls around them (no light of their own: only the
//!   traced light sees an emissive face);
//! - a covered porch outside the doorway: shade under a roof, in the open.
//!
//! The avatar starts inside, at the west end, facing the pink strip. With
//! AURORA_GI=0 the bounces stay but the room takes the sky's whole ambient;
//! with AURORA_RT_GI=0, the Legacy Viewer's light, the neons light nothing.
//!
//! `closed`: the doorway walled up, the neons the room's only light; `dark`:
//! walled up and the neons plain, no light at all: the traced light must
//! leave the room black (no light the bounces make up); `board`: walled up,
//! the strip and the tube fullbright white faces in the neons' place, which
//! light the walls around them as the neons do; `projector`: walled up, the
//! neons plain, and a white projector on the red wall, the room's only
//! light: the floor, the ball and the walls take the red it bounces; `glass`:
//! the `closed` room with a pane of blended glass standing across it (no
//! blended face is drawn into a probe's capture: the walls beside the pane
//! read as in `closed`).
//!
//! `colours`: walled up, the neons plain, and a red lamp and a blue one before
//! the east wall, as two globes in a resident's room.
//!
//! AURORA_DEMO_NEON_LOOK=<degrees> turns the avatar's start, and the camera
//! behind it: 0 east (the pink strip), 90 north (the red wall), 270 south
//! (the doorway).
//!
//! `lamps`: walled up, the neons plain, and more lamps than the shaders hold:
//! `LAMPS_DIM` faint blue ones along the east wall, `LAMPS_BRIGHT` strong
//! warm ones along the west wall, none reaching the middle of the room. The
//! room's probe alone lights the middle: its light must stay the same
//! whichever end the camera faces. The camera looks east, turns on the spot
//! to the west for `TURNED`, and comes back to the very same view.
//!
//! AURORA_DEMO_GLITTER=1 adds, in any of them, what sparkled under the
//! ray-traced reflections in a resident's dark room: four polished panels
//! with a fine grain normal map on the south wall, three thin polished rods
//! and a thin white emissive strip on the wall across. The avatar then
//! starts facing the panels. `close`: the grain drawn large, each of its
//! facets several pixels wide, as a hammered rim seen from near; `rods`: the
//! avatar faces the east wall, the rods to its left, one, two and five
//! pixels wide from there.
//!
//! AURORA_DEMO_NEON_MIRROR=1 hangs, in any of them (tilted: a few degrees off
//! the wall), a flat polished metal
//! panel on the south wall, a resident's mirror: it must show the room as
//! light as the room is, nothing of the sky outside and no outline of what
//! hides the reflected wall from the camera.

use super::{height, prim, shape, te};
use aurora_net::objects::ObjectUpdate;
use aurora_prim::ExtraParams;
use aurora_prim::extra::LightParams;
use aurora_prim::params::*;
use glam::{Quat, Vec3};
use rayon::prelude::*;
use std::sync::OnceLock;
use uuid::Uuid;

/// The pink strip and the cyan tube.
pub const NEON: [Uuid; 2] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0060),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0061),
];
/// Local ids taken by `objects` (the open room takes one less).
pub const COUNT: u32 = 21;
/// The grain panels of AURORA_DEMO_GLITTER: a metal at a roughness of 0.05,
/// 0.12 and 0.3 (rt_reflect.wgsl: the mirror ray, the fade between the two
/// and the glossy rays), then a dark non-metal at 0.05.
pub const GLITTER_PANEL: [Uuid; 4] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0062),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0063),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0064),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0065),
];
const GLITTER_ROUGHNESS: [f32; 4] = [0.05, 0.12, 0.3, 0.05];
/// Its polished rods and its white strip.
pub const GLITTER_ROD: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0066);
pub const GLITTER_LIGHT: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0067);
/// The panels' normal map: `GRAIN` texels a side, each tilted its own way,
/// up to 40° (`GRAIN_TILT` on each axis).
pub const TEX_GRAIN: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0062);
const GRAIN: u32 = 128;
const GRAIN_TILT: f32 = 0.6;
/// `gentle`'s: the same grain tilted under 10°, a brushed or satin finish.
pub const TEX_GRAIN_GENTLE: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0064);
const GENTLE_TILT: f32 = 0.12;
/// `pebble`'s normal map: `PEBBLE` texels a side, smooth pebbles of about
/// `PEBBLE_CELL` texels with creases between them, as a pebbled leather.
pub const TEX_PEBBLE: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0063);
const PEBBLE: u32 = 512;
const PEBBLE_CELL: u32 = 16;
/// Local ids taken by `glitter_objects`.
pub const GLITTER_COUNT: u32 = 8;
/// AURORA_DEMO_NEON_MIRROR's panel: a metal, metallic 1 and roughness 0.
pub const MIRROR: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0068);

/// The room's center on the ground, its length along X, width along Y and
/// height (m).
const CENTER: (f32, f32) = (100.0, 100.0);
const LENGTH: f32 = 9.0;
const WIDTH: f32 = 7.0;
const HEIGHT: f32 = 3.4;
/// The doorway in the south wall: from `DOOR.0` to `DOOR.1` along X (from
/// the center), `DOOR_HEIGHT` high.
const DOOR: (f32, f32) = (-0.5, 2.5);
const DOOR_HEIGHT: f32 = 2.4;
/// How far the walls and the porch's floor go under the floor level, so
/// that the ground's slope shows nowhere under them.
const FOUNDATION: f32 = 1.0;
/// `lamps`: the faint lamps of the east wall, as many as the shaders hold
/// (`scene::lights::MAX_LIGHTS`), and the strong ones of the west wall.
const LAMPS_DIM: u32 = 64;
const LAMPS_BRIGHT: u32 = 32;
/// Their light's radius (m), half more once drawn (`Scene::light_candidates`).
const LAMP_RADIUS: f32 = 1.0;
/// `lamps`: the frames the camera faces the west wall, long enough for the
/// room's probe to be captured again.
const TURNED: std::ops::Range<u64> = 900..1200;

/// What the room is built with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    /// `1`: the doorway open, the neons lit.
    Open,
    /// `closed`: the doorway walled up, the neons lit.
    Closed,
    /// `dark`: the doorway walled up, the neons plain.
    Dark,
    /// `board`: the doorway walled up, the neons fullbright white faces.
    Board,
    /// `projector`: the doorway walled up, the neons plain, a projector on
    /// the red wall.
    Projector,
    /// `glass`: `closed`, and a pane of blended glass across the room.
    Glass,
    /// `lamps`: `Dark` with more lamps than the shaders hold.
    Lamps,
    /// `colours`: `Dark` with a red lamp and a blue one by the east wall.
    Colours,
}

impl Variant {
    fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "1" => Some(Self::Open),
            "closed" => Some(Self::Closed),
            "dark" => Some(Self::Dark),
            "board" => Some(Self::Board),
            "projector" => Some(Self::Projector),
            "glass" => Some(Self::Glass),
            "lamps" => Some(Self::Lamps),
            "colours" => Some(Self::Colours),
            _ => None,
        }
    }
}

fn variant() -> Option<Variant> {
    static VARIANT: std::sync::LazyLock<Option<Variant>> = std::sync::LazyLock::new(|| {
        if !std::env::var("AURORA_DEMO").is_ok_and(|v| v.trim() == "1") {
            return None;
        }
        std::env::var("AURORA_DEMO_NEON_ROOM").ok().as_deref().and_then(Variant::parse)
    });
    *VARIANT
}

pub fn enabled() -> bool {
    variant().is_some()
}

/// AURORA_DEMO_GLITTER's scenes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glitter {
    /// `1`: the grain finer than a pixel.
    Fine,
    /// `close`: its facets several pixels wide.
    Close,
    /// `rods`: the fine grain, the avatar facing the rods.
    Rods,
    /// `pebble`: smooth pebbles a few pixels wide, creases between them.
    Pebble,
    /// `gentle`: the fine grain, its texels tilted under 10°.
    Gentle,
    /// `large`: the pebbles some thirty pixels wide, each one a mirror.
    Large,
}

fn glitter_of(value: &str) -> Option<Glitter> {
    match value.trim() {
        "1" => Some(Glitter::Fine),
        "close" => Some(Glitter::Close),
        "rods" => Some(Glitter::Rods),
        "pebble" => Some(Glitter::Pebble),
        "gentle" => Some(Glitter::Gentle),
        "large" => Some(Glitter::Large),
        _ => None,
    }
}

/// AURORA_DEMO_GLITTER, in the room.
fn glitter_variant() -> Option<Glitter> {
    static GLITTER: std::sync::LazyLock<Option<Glitter>> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO_GLITTER")
            .ok()
            .filter(|_| enabled())
            .and_then(|v| glitter_of(&v))
    });
    *GLITTER
}

fn glitter() -> bool {
    glitter_variant().is_some()
}

/// The mirror of AURORA_DEMO_NEON_MIRROR.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mirror {
    /// `1`: flat against the south wall.
    Straight,
    /// `tilted`: turned and leant a few degrees. Its normal is along no axis,
    /// so the G-buffer rounds it, where a straight one's is held exactly.
    Tilted,
}

fn mirror_of(value: &str) -> Option<Mirror> {
    match value.trim() {
        "1" => Some(Mirror::Straight),
        "tilted" => Some(Mirror::Tilted),
        _ => None,
    }
}

/// AURORA_DEMO_NEON_MIRROR, in the room.
fn mirror() -> Option<Mirror> {
    static MIRROR: std::sync::LazyLock<Option<Mirror>> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO_NEON_MIRROR")
            .ok()
            .filter(|_| enabled())
            .and_then(|v| mirror_of(&v))
    });
    *MIRROR
}

/// AURORA_DEMO_NEON_PROBE=0: the room without its probe, as one a resident
/// built and gave none. The probes the viewer places by itself light it.
fn probe() -> bool {
    static PROBE: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("AURORA_DEMO_NEON_PROBE").map_or(true, |v| v.trim() != "0"));
    *PROBE
}

/// Local ids the room takes.
pub fn count() -> u32 {
    let lamps = if variant() == Some(Variant::Lamps) {
        LAMPS_DIM + LAMPS_BRIGHT
    } else {
        0
    };
    COUNT + lamps + if glitter() { GLITTER_COUNT } else { 0 } + u32::from(mirror().is_some())
}

/// The room's floor level: a metre over the ground at its center, clear of
/// the ground's slope under its east end (the plaza is far: the ground is
/// the terrain).
fn floor() -> f32 {
    height(CENTER.0, CENTER.1) + FOUNDATION + lift()
}

/// AURORA_DEMO_NEON_LIFT=<metres> (0 to 4000): the room that much higher, a
/// resident's skybox. A region position is rounded a hundred times more
/// there than on the ground.
fn lift() -> f32 {
    static LIFT: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO_NEON_LIFT")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|m| (0.0..=4000.0).contains(m))
            .unwrap_or(0.0)
    });
    *LIFT
}

/// The top of the room's or the porch's floor under (x, y), for the demo's
/// offline walking (demo.rs `floor_at`): the avatar stands on it.
pub fn floor_under(x: f32, y: f32) -> Option<f32> {
    if !enabled() {
        return None;
    }
    let (dx, dy) = (x - CENTER.0, y - CENTER.1);
    let (hl, hw) = (LENGTH * 0.5, WIDTH * 0.5);
    let room = dx.abs() <= hl && dy.abs() <= hw;
    let porch = (dx - 1.0).abs() <= 2.0 && (dy + hw + 1.6).abs() <= 1.5;
    (room || porch).then(|| floor() + 0.05)
}

/// A point `x` along the room's length, `y` across, `z` over its floor (from
/// its center).
fn at(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(CENTER.0 + x, CENTER.1 + y, floor() + z)
}

/// Where the avatar starts, and where it looks: at the west end, facing the
/// pink strip.
pub fn start() -> (Vec3, Vec3) {
    let value = |name: &str| std::env::var(name).ok();
    start_from(
        value("AURORA_DEMO_NEON_STAND").as_deref(),
        value("AURORA_DEMO_NEON_LOOK").as_deref(),
    )
}

/// `start` with the values of `AURORA_DEMO_NEON_STAND` and
/// `AURORA_DEMO_NEON_LOOK`.
fn start_from(stand_at: Option<&str>, look_to: Option<&str>) -> (Vec3, Vec3) {
    // (on the slab, its top 5 cm over the floor level)
    let look = match glitter_variant() {
        Some(Glitter::Rods) => RODS_LOOK.normalize(),
        Some(_) => GLITTER_LOOK.normalize(),
        None => look_env(look_to),
    };
    // (`lamps`: half way between its two ends)
    let x = if variant() == Some(Variant::Lamps) { 0.0 } else { -1.0 };
    let (x, y) = stand(stand_at).unwrap_or((x, 0.0));
    (at(x, y, 0.05 + 0.84), look)
}

/// `AURORA_DEMO_NEON_STAND=<x>,<y>`: where the avatar starts, in metres east
/// and north of the room's middle, at least 0.5 m from its walls. Anything
/// else: the room's own start.
fn stand(value: Option<&str>) -> Option<(f32, f32)> {
    let (x, y) = value?.split_once(',')?;
    let (x, y) = (x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?);
    (x.abs() <= LENGTH * 0.5 - 0.5 && y.abs() <= WIDTH * 0.5 - 0.5).then_some((x, y))
}

/// `AURORA_DEMO_NEON_LOOK=<degrees>`: where the avatar looks from its start,
/// counter-clockwise from the east seen from above. Unset or not a number:
/// east, the pink strip.
fn look_env(value: Option<&str>) -> Vec3 {
    let degrees = value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|d| d.is_finite())
        .unwrap_or(0.0);
    let (sin, cos) = degrees.to_radians().sin_cos();
    Vec3::new(cos, sin, 0.0)
}

/// The room's probe: its center over the floor level and its size. It holds
/// every inner face of the room, the floor's top (5 cm over the floor level)
/// included: a face outside it takes the open sky's probe instead.
fn probe_box() -> (f32, Vec3) {
    let top = HEIGHT - 0.1;
    (top * 0.5, Vec3::new(LENGTH - 0.2, WIDTH - 0.2, top))
}

/// AURORA_DEMO_GLITTER: from the start position to the panels on the south
/// wall, seen at a slant (the camera, 3 m behind the avatar, stays inside
/// the north wall).
const GLITTER_LOOK: Vec3 = Vec3::new(2.7, -3.4, 0.0);
/// `rods`: to the east wall, the rods 7.6 m from the camera and clear of the
/// avatar and its name.
const RODS_LOOK: Vec3 = Vec3::X;
/// The rods' widths (m): about a pixel a centimetre from the `rods` view.
const ROD_WIDTH: [f32; 3] = [0.01, 0.025, 0.05];
/// How many times the grain repeats across a panel (twice as many up it,
/// its texels square). Fine: texels of 2.3 mm, under a pixel from the start
/// position; close: of 28 mm, a dozen pixels each.
const GRAIN_REPEATS: f32 = 3.0;
const GRAIN_REPEATS_CLOSE: f32 = 0.25;
/// `pebble`: pebbles of 28 mm, about three pixels each.
const PEBBLE_REPEATS: f32 = 1.0;
/// `large`: pebbles of 28 cm, about thirty pixels each: every one a mirror
/// that shows a part of the room, with a lamp's outline here and there.
const PEBBLE_REPEATS_LARGE: f32 = 0.1;

/// The neon materials: dark faces that send their colour (no light of their
/// own), as a resident's emissive strip.
pub fn materials() -> [(Uuid, aurora_assets::PbrMaterial); 2] {
    let neon = |emissive_factor| aurora_assets::PbrMaterial {
        base_color_factor: [0.05, 0.05, 0.05, 1.0],
        metallic_factor: 0.0,
        roughness_factor: 0.4,
        emissive_factor,
        ..Default::default()
    };
    [(NEON[0], neon([1.0, 0.12, 0.55])), (NEON[1], neon([0.1, 0.85, 1.0]))]
}

/// The materials of AURORA_DEMO_GLITTER.
pub fn glitter_materials() -> Vec<(Uuid, aurora_assets::PbrMaterial)> {
    let (map, repeats) = match glitter_variant() {
        Some(Glitter::Close) => (TEX_GRAIN, GRAIN_REPEATS_CLOSE),
        Some(Glitter::Pebble) => (TEX_PEBBLE, PEBBLE_REPEATS),
        Some(Glitter::Large) => (TEX_PEBBLE, PEBBLE_REPEATS_LARGE),
        Some(Glitter::Gentle) => (TEX_GRAIN_GENTLE, GRAIN_REPEATS),
        _ => (TEX_GRAIN, GRAIN_REPEATS),
    };
    let mut grain = [aurora_assets::TextureTransform::default(); 4];
    grain[1].scale = [repeats, repeats * 2.0];
    let mut list: Vec<_> = GLITTER_PANEL
        .into_iter()
        .zip(GLITTER_ROUGHNESS)
        .enumerate()
        .map(|(k, (id, roughness_factor))| {
            let metal = k < 3;
            let shade = if metal { 0.6 } else { 0.02 };
            (
                id,
                aurora_assets::PbrMaterial {
                    base_color_factor: [shade, shade, shade, 1.0],
                    normal_texture: Some(map),
                    metallic_factor: if metal { 1.0 } else { 0.0 },
                    roughness_factor,
                    transforms: grain,
                    ..Default::default()
                },
            )
        })
        .collect();
    list.push((
        GLITTER_ROD,
        aurora_assets::PbrMaterial {
            base_color_factor: [0.8, 0.8, 0.8, 1.0],
            metallic_factor: 1.0,
            roughness_factor: 0.05,
            ..Default::default()
        },
    ));
    list.push((
        GLITTER_LIGHT,
        aurora_assets::PbrMaterial {
            base_color_factor: [0.05, 0.05, 0.05, 1.0],
            metallic_factor: 0.0,
            roughness_factor: 0.4,
            emissive_factor: [1.0, 1.0, 1.0],
            ..Default::default()
        },
    ));
    list
}

/// The material of AURORA_DEMO_NEON_MIRROR.
pub fn mirror_material() -> (Uuid, aurora_assets::PbrMaterial) {
    (
        MIRROR,
        aurora_assets::PbrMaterial {
            metallic_factor: 1.0,
            roughness_factor: 0.0,
            ..Default::default()
        },
    )
}

/// Whether `id` is one of the panels' normal maps: they take a mip chain, as
/// every texture of the grid has (without one a map is read at its full
/// size from any distance, and its grain is harsher than any on the grid).
pub fn is_normal_map(id: &Uuid) -> bool {
    *id == TEX_GRAIN || *id == TEX_GRAIN_GENTLE || *id == TEX_PEBBLE
}

/// A texel's two numbers in -1..1, the same at every run.
fn hash(x: u32, y: u32, salt: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA6B) ^ salt.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 32767.5 - 1.0
}

/// The pebbles' height at the point (`x`, `y`) of their map, in texels (`y`
/// down the image): a pebble a cell, its centre anywhere in the cell, flat
/// (1) inside and falling to the crease, where the two nearest centres are
/// as far (the map repeats: the cells wrap).
fn pebble_height(x: f32, y: f32) -> f32 {
    let cells = PEBBLE / PEBBLE_CELL;
    let centre = |cx: i32, cy: i32| {
        let (wx, wy) = (cx.rem_euclid(cells as i32) as u32, cy.rem_euclid(cells as i32) as u32);
        (cx as f32 + 0.5 + 0.35 * hash(wx, wy, 3), cy as f32 + 0.5 + 0.35 * hash(wx, wy, 4))
    };
    let (u, v) = (x / PEBBLE_CELL as f32, y / PEBBLE_CELL as f32);
    let (mut near, mut next) = (f32::MAX, f32::MAX);
    for cy in v.floor() as i32 - 1..=v.floor() as i32 + 1 {
        for cx in u.floor() as i32 - 1..=u.floor() as i32 + 1 {
            let (px, py) = centre(cx, cy);
            let d = (px - u).hypot(py - v);
            if d < near {
                (near, next) = (d, near);
            } else if d < next {
                next = d;
            }
        }
    }
    let t = ((next - near) / 0.45).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The pebbles' normal map (RGBA), made once: a quarter of a million
/// texels, nine pebbles looked at for each of a texel's four heights, 53 ms
/// on one thread and 4 with the rows in parallel. `objects` makes it when
/// the scene is built, at the demo's start: no frame waits for it.
fn pebble_map() -> &'static [u8] {
    static MAP: OnceLock<Vec<u8>> = OnceLock::new();
    MAP.get_or_init(|| {
        let e = |v: f32| ((v * 0.5 + 0.5) * 255.0) as u8;
        let row = |y: u32| {
            let mut px = Vec::with_capacity((PEBBLE * 4) as usize);
            for x in 0..PEBBLE {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let slope = PEBBLE_CELL as f32 * 0.12;
                // (+Y up the image, rows run down, as SL normal maps:
                // demo.rs, the bumps' map)
                let n = Vec3::new(
                    (pebble_height(fx - 0.5, fy) - pebble_height(fx + 0.5, fy)) * slope,
                    (pebble_height(fx, fy + 0.5) - pebble_height(fx, fy - 0.5)) * slope,
                    1.0,
                )
                .normalize();
                px.extend_from_slice(&[e(n.x), e(n.y), e(n.z), 255]);
            }
            px
        };
        (0..PEBBLE).into_par_iter().flat_map_iter(row).collect()
    })
}

/// The panels' normal maps (RGBA, width, height). The grain: each texel's
/// normal tilted its own way, up to 40° as a glitter finish's flakes, or
/// under 10° (`gentle`). The pebbles: flat tops that slope down to the
/// creases between them.
pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    let e = |v: f32| ((v * 0.5 + 0.5) * 255.0) as u8;
    let tilt = if *id == TEX_GRAIN {
        Some(GRAIN_TILT)
    } else if *id == TEX_GRAIN_GENTLE {
        Some(GENTLE_TILT)
    } else {
        None
    };
    if let Some(tilt) = tilt {
        let mut px = Vec::with_capacity((GRAIN * GRAIN * 4) as usize);
        for y in 0..GRAIN {
            for x in 0..GRAIN {
                let n = Vec3::new(hash(x, y, 1) * tilt, hash(x, y, 2) * tilt, 1.0).normalize();
                px.extend_from_slice(&[e(n.x), e(n.y), e(n.z), 255]);
            }
        }
        return Some((px, GRAIN, GRAIN));
    }
    if *id != TEX_PEBBLE {
        return None;
    }
    Some((pebble_map().to_vec(), PEBBLE, PEBBLE))
}

/// The room's first local id, once its objects are made.
static FIRST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// `projector`'s light turned by `angle` (radians) to the side along the red
/// wall (demo_lamp.rs, AURORA_DEMO_LAMP_TURN); None in the other rooms.
pub fn turned_projector(angle: f32) -> Option<ObjectUpdate> {
    (variant() == Some(Variant::Projector)).then_some(())?;
    turned(*FIRST.get()?, angle)
}

fn turned(first: u32, angle: f32) -> Option<ObjectUpdate> {
    let mut light = objects_of(first, Variant::Projector).pop()?;
    light.rotation = Quat::from_rotation_z(angle) * light.rotation;
    Some(light)
}

/// The room, the porch and what stands in them, from local id `first`.
pub fn objects(first: u32) -> Vec<ObjectUpdate> {
    let _ = FIRST.set(first);
    let variant = variant().unwrap_or(Variant::Open);
    let mut objects = objects_of(first, variant);
    let mut next = first + COUNT;
    if variant == Variant::Lamps {
        objects.extend(lamp_objects(next));
        next += LAMPS_DIM + LAMPS_BRIGHT;
    }
    if glitter() {
        objects.extend(glitter_objects(next));
        next += GLITTER_COUNT;
    }
    if let Some(mirror) = mirror() {
        objects.push(mirror_object(next, mirror));
    }
    // (made here, with the demo's world and before its first frame:
    // demo.rs `events`, from the app's start)
    if matches!(glitter_variant(), Some(Glitter::Pebble | Glitter::Large)) {
        pebble_map();
    }
    objects
}

/// AURORA_DEMO_NEON_MIRROR: the panel on the south wall, far enough from the
/// start for the wall it mirrors to be straight in view too.
fn mirror_object(id: u32, mirror: Mirror) -> ObjectUpdate {
    let (from_wall, turn) = match mirror {
        Mirror::Straight => (0.13, Quat::IDENTITY),
        Mirror::Tilted => (0.45, Quat::from_rotation_z(0.13) * Quat::from_rotation_x(0.07)),
    };
    prim(
        id,
        at(1.7, -WIDTH * 0.5 + from_wall, 1.5),
        turn,
        Vec3::new(2.4, 0.04, 2.4),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([1.0; 4], 0, false, 0.0),
        ExtraParams {
            render_materials: (0..6).map(|f| (f, MIRROR)).collect(),
            ..Default::default()
        },
        "",
    )
}

/// AURORA_DEMO_GLITTER: the panels on the south wall, the rods before the
/// east wall and the white strip on the north wall, from local id `first`.
fn glitter_objects(first: u32) -> Vec<ObjectUpdate> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let cylinder = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let hw = WIDTH * 0.5;
    let with = |id, pos, scale, shape, mat: Uuid| {
        prim(
            id,
            pos,
            Quat::IDENTITY,
            scale,
            shape,
            te([1.0; 4], 0, false, 0.0),
            ExtraParams {
                render_materials: (0..6).map(|f| (f, mat)).collect(),
                ..Default::default()
            },
            "",
        )
    };
    let mut objects = Vec::with_capacity(GLITTER_COUNT as usize);
    let mut id = first;
    for (k, mat) in GLITTER_PANEL.into_iter().enumerate() {
        objects.push(with(id, at(0.2 + k as f32, -hw + 0.13, 1.3), Vec3::new(0.9, 0.04, 1.8), boxp, mat));
        id += 1;
    }
    for (k, width) in ROD_WIDTH.into_iter().enumerate() {
        objects.push(with(
            id,
            at(3.6, 1.2 + 0.3 * k as f32, 1.0),
            Vec3::new(width, width, 1.6),
            cylinder,
            GLITTER_ROD,
        ));
        id += 1;
    }
    objects.push(with(id, at(1.7, hw - 0.12, 2.0), Vec3::new(3.0, 0.03, 0.02), boxp, GLITTER_LIGHT));
    objects
}

fn objects_of(first: u32, variant: Variant) -> Vec<ObjectUpdate> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let cylinder = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let white = [0.78, 0.76, 0.72, 1.0];
    let red = [0.75, 0.12, 0.1, 1.0];
    let (hl, hw) = (LENGTH * 0.5, WIDTH * 0.5);
    let wall_east = hl - (hl - DOOR.1) * 0.5;
    let wall_west = (DOOR.0 - hl) * 0.5;
    // (the walls stand on their foundation)
    let (wall_z, wall_h) = ((HEIGHT - FOUNDATION) * 0.5, HEIGHT + FOUNDATION);
    // (position, scale, colour) of the plain boxes
    let boxes = [
        // floor and roof
        (at(0.0, 0.0, 0.0), Vec3::new(LENGTH, WIDTH, 0.1), white),
        (at(0.0, 0.0, HEIGHT), Vec3::new(LENGTH, WIDTH, 0.2), white),
        // west (behind the camera) and east walls
        (at(-hl, 0.0, wall_z), Vec3::new(0.2, WIDTH, wall_h), white),
        (at(hl, 0.0, wall_z), Vec3::new(0.2, WIDTH, wall_h), white),
        // the red north wall
        (at(0.0, hw, wall_z), Vec3::new(LENGTH, 0.2, wall_h), red),
        // the south wall on both sides of the doorway, and over it
        (at(wall_west, -hw, wall_z), Vec3::new(DOOR.0 + hl, 0.2, wall_h), white),
        (at(wall_east, -hw, wall_z), Vec3::new(hl - DOOR.1, 0.2, wall_h), white),
        (
            at((DOOR.0 + DOOR.1) * 0.5, -hw, (DOOR_HEIGHT + HEIGHT) * 0.5),
            Vec3::new(DOOR.1 - DOOR.0, 0.2, HEIGHT - DOOR_HEIGHT),
            white,
        ),
        // the doorway's sill, then the porch: its floor, its roof and two
        // posts
        (
            at((DOOR.0 + DOOR.1) * 0.5, -hw, -FOUNDATION * 0.5),
            Vec3::new(DOOR.1 - DOOR.0, 0.2, FOUNDATION + 0.1),
            white,
        ),
        (at(1.0, -hw - 1.6, -FOUNDATION * 0.5), Vec3::new(4.0, 3.0, FOUNDATION + 0.1), white),
        (at(1.0, -hw - 1.6, 2.8), Vec3::new(4.0, 3.0, 0.15), white),
        (at(-0.85, -hw - 2.95, 1.4), Vec3::new(0.15, 0.15, 2.8), white),
        (at(2.85, -hw - 2.95, 1.4), Vec3::new(0.15, 0.15, 2.8), white),
        // a pale box near the doorway
        (at(2.2, -1.6, 0.45), Vec3::splat(0.8), white),
    ];
    let mut objects = Vec::with_capacity(COUNT as usize);
    let mut id = first;
    for (pos, scale, color) in boxes {
        objects.push(prim(
            id,
            pos,
            Quat::IDENTITY,
            scale,
            boxp,
            te(color, 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    // a pale sphere by the red wall
    objects.push(prim(
        id,
        at(1.0, hw - 1.3, 0.55),
        Quat::IDENTITY,
        Vec3::splat(1.0),
        sphere,
        te(white, 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    id += 1;
    // the pink strip along the east wall, the cyan tube standing in the
    // north-east corner
    // (`dark`: plain dark faces, sending nothing; `board`: fullbright white)
    let neon = |id, pos, scale, shape, mat| {
        let board = variant == Variant::Board;
        let lit = !matches!(variant, Variant::Dark | Variant::Projector | Variant::Lamps | Variant::Colours) && !board;
        prim(
            id,
            pos,
            Quat::IDENTITY,
            scale,
            shape,
            te(if lit || board { [1.0; 4] } else { [0.05, 0.05, 0.05, 1.0] }, 0, board, 0.0),
            ExtraParams {
                render_materials: if lit { (0..6).map(|f| (f, mat)).collect() } else { Vec::new() },
                ..Default::default()
            },
            "",
        )
    };
    objects.push(neon(id, at(hl - 0.15, 0.0, 2.6), Vec3::new(0.06, 5.0, 0.2), boxp, NEON[0]));
    objects.push(neon(
        id + 1,
        at(hl - 0.5, hw - 0.5, 0.85),
        Vec3::new(0.12, 0.12, 1.6),
        cylinder,
        NEON[1],
    ));
    id += 2;
    // the room's probe, an invisible box filling it
    let (probe_z, probe_size) = probe_box();
    objects.push(prim(
        id,
        at(0.0, 0.0, probe_z),
        Quat::IDENTITY,
        probe_size,
        boxp,
        te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
        ExtraParams {
            reflection_probe: probe().then_some(aurora_prim::extra::ReflectionProbeParams {
                ambiance: 0.0,
                clip_distance: 0.0,
                flags: 0x1,
            }),
            ..Default::default()
        },
        "",
    ));
    id += 1;
    // `closed`, `dark` and `lamps`: the doorway walled up, in the wall's plane
    if variant != Variant::Open {
        objects.push(prim(
            id,
            at((DOOR.0 + DOOR.1) * 0.5, -hw, DOOR_HEIGHT * 0.5),
            Quat::IDENTITY,
            Vec3::new(DOOR.1 - DOOR.0, 0.2, DOOR_HEIGHT),
            boxp,
            te(white, 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    // `projector`: a small dark prim by the south wall, its beam (the
    // prim's -Z) turned to the red wall, plain white, sharp, no ambiance
    if variant == Variant::Projector {
        objects.push(prim(
            id,
            at(0.0, -hw + 1.2, 1.8),
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
            Vec3::splat(0.2),
            boxp,
            te([0.05, 0.05, 0.05, 1.0], 0, false, 0.0),
            ExtraParams {
                light: Some(aurora_prim::extra::LightParams {
                    color: [1.0, 1.0, 1.0, 1.0],
                    radius: 10.0,
                    cutoff: 0.0,
                    falloff: 0.5,
                }),
                light_image: Some(aurora_prim::extra::LightImageParams {
                    texture: aurora_prim::te::BLANK_TEXTURE,
                    params: Vec3::new(1.0, 0.0, 0.0),
                }),
                ..Default::default()
            },
            "",
        ));
    }
    // `colours`: two glowing globes, each a lamp that reaches most of the room
    if variant == Variant::Colours {
        for (y, color) in [(1.4, [1.0, 0.02, 0.02, 1.0]), (-1.4, [0.02, 0.08, 1.0, 1.0])] {
            objects.push(prim(
                id,
                at(hl - 0.5, y, 1.7),
                Quat::IDENTITY,
                Vec3::splat(0.3),
                sphere,
                te(color, 0, true, 0.0),
                ExtraParams {
                    light: Some(LightParams {
                        color,
                        radius: 6.0,
                        cutoff: 0.0,
                        falloff: 0.5,
                    }),
                    ..Default::default()
                },
                "",
            ));
            id += 1;
        }
    }
    // `glass`: a pane of blended glass across the room, between the avatar
    // and the east wall
    if variant == Variant::Glass {
        objects.push(prim(
            id,
            at(1.6, 0.0, 1.0),
            Quat::IDENTITY,
            Vec3::new(0.02, 2.0, 1.6),
            boxp,
            te([0.6, 0.8, 1.0, 0.3], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    objects
}

/// `lamps`: the camera's eye and target.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    (variant()? == Variant::Lamps).then(|| lamps_view(frame))
}

fn lamps_view(frame: u64) -> (Vec3, Vec3) {
    let eye = at(-2.2, 0.0, 1.7);
    let look = if TURNED.contains(&frame) { -Vec3::X } else { Vec3::X };
    (eye, eye + look)
}

/// `lamps`: the two ends' lamps, from local id `first`: rows of eight from
/// wall to wall, the faint ones first.
fn lamp_objects(first: u32) -> Vec<ObjectUpdate> {
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let row = |k: u32, x: f32, rows: u32| {
        let (column, row) = ((k % 8) as f32, (k / 8) as f32);
        let across = (WIDTH - 1.0) * (column / 7.0 - 0.5);
        at(x, across, 0.4 + (HEIGHT - 1.0) * row / (rows - 1) as f32)
    };
    let end = LENGTH * 0.5 - 0.3;
    let faint = (0..LAMPS_DIM).map(|k| (row(k, end, LAMPS_DIM / 8), [0.35, 0.5, 1.0], 0.08));
    let strong = (0..LAMPS_BRIGHT).map(|k| (row(k, -end, LAMPS_BRIGHT / 8), [1.0, 0.75, 0.45], 1.0));
    faint
        .chain(strong)
        .zip(first..)
        .map(|((pos, [r, g, b], intensity), id)| {
            prim(
                id,
                pos,
                Quat::IDENTITY,
                Vec3::splat(0.05),
                sphere,
                te([r, g, b, 1.0], 0, true, 0.0),
                ExtraParams {
                    light: Some(LightParams {
                        color: [r, g, b, intensity],
                        radius: LAMP_RADIUS,
                        cutoff: 0.0,
                        falloff: 0.75,
                    }),
                    ..Default::default()
                },
                "",
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `lamps`: more lamps than the shaders hold, the faint ones filling
    /// the list alone, and none that lights the middle of the room.
    #[test]
    fn the_lamp_room_holds_more_lamps_than_a_frame() {
        assert_eq!(Variant::parse("lamps"), Some(Variant::Lamps));
        assert_eq!(LAMPS_DIM as usize, crate::scene::lights::MAX_LIGHTS);
        let lamps = lamp_objects(40);
        assert_eq!(lamps.len() as u32, LAMPS_DIM + LAMPS_BRIGHT);
        assert!(lamps.iter().enumerate().all(|(k, o)| o.local_id == 40 + k as u32));
        for o in &lamps {
            let from = o.position - at(0.0, 0.0, 0.0);
            assert!(from.y.abs() < WIDTH * 0.5 && from.z > 0.0 && from.z < HEIGHT);
            assert!(from.x.abs() < LENGTH * 0.5 && from.x.abs() - LAMP_RADIUS * 1.5 > 2.5);
        }
    }

    #[test]
    fn neon_room_starts_inside_facing_the_strip() {
        for variant in [
            Variant::Open,
            Variant::Closed,
            Variant::Dark,
            Variant::Board,
            Variant::Projector,
            Variant::Glass,
            Variant::Lamps,
            Variant::Colours,
        ] {
            let objects = objects_of(1, variant);
            // the walled-up doorway, then the projector, the pane or the two
            // globes, take the last ids
            let fewer = match variant {
                Variant::Open => 3,
                Variant::Projector | Variant::Glass => 1,
                Variant::Colours => 0,
                _ => 2,
            };
            assert_eq!(objects.len() as u32, COUNT - fewer);
            // the projector's light, turned to the red wall, or the globes'
            let lights: Vec<_> = objects.iter().filter(|o| o.extra.light.is_some()).collect();
            assert_eq!(
                lights.len(),
                match variant {
                    Variant::Projector => 1,
                    Variant::Colours => 2,
                    _ => 0,
                }
            );
            for light in lights.iter().filter(|_| variant == Variant::Projector) {
                assert!(light.extra.light_image.is_some());
                assert!((light.rotation * Vec3::NEG_Z).dot(Vec3::Y) > 0.99);
            }
            // the local ids follow one another from `first`
            assert!(objects.iter().enumerate().all(|(k, o)| o.local_id == 1 + k as u32));
            // one blended face, the pane's, standing inside the walls
            let blended: Vec<_> = objects
                .iter()
                .filter(|o| {
                    o.texture_entry
                        .as_ref()
                        .is_some_and(|t| t.faces[0].color[3] > 0.0 && t.faces[0].color[3] < 1.0)
                })
                .collect();
            assert_eq!(blended.len(), usize::from(variant == Variant::Glass));
            // the neons send light but in the dark room
            let emissive = objects.iter().filter(|o| !o.extra.render_materials.is_empty()).count();
            let plain = matches!(
                variant,
                Variant::Dark | Variant::Board | Variant::Projector | Variant::Lamps | Variant::Colours
            );
            assert_eq!(emissive, if plain { 0 } else { 2 });
            // `board`: the same two faces fullbright, sending their own
            // colour; `colours`: its two globes
            let fullbright = objects
                .iter()
                .filter(|o| {
                    o.texture_entry
                        .as_ref()
                        .is_some_and(|t| t.faces[0].bump_shiny_fullbright & 0x20 != 0)
                })
                .count();
            let bright = matches!(variant, Variant::Board | Variant::Colours);
            assert_eq!(fullbright, if bright { 2 } else { 0 });
        }
        // turned to the side: the same prim, its beam level still
        let aside = turned(1, 0.5).expect("the projector");
        assert_eq!(Some(aside.local_id), objects_of(1, Variant::Projector).last().map(|o| o.local_id));
        let beam = aside.rotation * Vec3::NEG_Z;
        assert!((beam.dot(Vec3::Y) - 0.5f32.cos()).abs() < 1e-4 && beam.z.abs() < 1e-4, "{beam}");
        assert_eq!(Variant::parse(" closed "), Some(Variant::Closed));
        assert_eq!(Variant::parse("glass"), Some(Variant::Glass));
        assert_eq!(Variant::parse("colours"), Some(Variant::Colours));
        assert_eq!(Variant::parse("0"), None);
        // the mirror: a polished metal panel flat against the south wall,
        // whole inside the room
        let mirror = mirror_object(40, Mirror::Straight);
        let from = mirror.position - at(0.0, 0.0, 0.0);
        assert!(from.y - mirror.scale.y * 0.5 > -WIDTH * 0.5 && from.y < -WIDTH * 0.5 + 0.2);
        assert!(from.x.abs() + mirror.scale.x * 0.5 < LENGTH * 0.5);
        assert!(from.z - mirror.scale.z * 0.5 > 0.0 && from.z + mirror.scale.z * 0.5 < HEIGHT);
        assert!(mirror.extra.render_materials.iter().all(|(_, id)| *id == MIRROR));
        assert_eq!(
            (mirror_of(" 1 "), mirror_of("tilted"), mirror_of("0")),
            (Some(Mirror::Straight), Some(Mirror::Tilted), None)
        );
        // tilted: along no axis, and every corner inside the room still
        let tilted = mirror_object(40, Mirror::Tilted);
        assert!((tilted.rotation * Vec3::Y).abs().min_element() > 0.001);
        for (x, z) in [(-0.5, -0.5), (-0.5, 0.5), (0.5, -0.5), (0.5, 0.5)] {
            let corner = tilted.position + tilted.rotation * (tilted.scale * Vec3::new(x, -0.5, z)) - at(0.0, 0.0, 0.0);
            assert!(corner.y > -WIDTH * 0.5 && corner.z > 0.0 && corner.z < HEIGHT, "{corner}");
        }
        assert_eq!(stand(Some(" 0.6, -1.4")), Some((0.6, -1.4)));
        for away in [None, Some("1"), Some("a,b"), Some("nan,0"), Some("4.2,0"), Some("0,-3.1")] {
            assert_eq!(stand(away), None, "{away:?}");
        }
        let (id, material) = mirror_material();
        assert_eq!((id, material.metallic_factor, material.roughness_factor), (MIRROR, 1.0, 0.0));
        let (pos, look) = start_from(None, None);
        let (hl, hw) = (LENGTH * 0.5, WIDTH * 0.5);
        // inside the walls, under the roof, facing east
        assert!((pos.x - CENTER.0).abs() < hl - 1.0 && (pos.y - CENTER.1).abs() < hw - 1.0);
        assert!(pos.z > floor() && pos.z < floor() + HEIGHT);
        assert!(look.dot(Vec3::X) > 0.99);
        // (`floor_under` is off unless the scenario is on)
        assert_eq!(floor_under(pos.x, pos.y), None);
        // the south wall's pieces and the doorway cover the whole wall
        assert!((DOOR.0 + hl) + (DOOR.1 - DOOR.0) + (hl - DOOR.1) - LENGTH < 1e-5);
        // the glitter scene: its ids follow one another, its panels stand
        // inside the walls, one grain map of unit normals
        let glitter = glitter_objects(40);
        assert_eq!(glitter.len() as u32, GLITTER_COUNT);
        assert!(glitter.iter().enumerate().all(|(k, o)| o.local_id == 40 + k as u32));
        assert!(
            glitter
                .iter()
                .all(|o| (o.position.y - CENTER.1).abs() < hw && (o.position.x - CENTER.0).abs() < hl)
        );
        assert_eq!(glitter_materials().len(), GLITTER_PANEL.len() + 2);
        assert_eq!(glitter_of("1"), Some(Glitter::Fine));
        assert_eq!(glitter_of(" close "), Some(Glitter::Close));
        assert_eq!(glitter_of("rods"), Some(Glitter::Rods));
        assert_eq!(glitter_of("pebble"), Some(Glitter::Pebble));
        assert_eq!(glitter_of("gentle"), Some(Glitter::Gentle));
        assert_eq!(glitter_of("large"), Some(Glitter::Large));
        assert_eq!(glitter_of("0"), None);
        // the rods stand to the left of the `rods` view, clear of the avatar
        let rods: Vec<_> = glitter.iter().filter(|o| o.scale.z == 1.6).collect();
        assert_eq!(rods.len(), ROD_WIDTH.len());
        assert!(rods.iter().all(|o| o.position.y - CENTER.1 > 1.0 && RODS_LOOK == Vec3::X));
        let (grain, w, h) = texture(&TEX_GRAIN).expect("the grain map");
        assert_eq!(grain.len() as u32, w * h * 4);
        assert!(grain.as_chunks::<4>().0.iter().all(|p| {
            let n = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 127.5 - Vec3::ONE;
            (n.length() - 1.0).abs() < 0.02 && n.z > 0.75
        }));
        // the gentle grain: the same texels, each within 10° of the face
        let (gentle, w, h) = texture(&TEX_GRAIN_GENTLE).expect("the gentle grain map");
        assert_eq!((w, h, gentle.len() as u32), (GRAIN, GRAIN, GRAIN * GRAIN * 4));
        assert!(gentle.as_chunks::<4>().0.iter().all(|p| {
            let n = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 127.5 - Vec3::ONE;
            (n.length() - 1.0).abs() < 0.02 && n.z > 0.98
        }));
        assert!(gentle != grain);
        // every one of them takes a mip chain, as a texture of the grid
        assert!([TEX_GRAIN, TEX_GRAIN_GENTLE, TEX_PEBBLE].iter().all(is_normal_map));
        assert!(!is_normal_map(&GLITTER_ROD));
        // the pebbles: unit normals, flat tops and sloping sides, and no
        // seam where the map repeats (its two edges are as close as two
        // neighbouring lines of texels inside it)
        let (pebble, w, h) = texture(&TEX_PEBBLE).expect("the pebble map");
        assert_eq!((w, h, pebble.len() as u32), (PEBBLE, PEBBLE, PEBBLE * PEBBLE * 4));
        let texels = pebble.as_chunks::<4>().0;
        let normal = |p: &[u8; 4]| Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 127.5 - Vec3::ONE;
        assert!(texels.iter().all(|p| (normal(p).length() - 1.0).abs() < 0.02 && normal(p).z > 0.7));
        let flat = texels.iter().filter(|p| normal(p).z > 0.999).count() as f32 / texels.len() as f32;
        let steep = texels.iter().filter(|p| normal(p).z < 0.9).count() as f32 / texels.len() as f32;
        assert!(flat > 0.1 && steep > 0.1, "flat {flat}, steep {steep}");
        let at = |x: u32, y: u32| normal(&texels[(y * PEBBLE + x) as usize]);
        let apart = |a: (u32, u32), b: (u32, u32)| at(a.0, a.1).distance(at(b.0, b.1));
        let mean = |pair: &dyn Fn(u32) -> f32| (0..PEBBLE).map(pair).sum::<f32>() / PEBBLE as f32;
        let half = PEBBLE / 2;
        let inside = mean(&|k| apart((half - 1, k), (half, k)) + apart((k, half - 1), (k, half)));
        let seam = mean(&|k| apart((PEBBLE - 1, k), (0, k)) + apart((k, PEBBLE - 1), (k, 0)));
        assert!(inside > 0.01 && seam < 2.0 * inside, "seam {seam}, inside {inside}");
        // the relief the height gives, as SL normal maps (+Y up the image,
        // rows run down): where the height rises to the right the normal
        // leans left, and where it rises down the image the normal leans up
        // it (demo.rs, the bumps' map)
        let (mut right, mut down, mut sloped) = (0, 0, 0);
        for y in (0..PEBBLE).step_by(3) {
            for x in (0..PEBBLE).step_by(3) {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let rise_right = pebble_height(fx + 0.5, fy) - pebble_height(fx - 0.5, fy);
                let rise_down = pebble_height(fx, fy + 0.5) - pebble_height(fx, fy - 0.5);
                let n = at(x, y);
                if rise_right.abs() > 0.05 && rise_down.abs() > 0.05 {
                    sloped += 1;
                    right += usize::from(n.x * rise_right < 0.0);
                    down += usize::from(n.y * rise_down > 0.0);
                }
            }
        }
        assert!(sloped > 1000, "sloped {sloped}");
        assert_eq!((right, down), (sloped, sloped), "of {sloped} sloped texels");
        assert_eq!(texture(&NEON[0]), None);
        // two emissive materials, sending light, with a dark base
        for (_, m) in materials() {
            assert!(m.emissive_factor.iter().any(|&c| c > 0.8));
            assert!(m.base_color_factor[..3].iter().all(|&c| c < 0.1));
        }
    }
    /// Where a face's probe is looked up: 1 cm off the face along its normal
    /// (common.wgsl `probe_point`).
    const LOOKUP: f32 = 0.01;

    #[test]
    fn the_probe_holds_every_inner_face_of_the_room() {
        let (z, size) = probe_box();
        let inside = |x: f32, y: f32, h: f32| x.abs() < size.x * 0.5 && y.abs() < size.y * 0.5 && (h - z).abs() < size.z * 0.5;
        // the inner faces: the floor's top and the roof's underside, the
        // walls 10 cm inside the room's outline
        let (hl, hw) = (LENGTH * 0.5 - 0.1, WIDTH * 0.5 - 0.1);
        let (low, high) = (0.05, HEIGHT - 0.1);
        let steps = |from: f32, to: f32| (0..=8).map(move |k| from + (to - from) * k as f32 / 8.0);
        // (along a face up to 1 cm from its edges, where the next face starts)
        for x in steps(-hl + LOOKUP, hl - LOOKUP) {
            for y in steps(-hw + LOOKUP, hw - LOOKUP) {
                assert!(inside(x, y, low + LOOKUP), "floor at {x}, {y}");
                assert!(inside(x, y, high - LOOKUP), "roof at {x}, {y}");
            }
            for h in steps(low + LOOKUP, high - LOOKUP) {
                assert!(inside(x, hw - LOOKUP, h), "north wall at {x}, {h}");
                assert!(inside(x, -hw + LOOKUP, h), "south wall at {x}, {h}");
            }
        }
        for y in steps(-hw + LOOKUP, hw - LOOKUP) {
            for h in steps(low + LOOKUP, high - LOOKUP) {
                assert!(inside(hl - LOOKUP, y, h), "east wall at {y}, {h}");
                assert!(inside(-hl + LOOKUP, y, h), "west wall at {y}, {h}");
            }
        }
        // and nothing of the outside: the porch stays the open sky's
        assert!(!inside(1.0, -WIDTH * 0.5 - 1.6, 0.06));
    }

    #[test]
    fn neon_look_turns_the_start() {
        assert_eq!(look_env(None), Vec3::X);
        assert_eq!(look_env(Some("east")), Vec3::X);
        assert_eq!(look_env(Some("inf")), Vec3::X);
        assert!(look_env(Some(" 90 ")).distance(Vec3::Y) < 1e-6);
        assert!(look_env(Some("270")).distance(Vec3::NEG_Y) < 1e-6);
        assert!(look_env(Some("-180")).distance(Vec3::NEG_X) < 1e-6);
        // the camera, 3 m behind the avatar, stays inside the walls whatever
        // the heading
        let (pos, _) = start_from(None, None);
        for k in 0..12 {
            let look = look_env(Some(&(k * 30).to_string()));
            let camera = pos - look * 3.0;
            assert!((camera.x - CENTER.0).abs() < LENGTH * 0.5 - 0.1, "heading {}", k * 30);
            assert!((camera.y - CENTER.1).abs() < WIDTH * 0.5 - 0.1, "heading {}", k * 30);
        }
    }
}
