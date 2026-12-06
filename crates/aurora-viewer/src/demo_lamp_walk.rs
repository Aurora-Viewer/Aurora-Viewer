//! AURORA_DEMO_LAMP_WALK=1: a wall along our avatar's walk and three street
//! lamps on its other side, for the lamps' shadows of what moves and of what
//! stands (aurora-render rt_lights.wgsl, the share's history).
//!
//! From the start position (use AURORA_DEMO_POS="80,100", open land), along
//! the 8 m AURORA_DEMO_RT_WALK=1 walks from frame 700: a pale wall 12 m long
//! and 3.5 m high, 2 m to the walk's left, and three lamps 2 m up, 2.5 m to
//! its right, 3 m apart. Each lamp throws the avatar's shadow on the wall,
//! where the two others still light it: three shadows a third to a half as
//! dark as the wall, which sweep along it as the avatar walks. Between the
//! lamps and the wall, four posts 2.4 m high stand still: their shadows
//! cross on the wall and on the ground, each hiding one lamp of the three.
//! At night (AURORA_DEMO_TOD=4) the lamps are the light.
//!
//! AURORA_DEMO_LAMP_WALK=wide: in place of the three, one large lamp close
//! to the walk and lower, which throws the avatar's shadow on the wall
//! large and soft: the penumbra of a shadow that moves.
//!
//! An automated capture holds the view (`view`) as AURORA_DEMO_LAMP_ROWS's:
//! from behind the lamps, at the wall. AURORA_DEMO_CAM replaces it.

use super::{HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_net::objects::ObjectUpdate;
use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::{ExtraParams, LightParams};
use glam::{Quat, Vec3};

const FIRST_ID: u32 = 85_600;
/// The wall: along the walk, its thickness and its height (m), and how far
/// to the walk's left it stands.
const WALL: Vec3 = Vec3::new(12.0, 0.2, 3.5);
const WALL_SIDE: f32 = 2.0;
/// The lamps: how far to the walk's right, how high, how far along the walk
/// each stands (m), and their radius.
const LAMP_SIDE: f32 = 2.5;
const LAMP_HEIGHT: f32 = 2.0;
const LAMPS: [f32; 3] = [1.0, 4.0, 7.0];
const LAMP_RADIUS: f32 = 9.0;
// (each lamp reaches the wall across the walk)
const _: () = assert!(LAMP_RADIUS > LAMP_SIDE + WALL_SIDE + 1.0);
/// The large lamp of `wide`: how far to the walk's right, how high and how
/// far along the walk it stands, and its size (m).
const WIDE_LAMP: (f32, f32, f32, f32) = (1.2, 1.3, 4.0, 0.5);
/// The posts: how far along the walk each stands (m), their height and
/// thickness, and how far to the walk's right.
const POSTS: [f32; 4] = [0.2, 2.6, 5.4, 7.8];
const POST: (f32, f32) = (2.4, 0.12);
const POST_SIDE: f32 = 1.1;

pub fn enabled() -> bool {
    std::env::var("AURORA_DEMO_LAMP_WALK").is_ok_and(|v| matches!(v.trim(), "1" | "wide"))
}

fn wide() -> bool {
    std::env::var("AURORA_DEMO_LAMP_WALK").is_ok_and(|v| v.trim() == "wide")
}

/// Where the walk starts, its direction, and the ground's level at its
/// middle.
fn layout() -> (Vec3, Vec3, f32) {
    let start = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    // (app/double_click.rs `demo_rt_walk_steps`)
    let along = Vec3::new(8.0, 1.0, 0.0).normalize();
    let middle = start + along * 4.0;
    (start, along, height(middle.x, middle.y))
}

/// The view an automated capture holds: from behind the lamps, at the wall.
pub fn view() -> Option<(Vec3, Vec3)> {
    enabled().then(|| {
        let (start, along, level) = layout();
        view_from(start, along, level)
    })
}

fn view_from(start: Vec3, along: Vec3, level: f32) -> (Vec3, Vec3) {
    let left = Vec3::new(-along.y, along.x, 0.0);
    let middle = start + along * 4.0;
    let eye = middle - left * 7.5 + Vec3::Z * (level + 2.2);
    let target = middle + left * WALL_SIDE + Vec3::Z * (level + 1.0);
    (eye, target)
}

pub fn events() -> Vec<NetEvent> {
    if !enabled() {
        return Vec::new();
    }
    let (start, along, level) = layout();
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: objects(start, along, level, wide()),
    }]
}

