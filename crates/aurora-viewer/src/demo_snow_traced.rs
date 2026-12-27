//! AURORA_DEMO_SNOW_TRACED=1: a mirror, a shed and a wall in the lying snow
//! (with `AURORA_SNOW_LYING=1` and ray-traced reflections and indirect
//! light), for the snow on what the traced rays hit (aurora-render
//! rt_snow.wgsl).
//!
//! The snow is drawn over the view's pixels: a ray that lands where the view
//! does not show took the bare ground. In an open place (11 m along the
//! start view's direction from 80,100, as AURORA_DEMO_REFLECT_EDGE's, seen
//! from farther along it, the low sun behind the eye), on a level, pale
//! plate the snow lies on: a mirror of polished metal standing before the
//! view, tilted 10° down, so that its upper half shows the plate behind the
//! eye (off the screen) and its lower part the plate before it (on the
//! screen, the screen's colour): both must be white, with no seam between
//! them. Behind the eye stands a shed, a roof on a back wall: its floor,
//! seen in the mirror, stays bare, as the view shows it. Beside the mirror
//! a pale wall faces across the view: the snow before it, partly off the
//! screen, lights it from below. (The plate is a prim: the traced rays do
//! not meet the demo's terrain yet.)
//! `AURORA_RT_SNOW=0` leaves the snow out of the rays, `alt` switches it
//! every ten seconds.
//!
//! AURORA_DEMO_POS="x,y" puts it 11 m ahead of another place. An automated
//! capture holds the view (`view`); AURORA_DEMO_CAM replaces it.

