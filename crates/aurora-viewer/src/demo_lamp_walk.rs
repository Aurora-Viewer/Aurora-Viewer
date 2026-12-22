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
//! AURORA_DEMO_LAMP_WALK=crease or crease-low: on the wall, two balls one
//! over the other, 2 mm apart, and one lamp level with the crease between
//! them: a shadow cast from 2 mm away, which a ray started further off
//! its surface than that draws ragged or not at all (aurora-render
//! rt_view.wgsl `LIFT_LEAST`). Seen from above (`crease`) or from below
//! (`crease-low`), close.
//!
//! AURORA_DEMO_LAMP_WALK=ring: a ring of twelve lamps and twelve bars about
//! the avatar, which stands, and the view held close behind its head: many
//! lamps' shadows on blended hair and clothes (AURORA_DEMO_HAIR_CARDS,
//! AURORA_DEMO_SHEER; aurora-render rt_lights.wgsl `cs_layer_direct`).
//!
//! AURORA_DEMO_LAMP_WALK=back: the same view, and one lamp behind it, to
//! the left: the shadow of the hair on the clothes under it. `beam`: that
//! lamp a projector turned to the avatar.
//!
//! AURORA_DEMO_LAMP_WALK=guests: the three lamps, and the first three of
//! AURORA_DEMO_CROWD by the wall, two in their light and one behind its near
//! end, where none of them reaches: how an avatar drawn as an impostor
//! (AURORA_MAX_AVATARS=1) is lit by the lamps against one drawn in full.
//!
//! An automated capture holds the view (`view`) as AURORA_DEMO_LAMP_ROWS's:
//! from behind the lamps, at the wall. AURORA_DEMO_CAM replaces it.

