//! AURORA_DEMO_KEPT_LAMPS=<n>[,<seconds>][,slide][,still][,shuttle][,bench]: sixteen ceiling
//! projectors over a floor full of things that stand still, for the
//! projectors' shadow maps kept from frame to frame (aurora-render
//! held_projectors.rs, `AURORA_KEPT_LAMPS`).
//!
//! Along the start view, from 4 m to 18 m ahead and 16 m up, over what the
//! plaza holds: a pale plate, sixteen projectors in a 4 by 4 grid 3 m apart,
//! 4 m above it and shining down, `n` small spheres standing still in their
//! beams (1500 with `1`), and six boxes that spin, whose shadows turn over
//! the kept ones. With `seconds`, an orange crate above the spheres changes
//! size that often, as one edited in place: its shadow is the new size in
//! the same frame, and the maps of the projectors it stands under are drawn
//! whole until they settle again (in a run that captures a frame, the
//! seconds are frames, 60 to a second). `slide`: the crate stands under one
//! of the projectors, keeps its size, and its texture slides that often
//! instead, as a script steps one on a
//! timer: under half a second, its maps are kept without it. `still`: no box spins, so that a
//! capture of the same frame is the same picture with the maps kept and
//! drawn whole. `shuttle`: a green box goes to and fro under four of the
//! projectors, placed again at each frame as a script steps an object; in a
//! run that captures a frame its place is that frame's, for the same
//! comparison of what moves. `bench`: the viewer exits after 50 seconds,
//! for a measure over seconds 15 to 45.
//!
//! From the start position, or AURORA_DEMO_POS="x,y", at night
//! (AURORA_DEMO_TOD=4), with `AURORA_PROJECTOR_SHADOW_LIMIT=16` for all
//! sixteen maps. The view is held from above the avatar; AURORA_DEMO_CAM
//! replaces it.

use super::{BLANK_TEXTURE, HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_net::objects::TerseUpdate;
use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::{ExtraParams, LightParams};
use glam::{Quat, Vec3};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

const FIRST_ID: u32 = 89_000;
/// The box that goes to and fro (`shuttle`).
const SHUTTLE_ID: u32 = FIRST_ID;
/// The crate that changes size (`seconds`).
const CRATE_ID: u32 = FIRST_ID + 1;
/// The projectors' grid: this many on a side, this far apart (m), this high
/// above the plate (m), each reaching this far.
const LAMPS_SIDE: u32 = 4;
const LAMP_STEP: f32 = 3.0;
const LAMP_HEIGHT: f32 = 4.0;
const LAMP_REACH: f32 = 10.0;
/// The plate's side (m), and how far above the ground its top is: over the
/// plaza's own objects.
const PLATE: f32 = 14.0;
const PLATE_UP: f32 = 16.0;
/// The spheres of `1`, and the most there can be.
const SPHERES: u32 = 1500;
const MOST_SPHERES: u32 = 20_000;
/// The boxes that spin.
const SPINNERS: u32 = 6;

/// What is asked for: how many spheres, every how many seconds the crate
/// changes size (0: never), whether nothing spins, whether a box goes to and
/// fro, and whether the viewer exits after the measure.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scenario {
    spheres: u32,
    seconds: f32,
    slide: bool,
    still: bool,
    shuttle: bool,
    bench: bool,
}

fn parse(value: &str) -> Option<Scenario> {
    let mut parts = value.split(',').map(str::trim);
    let spheres = match parts.next()?.parse::<u32>().ok()? {
        0 => return None,
        1 => SPHERES,
        n => n.min(MOST_SPHERES),
    };
    let mut scenario = Scenario {
        spheres,
        seconds: 0.0,
        slide: false,
        still: false,
        shuttle: false,
        bench: false,
    };
    for part in parts {
        match part.parse::<f32>() {
            Ok(seconds) if seconds > 0.0 => scenario.seconds = seconds,
            _ => {
                scenario.slide |= part == "slide";
                scenario.still |= part == "still";
                scenario.shuttle |= part == "shuttle";
                scenario.bench |= part == "bench";
            }
        }
    }
    Some(scenario)
}

fn scenario() -> Option<Scenario> {
    static S: OnceLock<Option<Scenario>> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse(&std::env::var("AURORA_DEMO_KEPT_LAMPS").ok()?)
    })
}

/// Where the scene stands: the start view's direction, the plate's centre
/// and its top's height.
fn layout() -> (Vec3, Vec3, f32) {
    // the start view, as AURORA_DEMO_LAMP_ROWS has it
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let start = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let centre = start + look * 11.0;
    (look, centre, height(centre.x, centre.y) + PLATE_UP)
}