use super::{HANDLE, MAT_PBR_METAL, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::{LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::te::{BLANK_TEXTURE, TextureEntry};
use glam::{Quat, Vec3};
use std::sync::Arc;

const FIRST_ID: u32 = 85_300;
/// The mirror: its width, its height and how far down it is tilted (m, °).
const MIRROR: (f32, f32) = (4.0, 2.8);
const MIRROR_TILT: f32 = 10.0;
/// How far the eye stands before the mirror, and the shed's centre behind
/// the eye (m).
const EYE_BACK: f32 = 6.0;
const SHED_BACK: f32 = 10.0;
/// The shed's side and its roof's height (m).
const SHED: f32 = 4.0;
const SHED_ROOF: f32 = 2.6;
/// The plate: how long along the view and how wide across it, how far it
/// reaches behind the mirror's foot, and how deep it goes under its top
/// (the ground slopes under it) (m).
const PLATE: (f32, f32) = (22.0, 14.0);
const PLATE_PAST: f32 = 2.0;
const PLATE_DEPTH: f32 = 4.0;

pub fn enabled() -> bool {
    std::env::var("AURORA_DEMO_SNOW_TRACED").is_ok_and(|v| v.trim() == "1")
}

/// Where the scene stands: the view's direction, the mirror's foot and the
/// plate's top. The view looks back along the start view's
/// direction, the low sun behind it: the ground the mirror shows is in the
/// sun, not in the mirror's own shadow.
fn layout() -> (Vec3, Vec3, f32) {
    let start_look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let look = -start_look;
    let start = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(80.0, 100.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let foot = start + start_look * 11.0;
    // the plate's top a little over the highest ground under it
    let ground = (0..=4)
        .map(|k| foot - look * (k as f32 * (PLATE.0 - PLATE_PAST) / 4.0))
        .map(|p| height(p.x, p.y))
        .fold(f32::MIN, f32::max);
    (look, foot, ground + 0.3)
}

/// The capture's view: at eye height, `EYE_BACK` before the mirror, at its
/// middle.
pub fn view() -> Option<(Vec3, Vec3)> {
    if !enabled() {
        return None;
    }
    let (look, foot, level) = layout();
    let eye = foot - look * EYE_BACK + Vec3::Z * (level + 1.7 - foot.z);
    let target = foot + Vec3::Z * (level + MIRROR.1 * 0.5 - foot.z);
    Some((eye, target))
}

/// The mirror's turn: facing the eye (along -look), tilted down.
fn mirror_turn(look: Vec3) -> Quat {
    let heading = Quat::from_rotation_z(look.y.atan2(look.x));
    // the box's thin side along its local x faces the view once turned;
    // a turn about its local y tips its face down
    heading * Quat::from_rotation_y(-MIRROR_TILT.to_radians())
}

pub fn events() -> Vec<NetEvent> {
    if !enabled() {
        return Vec::new();
    }
    let (look, foot, level) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let heading = Quat::from_rotation_z(look.y.atan2(look.x));
    let at = |p: Vec3, up: f32| Vec3::new(p.x, p.y, level + up);
    let box_shape = || shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut objects = Vec::new();
    let mut id = FIRST_ID;
    let mut next = || {
        id += 1;
        id
    };
    // the plate, pale and matte, its top at `level`
    let plate_centre = foot - look * (PLATE.0 * 0.5 - PLATE_PAST);
    objects.push(prim(
        next(),
        at(plate_centre, -PLATE_DEPTH * 0.5),
        heading,
        Vec3::new(PLATE.0, PLATE.1, PLATE_DEPTH),
        box_shape(),
        te([0.7, 0.7, 0.68, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    let mut white = TextureEntry::default();
    for f in white.faces.iter_mut() {
        f.texture = BLANK_TEXTURE;
        f.color = [1.0, 1.0, 1.0, 1.0];
    }
    objects.push(prim(
        next(),
        at(foot, MIRROR.1 * 0.5 + 0.1),
        mirror_turn(look),
        Vec3::new(0.05, MIRROR.0, MIRROR.1),
        box_shape(),
        Arc::new(white),
        ExtraParams {
            render_materials: (0..6).map(|f| (f, MAT_PBR_METAL[0])).collect(),
            ..Default::default()
        },
        "",
    ));
    // the shed behind the eye: a roof, and a wall at its back
    let shed = foot - look * SHED_BACK;
    let wood = te([0.45, 0.35, 0.28, 1.0], 0, false, 0.0);
    objects.push(prim(
        next(),
        at(shed, SHED_ROOF),
        heading,
        Vec3::new(SHED, SHED, 0.15),
        box_shape(),
        wood.clone(),
        ExtraParams::default(),
        "",
    ));
    objects.push(prim(
        next(),
        at(shed - look * (SHED * 0.5), SHED_ROOF * 0.5),
        heading,
        Vec3::new(0.15, SHED, SHED_ROOF),
        box_shape(),
        wood,
        ExtraParams::default(),
        "",
    ));
    // the pale wall beside the mirror, facing across the view
    objects.push(prim(
        next(),
        at(foot - look * 2.0 + across * 3.5, 1.25),
        heading,
        Vec3::new(3.0, 0.2, 2.5),
        box_shape(),
        te([0.6, 0.6, 0.62, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    log::info!("demo snow traced: a mirror, a shed and a wall, {} prims", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the ray from `eye` through `on` (a point of the mirror) lands
    /// on the ground at height `level`, mirrored by the mirror's face.
    fn lands(eye: Vec3, on: Vec3, normal: Vec3, level: f32) -> Option<Vec3> {
        let d = (on - eye).normalize();
        let r = d - 2.0 * d.dot(normal) * normal;
        (r.z < 0.0).then(|| on + r * ((level - on.z) / r.z))
    }

    #[test]
    fn the_mirror_shows_the_ground_behind_the_eye_and_before_it() {
        let look = Vec3::new(0.8, 0.4, 0.0).normalize();
        let level = 0.0;
        let foot = Vec3::ZERO;
        let eye = foot - look * EYE_BACK + Vec3::Z * 1.7;
        // its face toward the view: the box's local -x, tipped down
        let normal = mirror_turn(look) * -Vec3::X;
        assert!(normal.dot(-look) > 0.95 && normal.z < -0.1, "{normal}");
        let behind = |p: Vec3| (p - eye).dot(look) < 0.0;
        // the upper half lands behind the eye, off the screen...
        let open = lands(eye, foot + Vec3::Z * 2.05, normal, level).expect("it comes down");
        assert!(behind(open), "the upper half shows the ground behind the eye: {open}");
        // ...and near its top under the shed's roof
        let shed = foot - look * SHED_BACK;
        let under = lands(eye, foot + Vec3::Z * 2.35, normal, level).expect("it comes down");
        assert!((under - shed).dot(look).abs() < SHED * 0.5, "{under}");
        assert!((open - shed).dot(look) > SHED * 0.5, "{open} is out in the open");
        // and the lower part the ground before the eye, on the screen
        let low = lands(eye, foot + Vec3::Z * 0.3, normal, level).expect("it comes down");
        assert!(!behind(low), "the foot shows the ground before the eye: {low}");
    }
}
