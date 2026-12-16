//! AURORA_DEMO_LOD_FADE=1: smooth changes of level of detail
//! (scene/lod_fade.rs). Two rows of shapes stand along our avatar's path,
//! ahead of the start position: spheres on the left, tori on the right, from
//! 0.25 m to 2.4 m (laid out for the default LOD factor, 2). Once the
//! loading screen is gone the avatar walks forward for 4 s, then back for
//! 4 s, and again (by the clock, the same at any frame rate): as the camera
//! comes nearer and goes away, the shapes cross their thresholds of level of
//! detail both ways.
//!
//! With smooth changes (the setting, or AURORA_LOD_FADE=1) a level fades
//! into the next through a dither for a quarter of a second, and a shape at
//! a threshold keeps its level until it is 10 % farther; with
//! AURORA_LOD_FADE=0 the levels swap at once, as in the other viewers.
//! `AURORA_DEMO_POS` moves the start, and the rows with it.

use super::{height, prim, shape, te};
use aurora_net::objects::ObjectUpdate;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use glam::{Quat, Vec3};

/// Local ids taken by `objects`.
pub const COUNT: u32 = 8;

/// The start look-at of AgentMovementComplete, (0.8, 0.4), normalised: the
/// direction the avatar walks.
const AHEAD: (f32, f32) = (0.894_427_2, 0.447_213_6);

/// Each shape's distance ahead of the start and its size (m), for both
/// rows. With the default LOD factor (2) a shape of size `s` changes level
/// about 8.6 s, 35 s and 70 s from the camera (scene/mod.rs `lod_for`, its
/// radius half its diagonal); the camera, 3.5 m behind the avatar, comes
/// from about 3.5 m behind the start to 9 m past it: each shape crosses one
/// threshold both ways, its margin included (from level 3 to 2, the second
/// from 2 to 1).
const STEPS: [(f32, f32); 4] = [(8.0, 0.8), (12.0, 0.25), (17.0, 1.5), (24.0, 2.4)];

/// How far the rows stand on each side of the path (m).
const SIDE: f32 = 3.5;

/// Seconds the avatar walks one way before it turns back.
const LEG: f32 = 4.0;

pub fn enabled() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO").is_ok_and(|v| v.trim() == "1") && std::env::var_os("AURORA_DEMO_LOD_FADE").is_some()
    });
    *ON
}

/// Whether the avatar walks forward (else back) `secs` seconds after the
/// walk started.
pub fn forward(secs: f32) -> bool {
    ((secs.max(0.0) / LEG) as u64).is_multiple_of(2)
}

/// The start position on the ground (AURORA_DEMO_POS, as demo.rs reads it).
fn start() -> (f32, f32) {
    std::env::var("AURORA_DEMO_POS")
        .ok()
        .and_then(|v| {
            let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            (p.len() >= 2).then(|| (p[0], p[1]))
        })
        .unwrap_or((132.0, 126.0))
}

/// The two rows, from local id `first`.
pub fn objects(first: u32) -> Vec<ObjectUpdate> {
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let torus = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE, 175, 0, 0);
    let (sx, sy) = start();
    let (ax, ay) = AHEAD;
    // (left of the path: the ahead direction turned a quarter turn)
    let (lx, ly) = (-ay, ax);
    let facing = Quat::from_rotation_z(ay.atan2(ax));
    let mut out = Vec::with_capacity(COUNT as usize);
    let mut id = first;
    for (i, &(along, size)) in STEPS.iter().enumerate() {
        let hue = i as f32 / STEPS.len() as f32 * std::f32::consts::TAU;
        let color = [
            0.55 + 0.4 * hue.cos(),
            0.55 + 0.4 * (hue + 2.1).cos(),
            0.55 + 0.4 * (hue + 4.2).cos(),
            1.0,
        ];
        for (side, volume) in [(1.0, sphere), (-1.0, torus)] {
            let (x, y) = (sx + ax * along + lx * SIDE * side, sy + ay * along + ly * SIDE * side);
            // (a torus's ring stands upright, its hole toward the camera)
            out.push(prim(
                id,
                Vec3::new(x, y, height(x, y) + 0.3 + size * 0.5),
                facing,
                Vec3::splat(size),
                volume,
                te(color, 1, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walk_turns_back_every_leg() {
        assert!(forward(0.0));
        assert!(forward(LEG - 0.01));
        assert!(!forward(LEG + 0.01));
        assert!(!forward(2.0 * LEG - 0.01));
        assert!(forward(2.0 * LEG + 0.01));
        // (a clock read before the start)
        assert!(forward(-1.0));
    }

    #[test]
    fn both_rows_take_their_ids_in_turn() {
        let objects = objects(40);
        assert_eq!(objects.len(), COUNT as usize);
        let ids: Vec<u32> = objects.iter().map(|o| o.local_id).collect();
        assert_eq!(ids, (40..40 + COUNT).collect::<Vec<_>>());
    }
}
