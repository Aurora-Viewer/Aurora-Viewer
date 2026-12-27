//! First-person arms (Aurora's own, an option off by default): in mouselook
//! my avatar's arms, and what hangs from them, are drawn locked to the
//! camera, as a game draws the weapon in hand. The Second Life viewer,
//! Firestorm and Alchemy only draw the body where it is posed
//! (FirstPersonAvatarVisible), and turn its torso toward the aim within
//! limits (LLTargetingMotion).
//!
//! My avatar's palette gets a second copy, which only the main view reads
//! (object.wgsl `view_arms_record`): the shadows, the reflections and the
//! other viewers keep the real pose, and nothing is sent. In the copy the
//! joints of the arms stand as the animations pose them, seen from the eyes
//! of a body that faces where the camera does; every other joint is shrunk
//! to a point between the shoulders, so that a mesh body in one piece
//! leaves its arms alone.

mod sway;

use super::Scene;
use super::anchors::skeleton_model;
use super::anim::{ANCHOR_BASE, PALETTE_JOINTS, Rig};
use crate::world::World;
use glam::{Mat4, Quat, Vec3, Vec4};
use std::ops::Range;
use std::time::Instant;

/// The arms' copy of the palette, kept by the scene.
#[derive(Default)]
pub(super) struct ViewArms {
    /// The camera they are locked to: its place and its turn (X forward, Z
    /// up). None: not wanted in this frame.
    pub camera: Option<(Vec3, Quat)>,
    /// How far they are moved from where the pose holds them, in the
    /// camera's axes (m): the user's height and distance.
    pub moved: Vec3,
    /// Their palette slot, kept once taken.
    pub slot: Option<u32>,
    /// My palette's base and theirs, when they were written for this frame.
    pub drawn: Option<[u32; 2]>,
    /// Their sway, and when it was last stepped.
    sway: sway::Sway,
    swayed: Option<Instant>,
}

/// The turn of a camera that looks along `forward` with `up` above it, in
/// the axes of an avatar (X forward, Y left, Z up).
pub fn camera_turn(forward: Vec3, up: Vec3) -> Option<Quat> {
    let x = forward.try_normalize()?;
    let y = up.cross(x).try_normalize()?;
    Some(Quat::from_mat3(&glam::Mat3::from_cols(x, y, x.cross(y))).normalize())
}

/// Whether joint `joint` is `root` or below it.
fn below(rig: &Rig, mut joint: usize, root: usize) -> bool {
    for _ in 0..rig.len() {
        if joint == root {
            return true;
        }
        match rig.parent.get(joint).copied().flatten() {
            Some(parent) => joint = parent,
            None => return false,
        }
    }
    false
}

/// Whether joint `joint` belongs to an arm: a shoulder or anything below it
/// (forearm, hand, fingers, their collision volumes and attachment points).
pub(super) fn is_arm(rig: &Rig, joint: usize) -> bool {
    ["mShoulderLeft", "mShoulderRight"]
        .iter()
        .filter_map(|name| rig.names.get(*name))
        .any(|&root| below(rig, joint, root))
}

/// Every vertex this matrix places lands on `point`.
fn shrunk(point: Vec3) -> Mat4 {
    Mat4::from_cols(Vec4::ZERO, Vec4::ZERO, Vec4::ZERO, point.extend(1.0))
}

/// The arms of a posed skeleton, seen from the camera.
struct Placed {
    /// What the viewer's own turn of the torso is taken back by, skeleton
    /// space.
    unturned: Mat4,
    /// Skeleton space to the world, for the arms.
    root: Mat4,
    /// Where the rest of the body shrinks to, skeleton space.
    point: Vec3,
}

