//! A closed hall around the offline demo's crowd
//! (`AURORA_DEMO_HALL=1[,<seconds>]`): four walls and a roof in four panels,
//! on the ground, for the casters that no sunlight reaches
//! (`AURORA_SHADOW_OCCLUSION`). With `seconds`, a panel of the roof goes
//! away and comes back that often: what was hidden from the sun is lit from
//! one frame to the next.

use aurora_net::NetEvent;
use aurora_net::objects::TerseUpdate;
use glam::{Quat, Vec3};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

/// The hall's corner and its sides: the first 120 avatars of
/// `AURORA_DEMO_CROWD` stand inside (demo_crowd_skin.rs `origin`), not those
/// of `AURORA_DEMO_CROWD_SKIN`.
const CORNER: [f32; 2] = [130.0, 128.0];
const SIZE: [f32; 2] = [28.0, 22.0];
const THICK: f32 = 0.3;
/// The roof over the highest ground of the hall, which is not level, and the
/// walls' foot under the lowest.
const CLEAR: f32 = 4.0;
const FOOT: f32 = 1.0;
const PANELS: u32 = 4;
/// The panel that moves, by its place along x.
const MOVING: u32 = 1;
/// Local ids of the hall's prims, past those of the crowd.
const FIRST_ID: u32 = 2_300_000;
const MOVING_ID: u32 = FIRST_ID + MOVING;

/// Every how many seconds the panel moves, 0 for a hall that stays closed.
fn scenario() -> Option<f32> {
    static S: OnceLock<Option<f32>> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse(&std::env::var("AURORA_DEMO_HALL").ok()?)
    })
}

fn parse(value: &str) -> Option<f32> {
    let mut parts = value.split(',').map(str::trim);
    if parts.next()? != "1" {
        return None;
    }
    let every = parts.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
    Some(if every > 0.0 { every.clamp(0.1, 600.0) } else { 0.0 })
}

/// Centre of a roof panel whose underside is at `roof`; `away`: past the
/// hall's side.
fn panel(k: u32, roof: f32, away: bool) -> Vec3 {
    let width = SIZE[0] / PANELS as f32;
    let aside = if away { SIZE[1] + 4.0 } else { 0.0 };
    Vec3::new(
        CORNER[0] + (k as f32 + 0.5) * width,
        CORNER[1] + SIZE[1] / 2.0 + aside,
        roof + THICK / 2.0,
    )
}

/// The underside of the roof as `boxes` built it.
static ROOF: OnceLock<f32> = OnceLock::new();

/// The hall's boxes: local id, centre and size, the roof's panels first.
pub fn boxes(ground: impl Fn(f32, f32) -> f32) -> Vec<(u32, Vec3, Vec3)> {
    if scenario().is_none() {
        return Vec::new();
    }
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for i in 0..=SIZE[0] as u32 {
        for j in 0..=SIZE[1] as u32 {
            let z = ground(CORNER[0] + i as f32, CORNER[1] + j as f32);
            (low, high) = (low.min(z), high.max(z));
        }
    }
    let roof = *ROOF.get_or_init(|| high + CLEAR);
    parts(low - FOOT, roof)
}

fn parts(foot: f32, roof: f32) -> Vec<(u32, Vec3, Vec3)> {
    let [w, d] = SIZE;
    let middle = Vec3::new(CORNER[0] + w / 2.0, CORNER[1] + d / 2.0, (foot + roof) / 2.0);
    let mut out: Vec<(Vec3, Vec3)> = (0..PANELS)
        .map(|k| (panel(k, roof, false), Vec3::new(w / PANELS as f32, d + 2.0 * THICK, THICK)))
        .collect();
    let tall = roof - foot;
    for side in [-1.0, 1.0] {
        let x = Vec3::X * side * (w + THICK) / 2.0;
        out.push((middle + x, Vec3::new(THICK, d + 2.0 * THICK, tall)));
        let y = Vec3::Y * side * (d + THICK) / 2.0;
        out.push((middle + y, Vec3::new(w, THICK, tall)));
    }
    out.into_iter()
        .enumerate()
        .map(|(i, (at, size))| (FIRST_ID + i as u32, at, size))
        .collect()
}

/// The panel's next move, once it is due.
pub fn tick() -> Option<NetEvent> {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    static MOVES: AtomicU32 = AtomicU32::new(0);
    let every = scenario().filter(|s| *s > 0.0)?;
    let roof = *ROOF.get()?;
    let due = (STARTED.get_or_init(Instant::now).elapsed().as_secs_f32() / every) as u32;
    if MOVES.swap(due, Ordering::Relaxed) == due {
        return None;
    }
    Some(NetEvent::TerseUpdates {
        handle: super::HANDLE,
        updates: vec![TerseUpdate {
            local_id: MOVING_ID,
            state: 0,
            is_avatar: false,
            foot_plane: None,
            position: panel(MOVING, roof, due % 2 == 1),
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            rotation: Quat::IDENTITY,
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
        assert_eq!(parse("1"), Some(0.0));
        assert_eq!(parse("1,3"), Some(3.0));
        assert_eq!(parse("1,-2"), Some(0.0));
        assert_eq!(parse("1,x"), Some(0.0));
        assert_eq!(parse("0"), None);
        assert_eq!(parse(""), None);
    }

    /// No sunlight comes in between the panels nor over the walls, and the
    /// panel that moves is the one the move names.
    #[test]
    fn the_hall_is_closed() {
        let all = parts(20.0, 30.0);
        let (id, at, _) = all[MOVING as usize];
        assert_eq!((id, at), (MOVING_ID, panel(MOVING, 30.0, false)));
        let covered = |x: f32, y: f32| {
            all[..PANELS as usize]
                .iter()
                .filter(|(_, at, size)| (x - at.x).abs() <= size.x / 2.0 && (y - at.y).abs() <= size.y / 2.0)
                .count()
        };
        for i in 0..=100 {
            for j in 0..=100 {
                let x = CORNER[0] + SIZE[0] * i as f32 / 100.0;
                let y = CORNER[1] + SIZE[1] * j as f32 / 100.0;
                assert!(covered(x, y) > 0, "{x}, {y}");
            }
        }
        // each side of the outline is behind a wall, the corners too
        let walls = &all[PANELS as usize..];
        let walled = |x: f32, y: f32| {
            walls
                .iter()
                .any(|(_, at, size)| (x - at.x).abs() <= size.x / 2.0 && (y - at.y).abs() <= size.y / 2.0)
        };
        for i in 0..=100 {
            let along = i as f32 / 100.0;
            for side in [-THICK / 2.0, THICK / 2.0] {
                let far = |k: usize| if side < 0.0 { side } else { SIZE[k] + side };
                assert!(walled(CORNER[0] + far(0), CORNER[1] + SIZE[1] * along), "{side}, {along}");
                assert!(walled(CORNER[0] + SIZE[0] * along, CORNER[1] + far(1)), "{along}, {side}");
            }
        }
        for (_, at, size) in walls {
            assert_eq!(
                (at.z - size.z / 2.0, at.z + size.z / 2.0),
                (20.0, 30.0),
                "a wall from its foot to the roof"
            );
        }
        // away, it leaves its place whole
        assert!(panel(MOVING, 30.0, true).y - all[MOVING as usize].2.y / 2.0 > CORNER[1] + SIZE[1]);
    }
}