use super::{HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_net::objects::ObjectUpdate;
use aurora_prim::extra::LightImageParams;
use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::te::BLANK_TEXTURE;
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

/// The two balls of `crease`: how far along the walk and how high the lower
/// one's centre, their radius, the gap between them and how far their
/// centres stand off the wall (m); and how far before them their lamp, and
/// the view (aside and up or down from the crease).
const CREASE: (f32, f32, f32, f32, f32) = (1.0, 1.5, 0.03, 0.002, 0.02);
const CREASE_LAMP: f32 = 0.6;
const CREASE_VIEW: (f32, f32) = (0.2, 0.145);

/// The ring of `ring`: how many lamps, how far from the avatar, how many
/// bars, how far, and how thick (m).
const RING_LAMPS: u32 = 12;
const RING_LAMP_FAR: f32 = 2.4;
const RING_BARS: u32 = 12;
const RING_BAR: (f32, f32) = (1.6, 0.06);
/// Its view: how far behind the avatar, how far to its right, and how high
/// the eye and the target are over the ground (m).
const RING_VIEW: (f32, f32, f32, f32) = (1.0, 0.25, 1.75, 1.45);
/// The lamp of `back`: how far behind the avatar, how far to its left, and
/// how high over the ground (m).
const BACK_LAMP: Vec3 = Vec3::new(1.6, 1.4, 2.2);
/// The avatars of `guests`: how far along the walk and how far to its left
/// (m), the last behind the wall.
const GUESTS: [(f32, f32); 3] = [(2.0, 0.4), (4.6, 0.8), (-2.6, 3.6)];
/// Its view, past the wall's near end: the eye's and the target's places
/// along the walk, to its left and over the ground (m).
const GUESTS_VIEW: (Vec3, Vec3) = (Vec3::new(-8.0, 0.6, 2.0), Vec3::new(0.0, 1.9, 1.0));
/// The way the avatar faces at the start of the demo.
const FACING: Vec3 = Vec3::new(0.8, 0.4, 0.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene {
    Lamps,
    Wide,
    /// The three lamps, with avatars on both sides of the wall.
    Guests,
    /// (seen from below)
    Crease(bool),
    /// Thin bars over the walk, for a soft striped shade.
    Slats,
    /// Lamps and bars about the avatar, which stands.
    Ring,
    /// One lamp behind the avatar, which stands: whether it is a projector.
    Back(bool),
}

impl Scene {
    /// Whether the avatar stands, seen from close behind.
    fn stands(self) -> bool {
        matches!(self, Scene::Ring | Scene::Back(_))
    }
}

fn scene() -> Option<Scene> {
    match std::env::var("AURORA_DEMO_LAMP_WALK").ok()?.trim() {
        "1" => Some(Scene::Lamps),
        "wide" => Some(Scene::Wide),
        "guests" => Some(Scene::Guests),
        "crease" => Some(Scene::Crease(false)),
        "crease-low" => Some(Scene::Crease(true)),
        "slats" => Some(Scene::Slats),
        "ring" => Some(Scene::Ring),
        "back" => Some(Scene::Back(false)),
        "beam" => Some(Scene::Back(true)),
        _ => None,
    }
}

pub fn enabled() -> bool {
    scene().is_some()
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
    // (`ring` and `back` stand about the start)
    let middle = start + along * if scene().is_some_and(Scene::stands) { 0.0 } else { 4.0 };
    (start, along, height(middle.x, middle.y))
}

/// The view an automated capture holds: from behind the lamps, at the wall;
/// `crease`: at the crease between the balls, from close.
pub fn view() -> Option<(Vec3, Vec3)> {
    scene().map(|scene| {
        let (start, along, level) = layout();
        view_from(start, along, level, scene)
    })
}

/// Where avatar `k` of AURORA_DEMO_CROWD stands in `guests`: its middle.
pub fn guest(k: u32) -> Option<Vec3> {
    let (far, side) = GUESTS.get(k as usize).copied().filter(|_| scene() == Some(Scene::Guests))?;
    let (start, along, _) = layout();
    let at = start + along * far + Vec3::new(-along.y, along.x, 0.0) * side;
    Some(at.with_z(super::floor_at(at.x, at.y) + 0.84))
}

/// Where the two balls of `crease` touch, from the walk's start: along it,
/// to its left and up.
fn crease() -> Vec3 {
    Vec3::new(CREASE.0, WALL_SIDE - CREASE.4, CREASE.1 + CREASE.2 + CREASE.3 * 0.5)
}

fn view_from(start: Vec3, along: Vec3, level: f32, scene: Scene) -> (Vec3, Vec3) {
    let left = Vec3::new(-along.y, along.x, 0.0);
    if let Scene::Crease(low) = scene {
        let c = crease();
        let target = start + along * c.x + left * c.y + Vec3::Z * (level + c.z);
        let up = if low { -CREASE_VIEW.1 } else { CREASE_VIEW.1 };
        return (target - left * (CREASE.2 + CREASE_VIEW.0) + Vec3::Z * up, target);
    }
    if scene.stands() {
        let facing = FACING.normalize();
        let right = Vec3::new(facing.y, -facing.x, 0.0);
        let eye = start - facing * RING_VIEW.0 + right * RING_VIEW.1 + Vec3::Z * (level + RING_VIEW.2);
        return (eye, start + Vec3::Z * (level + RING_VIEW.3));
    }
    if scene == Scene::Guests {
        let place = |p: Vec3| start + along * p.x + left * p.y + Vec3::Z * (level + p.z);
        return (place(GUESTS_VIEW.0), place(GUESTS_VIEW.1));
    }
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
        objects: objects(start, along, level, scene().unwrap_or(Scene::Lamps)),
    }]
}