/// The wall, the posts and the lamps, in that order.
fn objects(start: Vec3, along: Vec3, level: f32, wide: bool) -> Vec<ObjectUpdate> {
    let left = Vec3::new(-along.y, along.x, 0.0);
    let turn = Quat::from_rotation_z(along.y.atan2(along.x));
    let at = |far: f32, side: f32, up: f32| start + along * far + left * side + Vec3::Z * (level + up);
    let square = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    // (the wall and the posts start under the ground: it is not level)
    let mut objects = vec![prim(
        FIRST_ID,
        at(4.0, WALL_SIDE + WALL.y * 0.5, WALL.z * 0.5 - 0.3),
        turn,
        WALL,
        square,
        te([0.8, 0.8, 0.78, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    )];
    for (far, id) in POSTS.into_iter().zip(FIRST_ID + 1..) {
        objects.push(prim(
            id,
            at(far, -POST_SIDE, POST.0 * 0.5 - 0.3),
            turn,
            Vec3::new(POST.1, POST.1, POST.0),
            square,
            te([0.3, 0.3, 0.32, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    // (side, height, along, size)
    let lamps: Vec<(f32, f32, f32, f32)> = if wide {
        vec![WIDE_LAMP]
    } else {
        LAMPS.iter().map(|&far| (LAMP_SIDE, LAMP_HEIGHT, far, 0.06)).collect()
    };
    for ((side, up, far, size), id) in lamps.into_iter().zip(FIRST_ID + 1 + POSTS.len() as u32..) {
        let extra = ExtraParams {
            light: Some(LightParams {
                color: [1.0, 0.9, 0.75, 1.0],
                radius: LAMP_RADIUS,
                cutoff: 0.0,
                falloff: 0.75,
            }),
            ..Default::default()
        };
        objects.push(prim(
            id,
            at(far, -side, up),
            Quat::IDENTITY,
            Vec3::splat(size),
            sphere,
            te([1.0, 0.9, 0.75, 1.0], 0, true, 0.3),
            extra,
            "",
        ));
    }
    objects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walk_passes_between_the_lamps_and_the_wall() {
        let start = Vec3::new(80.0, 100.0, 0.0);
        let along = Vec3::new(8.0, 1.0, 0.0).normalize();
        let left = Vec3::new(-along.y, along.x, 0.0);
        let level = 24.0;
        let objects = objects(start, along, level, false);
        assert_eq!(objects.len(), 1 + POSTS.len() + LAMPS.len());
        for (k, o) in objects.iter().enumerate() {
            assert_eq!(o.local_id, FIRST_ID + k as u32);
        }
        // how far to the walk's left a thing stands, and how far along it
        let side = |p: Vec3| (p - start).dot(left);
        let far = |p: Vec3| (p - start).dot(along);
        let (wall, rest) = objects.split_first().expect("the wall");
        let (posts, lamps) = rest.split_at(POSTS.len());
        assert!(wall.extra.light.is_none());
        assert!(side(wall.position) - WALL.y * 0.5 >= WALL_SIDE - 1e-3);
        // the wall runs the walk's 8 m and past both ends
        assert!(far(wall.position) - WALL.x * 0.5 < 0.0 && far(wall.position) + WALL.x * 0.5 > 8.0);
        for lamp in lamps {
            assert_eq!(lamp.extra.light.map(|l| l.radius), Some(LAMP_RADIUS));
            assert!((side(lamp.position) + LAMP_SIDE).abs() < 1e-3);
            assert!((0.0..=8.0).contains(&far(lamp.position)));
        }
        for post in posts {
            assert!(post.extra.light.is_none());
            // between the walk and the lamps: a post hides a lamp from the
            // wall, never the avatar from the view
            assert!(side(post.position) < -0.5 && side(post.position) > -LAMP_SIDE);
        }
        // the view: from behind the lamps, at the wall
        let (eye, target) = view_from(start, along, level);
        assert!(side(eye) < -LAMP_SIDE && side(target) > 0.0);
        assert!(eye.z > level && target.z > level);
        // `wide`: the same wall and posts, and one large lamp nearer the
        // walk than the three, on the view's side of it
        let wide = super::objects(start, along, level, true);
        assert_eq!(wide.len(), 1 + POSTS.len() + 1);
        for (a, b) in wide.iter().zip(&objects).take(1 + POSTS.len()) {
            assert_eq!((a.local_id, a.position, a.scale), (b.local_id, b.position, b.scale));
        }
        let lamp = &wide[1 + POSTS.len()];
        assert_eq!(lamp.extra.light.map(|l| l.radius), Some(LAMP_RADIUS));
        assert!(side(lamp.position) < -0.5 && side(lamp.position) > -LAMP_SIDE);
        assert!((0.0..=8.0).contains(&far(lamp.position)));
        assert!(lamp.scale.x > 4.0 * 0.06);
    }
}
