//! AURORA_DEMO_COUPLE_DANCE=<metres>[,wings]: two residents seated on a
//! couples dancer, whose animations draw them that far (3 m if not a number,
//! 5 m at most, as the animations of the grid) to the left of their seats,
//! seen from the west. With a crowd over the limit of fully rendered avatars
//! behind them, they stay on screen, in full or as their card, wherever the
//! camera turns (AV-5714: with their seats out of the view they vanished).
//! `wings`: each has wings 7 m across, two prims on the back of the first,
//! a mesh rigged to the wing joints of the second; a wing alone on screen is
//! drawn (AV-5715).

use aurora_net::NetEvent;
use aurora_net::objects::ObjectUpdate;
use glam::{Quat, Vec3};
use uuid::Uuid;

/// Frame at which the dancer and its couple appear.
const START: u64 = 60;
const BALL: u32 = 970;
/// Where the couple is drawn, whatever the distance to their seats (region
/// metres), in front of the crowd of AURORA_DEMO_CROWD.
const DANCE_FLOOR: (f32, f32) = (134.0, 133.0);
/// Half the space between the two.
const APART: f32 = 0.45;

/// The wings of the second dancer.
pub const WINGS_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0162);
/// A wing: its size, and how far its middle is from where it is held.
pub const WING: (Vec3, f32) = (Vec3::new(0.05, 3.2, 0.8), 1.9);

pub fn away() -> Option<f32> {
    let v = std::env::var("AURORA_DEMO_COUPLE_DANCE").ok()?;
    let metres = v
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()
        .filter(|m: &f32| m.is_finite())
        .unwrap_or(3.0);
    Some(metres.clamp(0.0, 5.0))
}

pub fn wings() -> bool {
    std::env::var("AURORA_DEMO_COUPLE_DANCE").is_ok_and(|v| v.split(',').skip(1).any(|p| p.trim() == "wings"))
}

/// What the couple wears: the first one's two prims, the second one's mesh.
fn winged() -> Vec<ObjectUpdate> {
    let boxp = super::shape(super::LL_PCODE_PATH_LINE, super::LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let (size, out) = WING;
    let worn = |id: u32, wearer: u32, place: (Vec3, Vec3), color: [f32; 4], mesh: bool| {
        let sculpt = mesh.then_some(aurora_prim::params::SculptParams {
            texture: WINGS_MESH,
            sculpt_type: super::LL_SCULPT_TYPE_MESH,
        });
        let mut o = super::prim(
            id,
            place.0,
            Quat::IDENTITY,
            place.1,
            aurora_prim::VolumeParams { sculpt, ..boxp },
            super::te(color, 0, false, 0.0),
            aurora_prim::ExtraParams {
                sculpt,
                ..Default::default()
            },
            "",
        );
        o.parent_id = BALL + 1 + wearer;
        // (the pelvis, whose point is not turned)
        o.state = 10u8.rotate_right(4);
        o
    };
    let prim = |id: u32, side: f32| worn(id, 0, (Vec3::new(-0.2, side * out, 0.5), size), [0.9, 0.35, 0.6, 1.0], false);
    vec![
        prim(BALL + 3, 1.0),
        prim(BALL + 4, -1.0),
        worn(BALL + 5, 1, (Vec3::ZERO, Vec3::ONE), [0.2, 0.7, 0.75, 1.0], true),
    ]
}

fn animation_id(k: u32) -> Uuid {
    Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0160 | u128::from(k))
}

/// The second one faces the first.
fn facing(k: u32) -> Quat {
    Quat::from_rotation_z(if k == 0 { 0.0 } else { std::f32::consts::PI })
}

/// The dance of each, which moves the pelvis `away` from the seat.
pub fn animations(away: f32) -> [(Uuid, aurora_assets::Animation); 2] {
    use aurora_assets::anim::{JointMotion, PosKey};
    [0, 1].map(|k| {
        let mut a = super::idle_animation();
        a.base_priority = 4;
        a.joints.push(JointMotion {
            joint_name: "mPelvis".into(),
            priority: 4,
            rot_keys: Vec::new(),
            pos_keys: vec![PosKey {
                time: 0.0,
                position: facing(k).inverse() * Vec3::new(0.0, away, 0.0),
            }],
        });
        (animation_id(k), a)
    })
}

/// The events of `frame`.
pub fn events(frame: u64, away: f32) -> Vec<NetEvent> {
    if frame != START {
        return Vec::new();
    }
    let boxp = super::shape(super::LL_PCODE_PATH_LINE, super::LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let (x, y) = (DANCE_FLOOR.0, DANCE_FLOOR.1 - away);
    let ball = super::prim(
        BALL,
        Vec3::new(x, y, super::floor_at(x, y) + 0.1),
        Quat::IDENTITY,
        Vec3::new(0.5, 0.5, 0.2),
        boxp,
        super::te([0.48, 0.3, 0.75, 1.0], 0, false, 0.0),
        aurora_prim::ExtraParams::default(),
        "",
    );
    let seated = |k: u32| -> ObjectUpdate {
        let mut a = super::prim(
            BALL + 1 + k,
            Vec3::new(if k == 0 { -APART } else { APART }, 0.0, 0.74),
            facing(k),
            Vec3::new(0.45, 0.6, 1.9),
            boxp,
            super::te([1.0; 4], 0, false, 0.0),
            aurora_prim::ExtraParams::default(),
            "",
        );
        a.pcode = super::LL_PCODE_LEGACY_AVATAR;
        a.full_id = Uuid::from_u128(0xA0E0_C0D1_0000_0000_0000_0000_0000_0000 | u128::from(k));
        a.parent_id = BALL;
        a.name_values = format!("FirstName STRING RW SV Dancer{}\nLastName STRING RW SV Resident", k + 1);
        a
    };
    let couple = [seated(0), seated(1)];
    let mut events: Vec<NetEvent> = (0..)
        .zip(&couple)
        .map(|(k, a)| NetEvent::AvatarAnimations {
            avatar: a.full_id,
            anims: vec![(animation_id(k), 1)],
            sources: Vec::new(),
        })
        .collect();
    let mut objects = vec![ball];
    objects.extend(couple);
    if wings() {
        objects.extend(winged());
    }
    events.insert(
        0,
        NetEvent::ObjectUpdates {
            handle: super::HANDLE,
            objects,
        },
    );
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both dance over the same spot however far their seats are.
    #[test]
    fn the_couple_is_drawn_on_the_dance_floor() {
        for away in [0.0, 3.0, 5.0] {
            let Some(NetEvent::ObjectUpdates { objects, .. }) = events(START, away).into_iter().next() else {
                panic!("the couple comes with its seat");
            };
            for (k, (_, animation)) in animations(away).iter().enumerate() {
                let (seat, dancer) = (&objects[0], &objects[1 + k]);
                assert_eq!(dancer.parent_id, seat.local_id);
                let pelvis = animation.joints.iter().find(|j| j.joint_name == "mPelvis").expect("pelvis");
                let drawn = seat.position + dancer.position + dancer.rotation * pelvis.pos_keys[0].position;
                let floor = glam::Vec2::from(DANCE_FLOOR);
                assert!(
                    (drawn.truncate() - floor).length() < APART + 1e-3,
                    "{drawn} with the seat {away} m away"
                );
            }
        }
    }
}
