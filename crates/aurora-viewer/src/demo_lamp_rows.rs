//! AURORA_DEMO_LAMP_ROWS=1 or walk: many lamps over a floor they mostly cannot
//! see, for the traced lamps' shadows where many lights reach a pixel and
//! one ray a frame goes to one of them (aurora-render rt_lights.wgsl
//! `cs_lights`).
//!
//! Along the start view, from 6 m to 16 m ahead: a pale plate, level
//! whatever the terrain does, with seven low walls (1.2 m high, 1 m apart)
//! running away from the camera, and 64 small lamps of 3 m (4.5 m once
//! extended as Firestorm's deferred lights are) in an 8 by 8 grid 1.5 m
//! apart, 2.2 m above the plate. About twenty lamps reach each point of
//! the floor between two walls, and the walls hide all but the few along
//! its row: a smooth, mostly shadowed floor lit by many lamps at once.
//! Nothing moves. At night (AURORA_DEMO_TOD=4) the lamps' light is most of
//! what the floor gets; with `AURORA_RT_LIGHTS=1 AURORA_RT_LAMPS=high` and
//! `AURORA_LOCAL_LIGHTS=64` all 64 cast traced shadows (the scene's lights
//! are first cut to "Maximum nearby lights", which every viewer on the PC
//! shares).
//!
//! From the start position, or AURORA_DEMO_POS="x,y". An automated
//! capture looks at the plate from above the avatar (`view`), held until the
//! capture as AURORA_DEMO_NIGHT_SKY's; AURORA_DEMO_CAM replaces it.
//! `walk`: that view goes round in a circle, so that other lamps are the
//! nearest: with fewer lamps casting shadows than there are
//! (`AURORA_RT_LAMPS=low`), theirs come and go (aurora-render
//! lamp_casters.rs).

use super::{HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::{ExtraParams, LightParams};
use glam::{Quat, Vec2, Vec3};

const FIRST_ID: u32 = 85_000;
/// The lamps' grid: this many on a side, this far apart (m), this high
/// above the plate (m).
const LAMPS_SIDE: u32 = 8;
const LAMP_STEP: f32 = 1.5;
const LAMP_HEIGHT: f32 = 2.2;
/// The low walls: how many, how far apart, how high and long (m).
const WALLS: u32 = 7;
const WALL_STEP: f32 = 1.0;
const WALL_HEIGHT: f32 = 1.2;
const WALL_LENGTH: f32 = 10.0;
/// `walk`: the circle's radius (m), and the frames the view takes round it.
const WALK: f32 = 3.0;
const WALK_FRAMES: u64 = 1200;

/// Whether the scenario is asked for.
pub fn enabled() -> bool {
    std::env::var("AURORA_DEMO_LAMP_ROWS").is_ok_and(|v| matches!(v.trim(), "1" | "walk"))
}

/// Whether the view goes round.
pub fn walks() -> bool {
    static WALKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WALKS.get_or_init(|| std::env::var("AURORA_DEMO_LAMP_ROWS").is_ok_and(|v| v.trim() == "walk"))
}

/// `walk`: how far along the view and across it the view is at `frame` (m).
fn walked(frame: u64) -> Vec2 {
    if walks() {
        WALK * Vec2::from_angle((frame % WALK_FRAMES) as f32 / WALK_FRAMES as f32 * std::f32::consts::TAU)
    } else {
        Vec2::ZERO
    }
}

/// Where the scene stands: the start view's direction, the plate's centre
/// and its top's height.
fn layout() -> (Vec3, Vec3, f32) {
    // the start view, as AURORA_DEMO_SOFT_SHADOWS has it
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let start = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let centre = start + look * 11.0;
    (look, centre, height(centre.x, centre.y) + 0.6)
}

/// The capture's view, eye and target: from 6 m above the plate and 13 m
/// before its centre, down the walls at the floor between them. The start
/// view's own camera is the avatar's, which a demo start puts back behind
/// the avatar at arrival; this one does not depend on the profile's camera.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    if !enabled() {
        return None;
    }
    let (look, centre, level) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let walked = walked(frame);
    let target = Vec3::new(centre.x, centre.y, level) + look * walked.x + across * walked.y;
    Some((target - look * 13.0 + Vec3::Z * 6.0, target))
}

pub fn events() -> Vec<NetEvent> {
    if !enabled() {
        return Vec::new();
    }
    let (look, centre, level) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let at = |p: Vec3, up: f32| Vec3::new(p.x, p.y, level + up);
    let turn = Quat::from_rotation_z(look.y.atan2(look.x));
    let box_shape = || shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut objects = Vec::new();
    let mut id = FIRST_ID;
    let mut next = || {
        id += 1;
        id
    };
    // the plate: plain, pale and matte, its top at `level`
    objects.push(prim(
        next(),
        at(centre, -0.6),
        turn,
        Vec3::new(14.0, 14.0, 1.2),
        box_shape(),
        te([0.8, 0.8, 0.78, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    // the walls, along the view
    for k in 0..WALLS {
        let side = (k as f32 - (WALLS - 1) as f32 * 0.5) * WALL_STEP;
        objects.push(prim(
            next(),
            at(centre + across * side, WALL_HEIGHT * 0.5),
            turn,
            Vec3::new(WALL_LENGTH, 0.1, WALL_HEIGHT),
            box_shape(),
            te([0.55, 0.55, 0.58, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    // the lamps, warm white
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let half = (LAMPS_SIDE - 1) as f32 * 0.5 * LAMP_STEP;
    for row in 0..LAMPS_SIDE {
        for column in 0..LAMPS_SIDE {
            let place = centre + look * (row as f32 * LAMP_STEP - half) + across * (column as f32 * LAMP_STEP - half);
            objects.push(prim(
                next(),
                at(place, LAMP_HEIGHT),
                Quat::IDENTITY,
                Vec3::splat(0.06),
                sphere,
                te([1.0, 0.9, 0.75, 1.0], 0, true, 0.3),
                ExtraParams {
                    light: Some(LightParams {
                        color: [1.0, 0.9, 0.75, 1.0],
                        radius: 3.0,
                        cutoff: 0.0,
                        falloff: 0.75,
                    }),
                    ..Default::default()
                },
                "",
            ));
        }
    }
    log::info!("demo lamp rows: {} prims", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}