/// The view, eye and target: from 7 m above the plate and 12 m before its
/// centre, down at it.
pub fn view() -> Option<(Vec3, Vec3)> {
    scenario()?;
    let (look, centre, level) = layout();
    let target = Vec3::new(centre.x, centre.y, level);
    Some((target - look * 12.0 + Vec3::Z * 7.0, target))
}

/// `bench`: fifty seconds have passed since the first call.
pub fn bench_done() -> bool {
    static START: OnceLock<Option<Instant>> = OnceLock::new();
    START
        .get_or_init(|| scenario().filter(|s| s.bench).map(|_| Instant::now()))
        .is_some_and(|start| start.elapsed().as_secs() >= 50)
}

/// A number from 0 to 1 for sphere `k`, the same at each launch.
fn spread(k: u32, salt: u32) -> f32 {
    let mut h = k.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65535.0
}

/// Where sphere `k` stands on the plate (along the view, across it, above
/// the plate) and its diameter (m).
fn sphere(k: u32) -> (Vec3, f32) {
    let size = 0.12 + 0.2 * spread(k, 3);
    let half = PLATE * 0.5 - 0.5;
    let at = Vec3::new(
        (spread(k, 0) * 2.0 - 1.0) * half,
        (spread(k, 1) * 2.0 - 1.0) * half,
        size * 0.5 + 1.8 * spread(k, 2),
    );
    (at, size)
}

/// Where the shuttle is after `seconds` (along the view, across it, above
/// the plate): under the second row of projectors, from one side of the
/// plate to the other and back in eight seconds.
fn shuttle_at(seconds: f32) -> Vec3 {
    let turn = (seconds / 8.0).fract();
    let to_and_fro = 1.0 - (turn * 2.0 - 1.0).abs();
    Vec3::new(-0.5 * LAMP_STEP, (to_and_fro * 2.0 - 1.0) * 5.0, 3.3)
}

/// Where the crate stands (along the view, across it, above the plate):
/// over the spheres, between the boxes that spin.
const CRATE_AT: Vec3 = Vec3::new(0.0, 0.0, 3.0);
/// Its two sizes (m).
const CRATE_SIZES: [f32; 2] = [0.6, 1.2];
/// Where it stands with `slide`, when it stays small: right under one of
/// the projectors, in its beam.
const SLIDE_AT: Vec3 = Vec3::new(0.5 * LAMP_STEP, 0.5 * LAMP_STEP, 2.0);
/// The projectors' field of view (radians).
const LAMP_FOV: f32 = 1.4;

