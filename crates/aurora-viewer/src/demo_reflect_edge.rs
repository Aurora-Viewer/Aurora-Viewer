//! AURORA_DEMO_REFLECT_EDGE=1|edge|turn|up: a matte pillar and a cube standing
//! in the sun before a mirror laid on the ground, for the ray-traced
//! reflections of what the view shows only in part (aurora-render
//! rt_reflect.wgsl `seen`, `hit_sent`).
//!
//! A reflected point the view shows takes the screen's colour, one it does
//! not show is shaded by the reflections themselves. The two must agree: a
//! pillar that leaves the screen as the view turns otherwise changes its
//! reflection on the floor before it, a band that moves with the view.
//!
//! In an open place (11 m along the start view's direction from 80,100,
//! where nothing else of the plaza stands): a level, pale, matte plate, on it
//! a slab of polished metal (a roughness of 0.05, a mirror) and behind the
//! slab a warm pillar 3 m high and a red cube, lit by the sun and by the
//! light the plate bounces onto them. The slab mirrors the faces of both
//! that the view shows. `1`: the whole pillar is on screen, its reflection
//! the screen's colour. `edge`: the view looks down at the mirror, the
//! pillar's foot alone at the top of the screen, its reflection the
//! reflections' own shading. `turn`: the view turns from the first to the
//! second over frames 600 to 840 of an automated capture, for the
//! reflection as the pillar leaves the screen. `up`: the view is level, the
//! pillar's upper half on screen and the mirror under it: the pillar's
//! indirect light must be the one of `1`, where the view shows the mirror
//! that bounces it (rt_gi.wgsl `seen_before`, gi_hit.wgsl
//! `gi_hit_radiance`). With
//! `AURORA_RT_REFLECT_OWN=1` the first view takes the reflections' own
//! shading too: the two captures of `1`, with and without it, differ in the
//! mirror by what a reflection changes by at the screen's edge.
//!
//! AURORA_DEMO_POS="x,y" puts it 11 m ahead of another place. An automated
//! capture holds the view (`view`) as AURORA_DEMO_LAMP_ROWS's;
//! AURORA_DEMO_CAM replaces it.

use super::{HANDLE, MAT_PBR_METAL, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::{LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::te::{BLANK_TEXTURE, TextureEntry};
use glam::{Quat, Vec3};
use std::sync::Arc;

const FIRST_ID: u32 = 85_200;
/// The plate's side, how deep it goes under its top (the ground slopes
/// under it), and the pillar's width and height (m).
const PLATE: f32 = 12.0;
const PLATE_DEPTH: f32 = 4.0;
const PILLAR_WIDTH: f32 = 1.2;
/// The mirror slab: how wide across the view and how long along it (m).
const MIRROR: (f32, f32) = (7.0, 4.0);
const PILLAR_HEIGHT: f32 = 3.0;

/// The scenario's views.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The whole pillar in view.
    Whole,
    /// Down at the mirror, the pillar's foot at the top of the screen.
    Edge,
    /// From the first to the second, over `TURN`.
    Turn,
    /// Level, the mirror under the screen.
    Up,
}

/// The frames over which `turn` turns the view.
const TURN: (u64, u64) = (600, 840);

fn mode() -> Option<Mode> {
    match std::env::var("AURORA_DEMO_REFLECT_EDGE").ok()?.trim() {
        "1" => Some(Mode::Whole),
        "edge" => Some(Mode::Edge),
        "turn" => Some(Mode::Turn),
        "up" => Some(Mode::Up),
        _ => None,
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
        .map_or(Vec3::new(80.0, 100.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let centre = start + look * 11.0;
    (look, centre, height(centre.x, centre.y) + 1.2)
}

/// The scenario's view, eye and target: `turned` 0 at the whole pillar, 1
/// down at the mirror. The pillar stands 2 m past the plate's centre, the
/// mirror before it; the eye is 5 m before the centre and 4.5 m up.
fn view_of(turned: f32) -> (Vec3, Vec3) {
    let (look, centre, level) = layout();
    let floor = Vec3::new(centre.x, centre.y, level);
    let whole = floor + look * 2.0 + Vec3::Z * 1.5;
    let down = floor - look * 2.6;
    (floor - look * 5.0 + Vec3::Z * 4.5, whole.lerp(down, turned))
}

/// How far `turn` has turned at `frame`: eased, 0 before `TURN` and 1 after.
fn turned_at(frame: u64) -> f32 {
    let t = (frame.saturating_sub(TURN.0) as f32 / (TURN.1 - TURN.0) as f32).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The capture's view at arrival.
pub fn view() -> Option<(Vec3, Vec3)> {
    match mode()? {
        Mode::Edge => Some(view_of(1.0)),
        Mode::Up => {
            let (look, _, _) = layout();
            let eye = view_of(0.0).0;
            Some((eye, eye + look * 10.0))
        }
        Mode::Whole | Mode::Turn => Some(view_of(0.0)),
    }
}

/// `turn`'s view at `frame`, None in the other modes.
pub fn turning(frame: u64) -> Option<(Vec3, Vec3)> {
    (mode()? == Mode::Turn).then(|| view_of(turned_at(frame)))
}

pub fn events() -> Vec<NetEvent> {
    if mode().is_none() {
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
    // the plate: pale and matte, its top at `level`
    objects.push(prim(
        next(),
        at(centre, -PLATE_DEPTH * 0.5),
        turn,
        Vec3::new(PLATE, PLATE, PLATE_DEPTH),
        box_shape(),
        te([0.7, 0.7, 0.68, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    // the mirror: a slab of polished metal on the plate, from the pillar's
    // foot towards the view
    let mut white = TextureEntry::default();
    for f in white.faces.iter_mut() {
        f.texture = BLANK_TEXTURE;
        f.color = [1.0, 1.0, 1.0, 1.0];
    }
    objects.push(prim(
        next(),
        at(
            centre + look * (2.0 - PILLAR_WIDTH * 0.5 - MIRROR.1 * 0.5 - 0.05) + across * 1.0,
            0.01,
        ),
        turn,
        Vec3::new(MIRROR.1, MIRROR.0, 0.02),
        box_shape(),
        Arc::new(white),
        ExtraParams {
            render_materials: (0..6).map(|f| (f, MAT_PBR_METAL[0])).collect(),
            ..Default::default()
        },
        "",
    ));
    // the pillar, warm and matte, and a red cube beside it
    objects.push(prim(
        next(),
        at(centre + look * 2.0, PILLAR_HEIGHT * 0.5),
        turn,
        Vec3::new(PILLAR_WIDTH, PILLAR_WIDTH, PILLAR_HEIGHT),
        box_shape(),
        te([0.85, 0.62, 0.25, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    objects.push(prim(
        next(),
        at(centre + look * 2.0 + across * 2.4, 0.5),
        turn,
        Vec3::splat(1.0),
        box_shape(),
        te([0.8, 0.2, 0.2, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    log::info!("demo reflect edge: {} prims", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_turn_starts_at_the_whole_view_and_ends_down_at_the_mirror() {
        assert_eq!(turned_at(0), 0.0);
        assert_eq!(turned_at(TURN.0), 0.0);
        assert!((turned_at((TURN.0 + TURN.1) / 2) - 0.5).abs() < 1e-6);
        assert_eq!(turned_at(TURN.1), 1.0);
        assert_eq!(turned_at(TURN.1 + 500), 1.0);
        // eased: it never turns back
        let mut last = 0.0;
        for frame in TURN.0..=TURN.1 {
            let t = turned_at(frame);
            assert!(t >= last);
            last = t;
        }
    }
}