/// `joints`: the posed joints, skeleton space. `added`: what the viewer's
/// motions turn the torso by toward the aim and the look-at target, in its
/// parent's frame (`Controller::torso_turn`). The camera already follows the
/// aim: kept, it would count twice. And the look-at target can stay behind
/// in mouselook, which held the arms low until the next one.
fn place(rig: &Rig, joints: &[Mat4], added: Quat, (eye, turn): (Vec3, Quat)) -> Option<Placed> {
    let joint = |name: &str| rig.names.get(name).copied().filter(|j| *j < joints.len());
    let at = |j: usize| joints[j].w_axis.truncate();
    let mut unturned = Mat4::IDENTITY;
    if let Some(torso) = joint("mTorso")
        && let Some(parent) = rig.parent.get(torso).copied().flatten().and_then(|p| joints.get(p))
    {
        let frame = parent.to_scale_rotation_translation().1;
        let back = (frame * added.inverse() * frame.inverse()).normalize();
        let pivot = at(torso);
        unturned = Mat4::from_translation(pivot) * Mat4::from_quat(back) * Mat4::from_translation(-pivot);
    }
    // the eyes of a head held straight: its nods would shake the hands
    let eyes = [joint("mEyeLeft")?, joint("mEyeRight")?];
    let face = (rig.local_pos[eyes[0]] + rig.local_pos[eyes[1]]) * 0.5;
    let (neck, head) = (joint("mNeck")?, joint("mHead")?);
    let up = rig.local_pos[head].normalize_or(Vec3::Z) * at(head).distance(at(neck));
    let body_eye = unturned.transform_point3(at(neck)) + up + face;
    let point = unturned.transform_point3((at(joint("mShoulderLeft")?) + at(joint("mShoulderRight")?)) * 0.5);
    let root = Mat4::from_rotation_translation(turn, eye) * Mat4::from_translation(-body_eye);
    (unturned.is_finite() && root.is_finite() && point.is_finite()).then_some(Placed { unturned, root, point })
}

impl Scene {
    /// The camera my avatar's arms are locked to in this frame, before the
    /// sync; None: my avatar as it is posed. `moved`: `ViewArms::moved`.
    pub fn set_view_arms(&mut self, camera: Option<(Vec3, Quat)>, moved: Vec3) {
        self.view_arms.camera = camera;
        self.view_arms.moved = moved;
    }

    /// The palettes the main view swaps (`FrameParams::view_arms`).
    pub fn view_arms(&self) -> Option<[u32; 2]> {
        self.view_arms.drawn
    }

    /// Whether object `idx` hangs from an arm of an avatar.
    pub(super) fn hangs_from_an_arm(world: &World, mut idx: usize) -> bool {
        for _ in 0..64 {
            let Some(object) = world.objects.get(idx) else { return false };
            let Some(parent) = world.objects.parent_of(object) else {
                return false;
            };
            if world.objects.get(parent).is_some_and(|p| p.is_avatar()) {
                return world
                    .avatar_lib
                    .attach_points
                    .get(&object.attachment_point())
                    .filter(|p| !p.hud)
                    .and_then(|p| p.joint)
                    .is_some_and(|joint| is_arm(&world.avatar_lib.rig, joint));
            }
            idx = parent;
        }
        false
    }

