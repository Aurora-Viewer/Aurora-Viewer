//! AURORA_DEMO_FOOTSTEPS=snow|rain (`1`: snow): Aurora Weather's footsteps
//! (scene/footsteps.rs) heard from the first second to the last. The other
//! avatar (Violet Wolf, taken off the demo's block list for it) walks round
//! a 5 m circle about where our avatar arrives, for as long as the demo
//! runs, as the simulator would show it: a position ten times a second with
//! its velocity, facing its way, and the walk signalled. The weather is set
//! for it unless `AURORA_SNOW`, `AURORA_SNOW_LYING` or `AURORA_RAIN` say
//! otherwise: snow falling and 0.8 lying, or heavy rain (its puddles stand
//! within seconds).

use super::*;
use std::sync::OnceLock;

/// The walk's radius (m) and pace (m/s).
const RADIUS: f32 = 5.0;
const PACE: f32 = 1.4;
/// Frames between two positions (the demo's 60 a second).
const EVERY: u64 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Snow,
    Rain,
}

/// The scenario's weather, if it is on.
pub fn mode() -> Option<Mode> {
    static M: OnceLock<Option<Mode>> = OnceLock::new();
    *M.get_or_init(|| match std::env::var("AURORA_DEMO_FOOTSTEPS").ok()?.trim() {
        "1" | "snow" => Some(Mode::Snow),
        "rain" => Some(Mode::Rain),
        _ => None,
    })
}

/// Where the walker is at `t` s about `centre`, its velocity and its facing.
fn on_circle(centre: Vec3, t: f32) -> (Vec3, Vec3, Quat) {
    let angle = t * PACE / RADIUS;
    let (s, c) = angle.sin_cos();
    let pos = centre + Vec3::new(c, s, 0.0) * RADIUS;
    let velocity = Vec3::new(-s, c, 0.0) * PACE;
    (pos, velocity, Quat::from_rotation_z(angle + std::f32::consts::FRAC_PI_2))
}

/// Each frame: the walker's position and, once, its walk.
pub fn tick(world: &mut crate::world::World, frame: u64) {
    if mode().is_none() || !frame.is_multiple_of(EVERY) {
        return;
    }
    static CENTRE: OnceLock<Vec3> = OnceLock::new();
    static STARTED: OnceLock<u64> = OnceLock::new();
    let Some(idx) = world.objects.index_of_uuid(&DEMO_LOUP) else {
        return;
    };
    let Some(o) = world.objects.get(idx) else {
        return;
    };
    let (key, state) = (o.key, o.state);
    let centre = *CENTRE.get_or_init(|| world.agent.position);
    let start = *STARTED.get_or_init(|| {
        log::info!("demo footsteps: the walker starts at frame {frame}, round {centre:?}");
        frame
    });
    let (mut pos, velocity, rotation) = on_circle(centre, (frame - start) as f32 / 60.0);
    let floor = floor_at(pos.x, pos.y);
    pos.z = floor + 0.84;
    world.apply(NetEvent::TerseUpdates {
        handle: key.region,
        updates: vec![aurora_net::objects::TerseUpdate {
            local_id: key.local_id,
            state,
            is_avatar: true,
            foot_plane: Some(Vec3::Z.extend(floor)),
            position: pos,
            velocity,
            acceleration: Vec3::ZERO,
            rotation,
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
        }],
    });
    if frame == start {
        world.apply(NetEvent::AvatarAnimations {
            avatar: DEMO_LOUP,
            anims: vec![(crate::own_motion::ANIM_WALK, frame as i32)],
            sources: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walker_keeps_to_its_circle_facing_its_way() {
        for t in [0.0, 3.3, 17.0, 600.0] {
            let (pos, velocity, rotation) = on_circle(Vec3::new(128.0, 128.0, 30.0), t);
            assert!((pos.truncate().distance(glam::Vec2::new(128.0, 128.0)) - RADIUS).abs() < 1e-3);
            assert!((velocity.length() - PACE).abs() < 1e-4);
            assert!((rotation * Vec3::X).distance(velocity / PACE) < 1e-3, "{t}");
        }
    }
}