/// The wall, the posts and the lamps, in that order; `crease`: then its two
/// balls.
fn objects(start: Vec3, along: Vec3, level: f32, scene: Scene) -> Vec<ObjectUpdate> {
    if scene == Scene::Ring {
        return ring(start, level);
    }
    if let Scene::Back(beam) = scene {
        let facing = FACING.normalize();
        let left = Vec3::new(-facing.y, facing.x, 0.0);
        let place = start - facing * BACK_LAMP.x + left * BACK_LAMP.y + Vec3::Z * (level + BACK_LAMP.z);
        let target = start + Vec3::Z * (level + RING_VIEW.3);
        return vec![lamp(FIRST_ID, place, 1.0, beam.then(|| (target - place).normalize()))];
    }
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
    let c = crease();
    let lamps: Vec<(f32, f32, f32, f32)> = match scene {
        Scene::Lamps | Scene::Guests | Scene::Slats => LAMPS.iter().map(|&far| (LAMP_SIDE, LAMP_HEIGHT, far, 0.06)).collect(),
        Scene::Wide => vec![WIDE_LAMP],
        Scene::Ring | Scene::Back(_) => Vec::new(),
        Scene::Crease(_) => vec![(-(c.y - CREASE_LAMP), c.z, c.x, 0.06)],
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
    // bars 3 cm thick, 15 cm apart, 3 m over the walk
    if scene == Scene::Slats {
        let first = FIRST_ID + objects.len() as u32;
        for (i, id) in (0..28).zip(first..) {
            objects.push(prim(
                id,
                at(4.0, -2.2 + i as f32 * 0.15, 3.0),
                turn,
                Vec3::new(12.0, 0.03, 0.03),
                square,
                te([0.3, 0.3, 0.32, 1.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
        }
    }
    if matches!(scene, Scene::Crease(_)) {
        let first = FIRST_ID + objects.len() as u32;
        for (up, id) in [CREASE.1, CREASE.1 + 2.0 * CREASE.2 + CREASE.3].into_iter().zip(first..) {
            objects.push(prim(
                id,
                at(c.x, c.y, up),
                Quat::IDENTITY,
                Vec3::splat(2.0 * CREASE.2),
                sphere,
                te([0.8, 0.55, 0.5, 1.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
        }
    }
    objects
}

/// `ring`: the bars, then the lamps, about `start`.
fn ring(start: Vec3, level: f32) -> Vec<ObjectUpdate> {
    let around = |k: u32, n: u32, far: f32| {
        let turn = Quat::from_rotation_z((k as f32 + 0.5) / n as f32 * std::f32::consts::TAU);
        start + turn * Vec3::X * far + Vec3::Z * level
    };
    let bars = (0..RING_BARS).map(|k| {
        prim(
            FIRST_ID + k,
            around(k, RING_BARS, RING_BAR.0) + Vec3::Z,
            Quat::IDENTITY,
            Vec3::new(RING_BAR.1, RING_BAR.1, 3.0),
            shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
            te([0.3, 0.3, 0.32, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        )
    });
    let lamps = (0..RING_LAMPS).map(|k| {
        // (four heights, so that the bars' shadows cross)
        let up = 1.2 + (k % 4) as f32 * 0.5;
        lamp(
            FIRST_ID + RING_BARS + k,
            around(k, RING_LAMPS, RING_LAMP_FAR) + Vec3::Z * up,
            0.2,
            None,
        )
    });
    bars.chain(lamps).collect()
}

/// A lamp of `ring` and `back`; with `toward`, a projector turned that way.
fn lamp(id: u32, place: Vec3, intensity: f32, toward: Option<Vec3>) -> ObjectUpdate {
    let extra = ExtraParams {
        light: Some(LightParams {
            color: [1.0, 0.9, 0.75, intensity],
            radius: 5.0,
            cutoff: 0.0,
            falloff: 0.75,
        }),
        light_image: toward.map(|_| LightImageParams {
            texture: BLANK_TEXTURE,
            params: Vec3::new(1.2, 0.0, 0.0),
        }),
        ..Default::default()
    };
    prim(
        id,
        place,
        // (a projector lights down its -Z)
        toward.map_or(Quat::IDENTITY, |toward| Quat::from_rotation_arc(Vec3::NEG_Z, toward)),
        Vec3::splat(0.06),
        shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0),
        te([1.0, 0.9, 0.75, 1.0], 0, true, 0.3),
        extra,
        "",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wall_hides_every_lamp_from_the_last_guest_only() {
        // (along the walk, to its left; the wall's near face)
        let face = WALL_SIDE;
        let ends = (4.0 - WALL.x * 0.5, 4.0 + WALL.x * 0.5);
        for (k, (far, side)) in GUESTS.into_iter().enumerate() {
            for lamp in LAMPS {
                let t = (face + LAMP_SIDE) / (side + LAMP_SIDE);
                let crossing = lamp + (far - lamp) * t;
                let hidden = t < 1.0 && crossing > ends.0 && crossing < ends.1;
                assert_eq!(hidden, k == 2, "guest {k}, lamp at {lamp}");
            }
            // it would be lit, but for the wall
            assert!(
                LAMPS.iter().any(|&lamp| (far - lamp).hypot(side + LAMP_SIDE) < LAMP_RADIUS * 0.8),
                "guest {k}"
            );
        }
        // the view sees both sides of the wall, past its near end
        assert!(GUESTS_VIEW.0.x < ends.0 && GUESTS_VIEW.0.y < face);
    }

    #[test]
    fn the_walk_passes_between_the_lamps_and_the_wall() {
        let start = Vec3::new(80.0, 100.0, 0.0);
        let along = Vec3::new(8.0, 1.0, 0.0).normalize();
        let left = Vec3::new(-along.y, along.x, 0.0);
        let level = 24.0;
        let objects = objects(start, along, level, Scene::Lamps);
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
        let (eye, target) = view_from(start, along, level, Scene::Lamps);
        assert!(side(eye) < -LAMP_SIDE && side(target) > 0.0);
        assert!(eye.z > level && target.z > level);
        // `wide`: the same wall and posts, and one large lamp nearer the
        // walk than the three, on the view's side of it
        let wide = super::objects(start, along, level, Scene::Wide);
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

    #[test]
    fn the_ring_stands_about_the_avatar_and_the_view() {
        let start = Vec3::new(80.0, 100.0, 0.0);
        let level = 24.0;
        let objects = objects(start, Vec3::X, level, Scene::Ring);
        assert_eq!(objects.len() as u32, RING_BARS + RING_LAMPS);
        let (eye, target) = view_from(start, Vec3::X, level, Scene::Ring);
        let away = |p: Vec3| (p - start).truncate().length();
        // the view stands between the avatar and the bars
        assert!(away(eye) > 0.5 && away(eye) < RING_BAR.0 && eye.distance(target) < 1.5);
        for (k, o) in (0..).zip(&objects) {
            assert_eq!(o.local_id, FIRST_ID + k);
            assert_eq!(o.extra.light.is_some(), k >= RING_BARS);
            // the bars between the avatar and the lamps, which reach it
            let far = if k < RING_BARS { RING_BAR.0 } else { RING_LAMP_FAR };
            assert!((away(o.position) - far).abs() < 1e-3);
            assert!(o.extra.light.is_none_or(|l| l.radius > 1.5 * far));
        }
    }

    #[test]
    fn the_lamp_of_back_stands_behind_the_view() {
        let start = Vec3::new(80.0, 100.0, 0.0);
        let level = 24.0;
        let lit = objects(start, Vec3::X, level, Scene::Back(false));
        let (eye, target) = view_from(start, Vec3::X, level, Scene::Back(false));
        assert_eq!((eye, target), view_from(start, Vec3::X, level, Scene::Ring));
        let [lamp] = &lit[..] else { panic!("one lamp") };
        let light = lamp.extra.light.expect("a light");
        assert!((target - eye).dot(lamp.position - eye) < 0.0, "out of the picture");
        assert!(lamp.position.distance(target) < 0.7 * light.radius);
        assert!(lamp.extra.light_image.is_none());
        // `beam`: in its place, turned to the avatar
        let beam = objects(start, Vec3::X, level, Scene::Back(true));
        let [beam] = &beam[..] else { panic!("one projector") };
        assert_eq!(beam.position, lamp.position);
        assert!(beam.extra.light_image.is_some());
        let turned = beam.rotation * Vec3::NEG_Z;
        assert!(turned.dot((start + Vec3::Z * (level + 1.4) - beam.position).normalize()) > 0.99);
    }

    #[test]
    fn the_crease_is_a_few_millimetres_wide_and_seen_from_both_sides() {
        let start = Vec3::new(80.0, 100.0, 0.0);
        let along = Vec3::new(8.0, 1.0, 0.0).normalize();
        let left = Vec3::new(-along.y, along.x, 0.0);
        let level = 24.0;
        let objects = objects(start, along, level, Scene::Crease(false));
        assert_eq!(objects.len(), 1 + POSTS.len() + 1 + 2);
        for (k, o) in objects.iter().enumerate() {
            assert_eq!(o.local_id, FIRST_ID + k as u32);
        }
        let (lamp, balls) = (&objects[1 + POSTS.len()], &objects[2 + POSTS.len()..]);
        assert!(lamp.extra.light.is_some() && balls.iter().all(|b| b.extra.light.is_none()));
        // the balls: one over the other, a few millimetres apart (more than
        // a ray starts off its surface seen from there, rt_view.wgsl
        // `LIFT_LEAST`; less than the centimetre it was), and out of the wall
        let gap = balls[1].position.z - balls[0].position.z - balls[0].scale.z;
        assert!(gap > 0.0 && gap < 0.005, "{gap}");
        let side = |p: Vec3| (p - start).dot(left);
        assert!(
            balls
                .iter()
                .all(|b| side(b.position) < WALL_SIDE && side(b.position) + b.scale.x * 0.5 > WALL_SIDE)
        );
        // the lamp: before the crease, level with it
        let touch = (balls[0].position + balls[1].position) * 0.5;
        assert!((lamp.position.z - touch.z).abs() < 1e-3 && side(lamp.position) < side(touch) - 0.3);
        // the two views: at the crease, from the lamp's side, over and under it
        for low in [false, true] {
            let (eye, target) = view_from(start, along, level, Scene::Crease(low));
            assert!(target.distance(touch) < 1e-3);
            assert!(side(eye) < side(touch) - CREASE.2 && eye.distance(target) < 0.4);
            assert_eq!(eye.z < target.z, low);
        }
    }
}