    /// Write the arms' palette from my avatar's, once its joints and its
    /// anchors are this frame's (`update_anchors`).
    pub(super) fn write_view_arms(&mut self, world: &World, now: Instant, moved: &mut Vec<Range<usize>>) {
        self.view_arms.drawn = None;
        let Some((eye, turn)) = self.view_arms.camera else {
            // put away: they come back at rest
            self.view_arms.swayed = None;
            self.view_arms.sway = sway::Sway::default();
            return;
        };
        let dt = self
            .view_arms
            .swayed
            .replace(now)
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        let velocity = world.agent.velocity;
        // (in the air as the camera has it, camera/mod.rs `time_in_air`)
        let grounded = !world.agent.flying && velocity.z.abs() <= 1.0;
        let (behind, shift) = self.view_arms.sway.step(turn, velocity, grounded, dt);
        let camera = (eye + turn * (shift + self.view_arms.moved), turn * behind);
        let Some(&own) = self.palette_slots.get(&world.agent_id) else {
            return;
        };
        let slot = *self.view_arms.slot.get_or_insert_with(|| {
            let slot = self.palette_free.pop().unwrap_or_else(|| {
                self.palette_count += 1;
                self.palette_count - 1
            });
            self.palette_fresh.push(slot as usize);
            slot
        });
        let (own, arms) = (own as usize * PALETTE_JOINTS, slot as usize * PALETTE_JOINTS);
        // (a slot made in this frame is sized by the next `update_poses`)
        if own.max(arms) + PALETTE_JOINTS > self.palettes.len() {
            return;
        }
        let rig = &self.avatar_lib.rig;
        let joints: Vec<Mat4> = self.palettes[own..own + rig.len().min(ANCHOR_BASE)]
            .iter()
            .map(Mat4::from_cols_array_2d)
            .collect();
        let added = self.motions.get(&world.agent_id).map_or(Quat::IDENTITY, |c| c.torso_turn());
        let Some(placed) = place(rig, &joints, added, camera) else {
            return;
        };
        let Some(idx) = world.objects.index_of_uuid(&world.agent_id) else {
            return;
        };
        let Some((pos, rot, _)) = Self::object_transform(world, idx, now, 0) else {
            return;
        };
        let body = skeleton_model(world, &self.meshes, idx, pos, rot, 1.0);
        // from where a worn prim's point is posed in the world to the arms
        let carried = placed.root * placed.unturned * body.inverse();
        let rest = shrunk(placed.point);
        self.palettes.copy_within(own..own + PALETTE_JOINTS, arms);
        for (j, m) in self.palettes[arms..arms + ANCHOR_BASE].iter_mut().enumerate() {
            let arm = joints.get(j).filter(|_| is_arm(rig, j));
            *m = arm.map_or(rest, |joint| placed.unturned * *joint).to_cols_array_2d();
        }
        self.palettes[arms + ANCHOR_BASE] = placed.root.to_cols_array_2d();
        for (i, id) in self.avatar_lib.anchor_points.iter().enumerate() {
            let point = self.avatar_lib.attach_points.get(id);
            let arm = point.and_then(|p| p.joint).is_some_and(|j| is_arm(rig, j));
            let m = &mut self.palettes[arms + ANCHOR_BASE + 1 + i];
            *m = if arm {
                carried * Mat4::from_cols_array_2d(m)
            } else {
                placed.root * rest
            }
            .to_cols_array_2d();
        }
        moved.push(arms..arms + PALETTE_JOINTS);
        self.view_arms.drawn = Some([own as u32, arms as u32]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;

    fn rest(rig: &Rig) -> Vec<Mat4> {
        rig.default_world_inv.iter().map(Mat4::inverse).collect()
    }

    #[test]
    fn the_arms_are_the_shoulders_and_all_below() {
        let lib = AvatarLibrary::load();
        let arm = |name: &str| is_arm(&lib.rig, lib.rig.names[name]);
        for name in [
            "mShoulderLeft",
            "mElbowRight",
            "mWristLeft",
            "mHandIndex1Right",
            "L_HAND",
            "R_UPPER_ARM",
        ] {
            assert!(arm(name), "{name}");
        }
        for name in ["mCollarLeft", "mChest", "mHead", "mPelvis", "mKneeLeft", "R_CLAVICLE"] {
            assert!(!arm(name), "{name}");
        }
    }

    #[test]
    fn a_camera_turn_keeps_the_avatar_axes() {
        let turn = camera_turn(Vec3::X, Vec3::Z).expect("turn");
        assert!(turn.angle_between(Quat::IDENTITY) < 1e-4);
        // looking up by 40 degrees tips forward toward up
        let up = camera_turn(Vec3::new(40f32.to_radians().cos(), 0.0, 40f32.to_radians().sin()), Vec3::Z).expect("turn");
        assert!((up * Vec3::X).z > 0.6 && (up * Vec3::Y - Vec3::Y).length() < 1e-4);
        assert!(camera_turn(Vec3::Z, Vec3::Z).is_none() && camera_turn(Vec3::ZERO, Vec3::Z).is_none());
    }

    /// The hand keeps its place on the screen wherever the camera looks and
    /// stands, and whatever the aim made of the torso.
    #[test]
    fn the_hand_is_locked_to_the_camera() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let wrist = rig.names["mWristRight"];
        let torso = rig.names["mTorso"];
        let seen = |joints: &[Mat4], aim: Quat, forward: Vec3, eye: Vec3| {
            let turn = camera_turn(forward, Vec3::Z).expect("turn");
            let p = place(rig, joints, aim, (eye, turn)).expect("placed");
            let hand = (p.root * p.unturned * joints[wrist]).w_axis.truncate();
            turn.inverse() * (hand - eye)
        };
        let still = rest(rig);
        let level = seen(&still, Quat::IDENTITY, Vec3::X, Vec3::ZERO);
        assert!(level.y < -0.3 && level.z < 0.0, "right of the eyes and under them: {level}");
        let aim = Quat::from_rotation_y(-0.6);
        let parent = still[rig.parent[torso].expect("parent")].to_scale_rotation_translation().1;
        let pivot = still[torso].w_axis.truncate();
        let bend = Mat4::from_translation(pivot) * Mat4::from_quat(parent * aim * parent.inverse()) * Mat4::from_translation(-pivot);
        let bent: Vec<Mat4> = (0..rig.len())
            .map(|j| if below(rig, j, torso) { bend * still[j] } else { still[j] })
            .collect();
        for forward in [Vec3::new(1.0, 0.0, 2.0), Vec3::new(-1.0, 1.0, -3.0), Vec3::Y] {
            let eye = Vec3::new(120.0, 80.0, 25.0);
            assert!(seen(&still, Quat::IDENTITY, forward, eye).distance(level) < 1e-3);
            assert!(seen(&bent, aim, forward, eye).distance(level) < 1e-3);
        }
    }

    /// A look-at target left behind, low or to the side, must not hold the
    /// weapon there: the torso and the neck lean toward it.
    #[test]
    fn a_look_at_target_does_not_move_the_arms() {
        use crate::scene::anim::{BoundAnim, Controller};
        use crate::world::PlayingAnimation;
        use std::sync::Arc;
        use std::time::Duration;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let (wrist, torso) = (rig.names["mWristRight"], rig.names["mTorso"]);
        let start = Instant::now();
        // an aiming animation, then one that is not signalled as such
        for id in [crate::scene::default_motions::GUN_AIM_ANIMS[0], uuid::Uuid::from_u128(0xa1)] {
            let clip = Arc::new(BoundAnim::bind(crate::demo::aiming_animation(), rig));
            let playing = [PlayingAnimation::from_signal(id, 1, start, None)];
            let seen = |look: Vec3| {
                let mut c = Controller::default();
                let mut out = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
                for frame in 0..240 {
                    let now = start + Duration::from_secs_f32(frame as f32 / 60.0);
                    c.look = Some(look);
                    c.sync_avatar(&playing, false, now, |_| Some(clip.clone()));
                    c.evaluate(rig, now, None, &mut out);
                }
                let joints: Vec<Mat4> = out.iter().take(rig.len()).map(Mat4::from_cols_array_2d).collect();
                let p = place(rig, &joints, c.torso_turn(), (Vec3::ZERO, Quat::IDENTITY)).expect("placed");
                (p.root * p.unturned * joints[wrist], joints[torso].to_scale_rotation_translation().1)
            };
            let (level, straight) = seen(Vec3::new(20.0, 0.0, 1.6));
            for look in [Vec3::new(2.0, 0.0, -1.5), Vec3::new(2.0, 2.0, 4.0)] {
                let (hand, leaning) = seen(look);
                assert!(leaning.angle_between(straight) > 0.1, "the body itself leans");
                assert!(hand.abs_diff_eq(level, 2e-3), "{hand} against {level}");
            }
        }
    }

    #[test]
    fn the_rest_of_the_body_shrinks_to_a_point() {
        let m = shrunk(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(m.transform_point3(Vec3::splat(9.0)), Vec3::new(1.0, 2.0, 3.0));
    }
}