pub fn events() -> Vec<NetEvent> {
    let Some(scenario) = scenario() else {
        return Vec::new();
    };
    let (look, centre, level) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let at = |p: Vec3| Vec3::new(centre.x, centre.y, level) + look * p.x + across * p.y + Vec3::Z * p.z;
    let turn = Quat::from_rotation_z(look.y.atan2(look.x));
    let box_shape = || shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let ball = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let mut objects = Vec::new();
    // the crate, then the plate: plain, pale and matte, its top at `level`
    objects.push(crate_prim(0, scenario.slide));
    if scenario.shuttle {
        objects.push(prim(
            SHUTTLE_ID,
            at(shuttle_at(0.0)),
            turn,
            Vec3::new(0.8, 0.8, 0.3),
            box_shape(),
            te([0.2, 0.7, 0.3, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    let mut id = CRATE_ID;
    let mut next = || {
        id += 1;
        id
    };
    objects.push(prim(
        next(),
        at(Vec3::new(0.0, 0.0, -0.6)),
        turn,
        Vec3::new(PLATE, PLATE, 1.2),
        box_shape(),
        te([0.8, 0.8, 0.78, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    // the projectors, warm white, shining straight down
    let half = (LAMPS_SIDE - 1) as f32 * 0.5 * LAMP_STEP;
    for row in 0..LAMPS_SIDE {
        for column in 0..LAMPS_SIDE {
            let place = Vec3::new(row as f32 * LAMP_STEP - half, column as f32 * LAMP_STEP - half, LAMP_HEIGHT);
            objects.push(prim(
                next(),
                at(place),
                Quat::IDENTITY,
                Vec3::new(0.3, 0.3, 0.1),
                box_shape(),
                te([1.0, 0.9, 0.75, 1.0], 0, true, 0.0),
                ExtraParams {
                    light: Some(LightParams {
                        color: [1.0, 0.9, 0.75, 1.0],
                        radius: LAMP_REACH,
                        cutoff: 0.0,
                        falloff: 0.0,
                    }),
                    light_image: Some(aurora_prim::extra::LightImageParams {
                        texture: BLANK_TEXTURE,
                        params: Vec3::new(LAMP_FOV, 0.0, 0.0),
                    }),
                    ..Default::default()
                },
                "",
            ));
        }
    }
    // what stands still in their beams
    for k in 0..scenario.spheres {
        let (place, size) = sphere(k);
        let grey = 0.45 + 0.4 * spread(k, 4);
        objects.push(prim(
            next(),
            at(place),
            Quat::IDENTITY,
            Vec3::splat(size),
            ball,
            te([grey, grey, grey * 0.95, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    // and what moves: boxes turning on themselves, between the projectors
    for k in 0..if scenario.still { 0 } else { SPINNERS } {
        let along = (k % 3) as f32 * LAMP_STEP - LAMP_STEP;
        let side = if k < 3 { -1.5 } else { 1.5 };
        let mut spinner = prim(
            next(),
            at(Vec3::new(along, side, 2.4)),
            turn,
            Vec3::new(1.6, 0.25, 0.25),
            box_shape(),
            te([0.3, 0.45, 0.8, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        spinner.angular_velocity = Vec3::Z * (0.8 + 0.3 * k as f32);
        objects.push(spinner);
    }
    log::info!(
        "demo kept lamps: {} prims, {} spheres, the crate changing every {} s",
        objects.len(),
        scenario.spheres,
        scenario.seconds
    );
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// The crate at one of its two sizes, as the simulator tells an object.
/// The crate at its `step`-th change: of its size, or of where its texture
/// lies (`slide`).
fn crate_prim(step: u32, slide: bool) -> aurora_net::objects::ObjectUpdate {
    let (look, centre, level) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let grown = !slide && step % 2 == 1;
    let stands = if slide { SLIDE_AT } else { CRATE_AT };
    let mut faces = te([0.95, 0.45, 0.1, 1.0], 0, false, 0.0);
    if let Some(entry) = std::sync::Arc::get_mut(&mut faces).filter(|_| slide) {
        for face in entry.faces.iter_mut() {
            face.offset_s = (step % 8) as f32 * 0.125 - 0.5;
        }
    }
    prim(
        CRATE_ID,
        Vec3::new(centre.x, centre.y, level) + look * stands.x + across * stands.y + Vec3::Z * stands.z,
        Quat::from_rotation_z(look.y.atan2(look.x)),
        Vec3::splat(CRATE_SIZES[usize::from(grown)]),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        faces,
        ExtraParams::default(),
        "",
    )
}

/// The crate's next size, once it is due: a full update of an object that
/// stays where it is, so that it stays one that stands still. (One that
/// moves is drawn with what moves for a while after, scene/shelter_hold.rs,
/// and a map's kept layer is not drawn again for it.)
///
/// `seconds`: the scenario's clock (`clock`).
pub fn tick(seconds: f32) -> Option<NetEvent> {
    static STEPS: AtomicU32 = AtomicU32::new(0);
    let scenario = scenario().filter(|s| s.seconds > 0.0)?;
    let due = (seconds / scenario.seconds) as u32;
    if STEPS.swap(due, Ordering::Relaxed) == due {
        return None;
    }
    Some(NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![crate_prim(due, scenario.slide)],
    })
}

/// The scenario's clock, in seconds. `capture_frame`: the frame's number
/// in a run that captures one, where it counts frames, 60 to a second: the
/// same frame then shows the same scene at each launch.
pub fn clock(capture_frame: Option<u64>) -> f32 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    match capture_frame {
        Some(frame) => frame as f32 / 60.0,
        None => STARTED.get_or_init(Instant::now).elapsed().as_secs_f32(),
    }
}

/// The shuttle's place at this frame (`shuttle`): a terse update with no
/// velocity, as an object a script steps sends.
pub fn shuttle(seconds: f32) -> Option<NetEvent> {
    scenario().filter(|s| s.shuttle)?;
    let (look, centre, level) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let place = shuttle_at(seconds);
    Some(NetEvent::TerseUpdates {
        handle: HANDLE,
        updates: vec![TerseUpdate {
            local_id: SHUTTLE_ID,
            state: 0,
            is_avatar: false,
            foot_plane: None,
            position: Vec3::new(centre.x, centre.y, level) + look * place.x + across * place.y + Vec3::Z * place.z,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            rotation: Quat::from_rotation_z(look.y.atan2(look.x)),
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_scenario() {
        let asked = |spheres, seconds, bench| {
            Some(Scenario {
                spheres,
                seconds,
                slide: false,
                still: false,
                shuttle: false,
                bench,
            })
        };
        assert_eq!(parse("1"), asked(SPHERES, 0.0, false));
        assert_eq!(parse("4000"), asked(4000, 0.0, false));
        assert_eq!(parse("4000,5"), asked(4000, 5.0, false));
        assert_eq!(parse("1,bench"), asked(SPHERES, 0.0, true));
        assert_eq!(parse("800, 2.5 ,bench"), asked(800, 2.5, true));
        assert_eq!(parse("9999999"), asked(MOST_SPHERES, 0.0, false));
        assert_eq!(parse("1,-2,x"), asked(SPHERES, 0.0, false));
        assert_eq!(
            parse("1,still,shuttle"),
            Some(Scenario {
                spheres: SPHERES,
                seconds: 0.0,
                slide: false,
                still: true,
                shuttle: true,
                bench: false
            })
        );
        assert_eq!(
            parse("1,0.1,slide"),
            Some(Scenario {
                spheres: SPHERES,
                seconds: 0.1,
                slide: true,
                still: false,
                shuttle: false,
                bench: false
            })
        );
        // the crate that slides keeps its size, and no two steps in a row
        // leave its texture where it lay
        let offsets: Vec<f32> = (0..9)
            .map(|step| crate_prim(step, true).texture_entry.map_or(9.0, |entry| entry.faces[0].offset_s))
            .collect();
        assert!(offsets.windows(2).all(|w| w[0] != w[1]) && offsets.iter().all(|o| (-1.0..=1.0).contains(o)));
        assert_eq!(crate_prim(1, true).scale, crate_prim(0, true).scale);
        // ... and stands whole in the beam of the projector above it
        let half = (LAMPS_SIDE - 1) as f32 * 0.5 * LAMP_STEP;
        let lamp = Vec3::new(2.0 * LAMP_STEP - half, 2.0 * LAMP_STEP - half, LAMP_HEIGHT);
        let (below, aside) = (lamp.z - SLIDE_AT.z, lamp.truncate().distance(SLIDE_AT.truncate()));
        assert!(
            aside + CRATE_SIZES[0] < below * (LAMP_FOV * 0.5).tan(),
            "{aside} m aside, {below} m below"
        );
        assert_ne!(crate_prim(1, false).scale, crate_prim(0, false).scale);
        assert_eq!(parse("0"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("bench"), None);
    }

    /// Every sphere stands on the plate, over it and under the projectors,
    /// and the crate hangs over them, clear of the boxes that spin.
    #[test]
    fn the_scene_stands_on_its_plate_under_its_lamps() {
        for k in 0..MOST_SPHERES {
            let (at, size) = sphere(k);
            assert!(
                at.x.abs() + size * 0.5 <= PLATE * 0.5 && at.y.abs() + size * 0.5 <= PLATE * 0.5,
                "{k}: {at}"
            );
            assert!(at.z - size * 0.5 >= -1e-6 && at.z + size * 0.5 < LAMP_HEIGHT, "{k}: {at}");
        }
        let half = CRATE_SIZES[1] * 0.5;
        let highest = (0..MOST_SPHERES).map(|k| sphere(k).0.z + sphere(k).1 * 0.5).fold(0.0, f32::max);
        assert!(CRATE_AT.z - half > highest && CRATE_AT.z + half < LAMP_HEIGHT, "{highest}");
        // the shuttle stays over the plate, above the boxes that spin and
        // under the projectors, and is back where it started after 8 s
        for tenth in 0..=160 {
            let at = shuttle_at(tenth as f32 * 0.1);
            assert!(at.y.abs() <= 5.0 && at.y.abs() + 0.4 < PLATE * 0.5 && at.z - 0.15 > 2.4 + 0.125 && at.z + 0.15 < LAMP_HEIGHT);
            // (beside the crate at its largest)
            assert!((at.x - CRATE_AT.x).abs() > 0.4 + half);
        }
        assert_eq!(shuttle_at(0.0), shuttle_at(8.0));
        assert!((shuttle_at(2.0).y).abs() < 1e-4 && shuttle_at(4.0).y == 5.0);
        // (the boxes turn 1.5 m to each side, 0.8 m out from their centre)
        assert!(CRATE_AT.y.abs() + half < 1.5 - 0.8);
        // the spheres are spread over the whole plate, not in a corner
        let mean = (0..SPHERES).map(|k| sphere(k).0).sum::<Vec3>() / SPHERES as f32;
        assert!(mean.x.abs() < 0.5 && mean.y.abs() < 0.5, "{mean}");
    }
}
