//! AURORA_DEMO_THIN_SHADOWS=1|turn|slit: thin rods and wire loops over a pale
//! slab, or two sheets a hairline apart, for the shadows of parts thinner
//! than a pixel and the lines of sunlight as thin (aurora-render
//! rt_lights.wgsl, the sun's rays and their history).
//!
//! A parked vehicle's brackets, cables and tread cast shadows a fraction of
//! a pixel wide once seen from a few metres, along the ground. A ray to the
//! sun meets such a shadow on one frame and misses it on the next: it must
//! come out as a steady line, as dark as the share of each pixel it covers,
//! not as dashes, nor as dots that change with every frame while the view
//! moves.
//!
//! 7 m along the start view (use AURORA_DEMO_POS="80,100", open land), on a
//! 9 × 12 m slab: to one side four rods 12 cm over it, 2, 4, 8 and 16 mm
//! thick (sharp shadows, the thinnest well under a pixel); to the other
//! four rods 80 cm over it, 4, 8, 16 and 32 mm thick (their penumbra wider
//! than they are); further, two rods along the view, 4 and 10 mm thick; and
//! nearer, two flat wire loops, their wires 9 and 4.5 mm, 5 and 2.5 mm. The
//! rods are turned 8 degrees, so that their shadows cross the screen's rows.
//! With AURORA_DEMO_SUN="207,60" the shadows lie clear of their parts.
//!
//! An automated capture holds the view (`view`) as AURORA_DEMO_LAMP_ROWS's:
//! from 1.2 m over the slab's near edge, down along it, as from under a
//! vehicle. `turn`: from frame 600 the view turns from side to side over the
//! parts and back, four to five pixels a frame, for a frame taken in motion.
//! AURORA_DEMO_CAM replaces the view.
//!
//! `slit`: no rods: two sheets 2 mm thick side by side 1 m over the slab,
//! 2 mm apart across the view. Under AURORA_DEMO_SUN="207,60" about 1 mm of
//! sunlight passes between them, and draws a line in their shade that
//! covers a few hundredths of each pixel it crosses, seen from 2 m, low
//! along the slab: most frames' rays all miss it. It must come out as a
//! faint, even line, not as bright dots with gaps between them. The view is
//! still until frame 600, then drifts on and to the side and back.

use super::{HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::{LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE};
use glam::{Quat, Vec3};

const FIRST_ID: u32 = 85_400;
/// The slab: along the view, across it, and its thickness (m).
const SLAB: Vec3 = Vec3::new(9.0, 12.0, 0.2);
/// How far the rods are turned from the view's across (degrees).
const SKEW: f32 = 8.0;
/// A hollow of 95 %, the most a prim takes: a square's walls are then a
/// fortieth of its sides.
const HOLLOW: u16 = 47_500;

/// `slit`'s sheets: how high over the slab, how thick, how far apart, and
/// what both cover together, along the view and across it (m).
const SHEET_HEIGHT: f32 = 1.0;
const SHEET_THICK: f32 = 0.002;
const SHEET_GAP: f32 = 0.002;
const SHEETS: (f32, f32) = (5.0, 5.0);

/// A part over the slab: its centre (x along the view, y across it, z over
/// the slab's top), its size, and whether it is a hollow loop.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    at: Vec3,
    size: Vec3,
    loop_: bool,
}

fn parts() -> Vec<Part> {
    let rod = |x: f32, y: f32, z: f32, long: Vec3, thick: f32| Part {
        at: Vec3::new(x, y, z),
        size: Vec3::select(long.cmpgt(Vec3::ZERO), long, Vec3::splat(thick)),
        loop_: false,
    };
    let mut parts = Vec::new();
    // low and sharp, on the left; high and soft, on the right
    for (i, mm) in [2.0, 4.0, 8.0, 16.0].into_iter().enumerate() {
        let x = -1.5 + 0.5 * i as f32;
        parts.push(rod(x, -1.6, 0.12, Vec3::new(0.0, 2.6, 0.0), mm * 0.001));
        parts.push(rod(x, 1.6, 0.8, Vec3::new(0.0, 2.6, 0.0), mm * 0.002));
    }
    // along the view
    parts.push(rod(1.8, -0.15, 0.3, Vec3::new(3.0, 0.0, 0.0), 0.004));
    parts.push(rod(1.8, 0.15, 0.3, Vec3::new(3.0, 0.0, 0.0), 0.01));
    // the wire loops, flat
    parts.push(Part {
        at: Vec3::new(-2.4, -0.4, 0.25),
        size: Vec3::new(0.36, 0.18, 0.006),
        loop_: true,
    });
    parts.push(Part {
        at: Vec3::new(-2.4, 0.4, 0.25),
        size: Vec3::new(0.2, 0.1, 0.004),
        loop_: true,
    });
    parts
}

/// `slit`'s two sheets, the gap between them across the view.
fn sheets() -> [Part; 2] {
    let wide = (SHEETS.0 - SHEET_GAP) * 0.5;
    [-1.0, 1.0].map(|side| Part {
        at: Vec3::new(side * (wide + SHEET_GAP) * 0.5, 0.0, SHEET_HEIGHT),
        size: Vec3::new(wide, SHEETS.1, SHEET_THICK),
        loop_: false,
    })
}

/// The scenario's views.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Still,
    /// Turning from side to side from `TURN_FROM` on.
    Turn,
    /// The sheets and their line of sunlight, drifting from `TURN_FROM` on.
    Slit,
}

/// The frame `turn` starts turning at, and the frames of one sweep from a
/// side to the other.
const TURN_FROM: u64 = 600;
const SWEEP: u64 = 180;

fn mode() -> Option<Mode> {
    match std::env::var("AURORA_DEMO_THIN_SHADOWS").ok()?.trim() {
        "1" => Some(Mode::Still),
        "turn" => Some(Mode::Turn),
        "slit" => Some(Mode::Slit),
        _ => None,
    }
}

/// Where the scene stands: the start view's direction and the middle of the
/// slab's top.
fn layout() -> (Vec3, Vec3) {
    let eye = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let at = eye + look * 7.0;
    (look, Vec3::new(at.x, at.y, height(at.x, at.y) + 0.2))
}

/// The view, eye and target: `side` -1 at the left end of the sweep, 1 at
/// the right, 0 over the middle.
fn view_of(side: f32) -> (Vec3, Vec3) {
    let (look, top) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    (top - look * 5.0 + Vec3::Z * 1.2, top - look * 0.8 + across * side)
}

/// `slit`'s view: from under the sheets, low along the slab, at the line of
/// sunlight 2 m on. `side` as `view_of`'s: -1 where it starts, 1 at the far
/// end of its drift, 0.4 m on and 0.3 m to the side.
fn slit_view(side: f32) -> (Vec3, Vec3) {
    let (look, top) = layout();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let eye = top - look * 1.4 + Vec3::Z * 0.25 + (look * 0.2 + across * 0.15) * (side + 1.0);
    (eye, eye + (look - Vec3::Z * 0.2) * 5.0)
}

/// Which side `turn` looks to at `frame`: -1 until `TURN_FROM`, then to 1
/// and back at an even pace.
fn side_at(frame: u64) -> f32 {
    let Some(since) = frame.checked_sub(TURN_FROM) else { return -1.0 };
    let t = (since % (2 * SWEEP)) as f32 / SWEEP as f32;
    if t <= 1.0 { 2.0 * t - 1.0 } else { 3.0 - 2.0 * t }
}

/// The capture's view at arrival.
pub fn view() -> Option<(Vec3, Vec3)> {
    Some(match mode()? {
        Mode::Still => view_of(0.0),
        Mode::Turn => view_of(-1.0),
        Mode::Slit => slit_view(-1.0),
    })
}

/// The view at `frame` of a scenario that moves it (`turn`, `slit`), None in
/// the still one.
pub fn turning(frame: u64) -> Option<(Vec3, Vec3)> {
    match mode()? {
        Mode::Still => None,
        Mode::Turn => Some(view_of(side_at(frame))),
        Mode::Slit => Some(slit_view(side_at(frame))),
    }
}

pub fn events() -> Vec<NetEvent> {
    let Some(mode) = mode() else {
        return Vec::new();
    };
    let (look, at) = layout();
    let top = at.z;
    let level = Quat::from_rotation_z(look.y.atan2(look.x));
    let turned = level * Quat::from_rotation_z(SKEW.to_radians());
    let box_shape = |hollow: u16| shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, hollow, 0);
    let mut objects = vec![prim(
        FIRST_ID,
        Vec3::new(at.x, at.y, top - SLAB.z * 0.5),
        level,
        SLAB,
        box_shape(0),
        te([0.8, 0.7, 0.5, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    )];
    let dark = [0.08, 0.08, 0.09, 1.0];
    let parts = if mode == Mode::Slit { sheets().to_vec() } else { parts() };
    for (i, part) in parts.into_iter().enumerate() {
        objects.push(prim(
            FIRST_ID + 1 + i as u32,
            Vec3::new(at.x, at.y, top) + turned * part.at,
            turned,
            part.size,
            box_shape(if part.loop_ { HOLLOW } else { 0 }),
            te(dark, 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    log::info!("demo thin shadows: {} prims", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_turn_sweeps_from_side_to_side_at_an_even_pace() {
        assert_eq!(side_at(0), -1.0);
        assert_eq!(side_at(TURN_FROM), -1.0);
        assert_eq!(side_at(TURN_FROM + SWEEP / 2), 0.0);
        assert_eq!(side_at(TURN_FROM + SWEEP), 1.0);
        assert_eq!(side_at(TURN_FROM + 2 * SWEEP), -1.0);
        let step = 2.0 / SWEEP as f32;
        for frame in TURN_FROM..TURN_FROM + 4 * SWEEP {
            let moved = (side_at(frame + 1) - side_at(frame)).abs();
            assert!((moved - step).abs() < 1e-5, "{frame}: {moved}");
        }
    }

    #[test]
    fn the_sheets_shade_the_slab_but_for_a_hairline() {
        let [left, right] = sheets();
        let gap = (right.at.x - right.size.x * 0.5) - (left.at.x + left.size.x * 0.5);
        assert!((gap - SHEET_GAP).abs() < 1e-6, "{gap}");
        assert!(gap < 0.005 && left.size.z <= gap);
        for s in [left, right] {
            // turned by `SKEW`, a sheet still stands over the slab
            let reach = s.at.truncate().length() + s.size.truncate().length() * 0.5;
            assert!(reach < SLAB.y * 0.5 && s.size.x * 0.5 + s.at.x.abs() < SLAB.x * 0.5, "{s:?}");
            assert!(!s.loop_ && s.at.z > 0.5);
        }
        // the drifting view stays under the sheets, over the slab
        for side in [-1.0, 0.0, 1.0] {
            let (eye, target) = slit_view(side);
            let (_, top) = layout();
            assert!((eye - top).truncate().length() < 2.0 && eye.z - top.z < SHEET_HEIGHT);
            assert!(target.z < eye.z);
        }
    }

    #[test]
    fn the_parts_stand_over_the_slab_and_are_thin() {
        let parts = parts();
        assert_eq!(parts.len(), 12);
        for p in &parts {
            // turned by `SKEW`, a part still stands over the slab
            let reach = p.at.truncate().length() + p.size.truncate().length() * 0.5;
            assert!(reach < SLAB.x * 0.5, "{p:?}");
            assert!(p.at.z > p.size.z);
            if p.loop_ {
                // a loop's wires: a fortieth of its sides
                assert!(p.size.x.max(p.size.y) / 40.0 < 0.01, "{p:?}");
            } else {
                // a rod: one long side, two thin ones
                let mut s = p.size.to_array();
                s.sort_by(f32::total_cmp);
                assert!(s[2] > 2.0 && s[1] <= 0.064 && s[0] == s[1], "{p:?}");
            }
        }
    }
}
