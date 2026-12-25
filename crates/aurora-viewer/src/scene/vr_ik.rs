//! Live local VR headset and controller IK solver.
//!
//! Converts world-space OpenXR-derived head orientation and left/right wrist
//! grip poses into skeleton-local targets and solves `mNeck`/`mHead` plus
//! both arm chains (`mShoulder*`/`mElbow*`/`mWrist*`) through `hand_ik::solve`
//! without pausing underlying walking, idle, or sitting animations.

use super::{anim::Rig, hand_ik};
use glam::{Mat4, Quat, Vec3};

const MAX_HAND_REACH_M: f32 = 2.5;
const MAX_VR_VISUAL_SHIFT_XY: f32 = 2.5;
const MAX_VR_VISUAL_SHIFT_Z_DOWN: f32 = 1.2;
const MAX_VR_VISUAL_SHIFT_Z_UP: f32 = 0.8;
const NECK_SHARE: f32 = 0.40;
const HEAD_SHARE: f32 = 0.60;
const MAX_HEAD_YAW: f32 = 80.0_f32.to_radians();
const MAX_HEAD_PITCH: f32 = 75.0_f32.to_radians();
const MAX_HEAD_ROLL: f32 = 70.0_f32.to_radians();
const CHEST_ROLL_SHARE: f32 = 0.25;
const MAX_CHEST_ROLL: f32 = 15.0_f32.to_radians();
const CHEST_PITCH_SHARE: f32 = 0.15;
const MAX_CHEST_PITCH: f32 = 12.0_f32.to_radians();
const MAX_CHEST_OVERRIDE_YAW: f32 = 60.0_f32.to_radians();
const MAX_CHEST_OVERRIDE_PITCH: f32 = 45.0_f32.to_radians();
const MAX_CHEST_OVERRIDE_ROLL: f32 = 35.0_f32.to_radians();

/// Clamp a visual-only head-alignment body shift to safe room-scale bounds.
pub fn clamp_visual_shift(delta: Vec3) -> Vec3 {
    if !delta.is_finite() {
        return Vec3::ZERO;
    }
    let mut xy = delta.truncate();
    let xy_len = xy.length();
    if xy_len > MAX_VR_VISUAL_SHIFT_XY {
        xy *= MAX_VR_VISUAL_SHIFT_XY / xy_len;
    }
    let z = delta.z.clamp(-MAX_VR_VISUAL_SHIFT_Z_DOWN, MAX_VR_VISUAL_SHIFT_Z_UP);
    Vec3::new(xy.x, xy.y, z)
}

/// Compute the clamped visual-only world-space shift needed to anchor the
/// avatar's posed eye point directly at the live VR headset eye position.
pub fn visual_head_shift(head_world: Vec3, base_pos: Vec3, base_rot: Quat, eye_local: Vec3) -> Vec3 {
    if !head_world.is_finite()
        || !base_pos.is_finite()
        || !base_rot.is_finite()
        || base_rot.length_squared() < 1e-6
        || !eye_local.is_finite()
    {
        return Vec3::ZERO;
    }
    let unshifted_eye = base_pos + base_rot.normalize() * eye_local;
    clamp_visual_shift(head_world - unshifted_eye)
}

#[derive(Clone, Copy, Debug)]
pub struct VrHandWorld {
    pub position: Vec3,
    pub rotation: Quat,
    pub fingers: [f32; 5],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VrWorldTargets {
    pub head_rotation: Option<Quat>,
    pub hands: [Option<VrHandWorld>; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct VrHandLocal {
    pub position: Vec3,
    pub rotation: Quat,
    pub fingers: [f32; 5],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VrLocalTargets {
    pub head_rotation: Option<Quat>,
    pub hands: [Option<VrHandLocal>; 2],
    /// Optional avatar-local head-alignment body offset synced between VR peers.
    pub body_offset: Option<Vec3>,
}

impl VrWorldTargets {
    /// Convert world-space VR targets into avatar skeleton space.
    pub fn to_local(self, skeleton_model: Mat4) -> Option<VrLocalTargets> {
        let det = skeleton_model.determinant();
        if !skeleton_model.is_finite() || !det.is_finite() || det.abs() < 1e-8 {
            return None;
        }
        let model_inv = skeleton_model.inverse();
        let (_, rot, _) = skeleton_model.to_scale_rotation_translation();
        if !rot.is_finite() || rot.length_squared() < 1e-8 {
            return None;
        }
        let rot_inv = rot.normalize().inverse();

        let head_rotation = self
            .head_rotation
            .filter(|q| q.is_finite() && q.length_squared() > 0.5)
            .map(|q| (rot_inv * q.normalize()).normalize());

        let hands = self.hands.map(|hand| {
            let h = hand?;
            if !h.position.is_finite() || !h.rotation.is_finite() || h.rotation.length_squared() < 0.5 {
                return None;
            }
            let position = model_inv.transform_point3(h.position);
            let rotation = (rot_inv * h.rotation.normalize()).normalize();
            let fingers = h.fingers.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 });
            (position.is_finite() && rotation.is_finite()).then_some(VrHandLocal {
                position,
                rotation,
                fingers,
            })
        });

        Some(VrLocalTargets {
            head_rotation,
            hands,
            body_offset: None,
        })
    }
}

fn extract_twist(q: Quat, axis: Vec3) -> Quat {
    let proj = axis * Vec3::new(q.x, q.y, q.z).dot(axis);
    let raw = Quat::from_xyzw(proj.x, proj.y, proj.z, q.w);
    let len_sq = raw.length_squared();
    let t = if len_sq.is_finite() && len_sq > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    };
    if t.w < 0.0 { -t } else { t }
}

/// Apply live VR head/neck rotation and dual-arm analytic IK directly onto
/// the evaluated local joint rotations.
pub(super) fn apply(rig: &Rig, rotations: &mut [Quat], positions: &[Vec3], pelvis: Vec3, scale: &[Vec3], targets: &VrLocalTargets) {
    // 1. Head, neck, and subtle upper-chest orientation relative to the animated chest.
    if let Some(target_head) = targets.head_rotation.filter(|q| q.is_finite() && q.length_squared() > 0.5)
        && let (Some(chest), Some(neck), Some(head)) = (
            rig.names.get("mChest").copied(),
            rig.names.get("mNeck").copied(),
            rig.names.get("mHead").copied(),
        )
    {
        let world = rig.world_with(rotations, pelvis, positions, scale);
        let (_, chest_rot, _) = world[chest].to_scale_rotation_translation();
        if chest_rot.is_finite() && chest_rot.length_squared() > 0.5 {
            let mut rel = (chest_rot.normalize().inverse() * target_head.normalize()).normalize();
            if rel.w < 0.0 {
                rel = -rel;
            }
            // Gimbal-free yaw/pitch/roll decomposition around SL axes (+X forward, +Y left, +Z up).
            let fwd = rel * Vec3::X;
            let pitch = (-fwd.z).clamp(-1.0, 1.0).asin();
            let yaw = if fwd.x.hypot(fwd.y) > 1e-4 { fwd.y.atan2(fwd.x) } else { 0.0 };
            let no_roll = (Quat::from_rotation_z(yaw) * Quat::from_rotation_y(pitch)).normalize();
            let roll_q = extract_twist((no_roll.inverse() * rel).normalize(), Vec3::X);
            let roll = 2.0 * roll_q.x.atan2(roll_q.w);
            let yaw_c = yaw.clamp(-MAX_HEAD_YAW, MAX_HEAD_YAW);
            let pitch_c = pitch.clamp(-MAX_HEAD_PITCH, MAX_HEAD_PITCH);
            let roll_c = roll.clamp(-MAX_HEAD_ROLL, MAX_HEAD_ROLL);
            // If an AO twisted/pitched/tilted mChest far away from the live headset,
            // absorb the excess into mChest so VR tracking always overrides the AO.
            let chest_yaw = (yaw - yaw_c).clamp(-MAX_CHEST_OVERRIDE_YAW, MAX_CHEST_OVERRIDE_YAW);
            let chest_pitch = ((pitch - pitch_c) + (pitch_c * CHEST_PITCH_SHARE).clamp(-MAX_CHEST_PITCH, MAX_CHEST_PITCH))
                .clamp(-MAX_CHEST_OVERRIDE_PITCH, MAX_CHEST_OVERRIDE_PITCH);
            let chest_roll = ((roll - roll_c) + (roll_c * CHEST_ROLL_SHARE).clamp(-MAX_CHEST_ROLL, MAX_CHEST_ROLL))
                .clamp(-MAX_CHEST_OVERRIDE_ROLL, MAX_CHEST_OVERRIDE_ROLL);
            let target_yaw = (yaw_c + chest_yaw).clamp(-MAX_HEAD_YAW - MAX_CHEST_OVERRIDE_YAW, MAX_HEAD_YAW + MAX_CHEST_OVERRIDE_YAW);
            let target_pitch = (pitch_c + chest_pitch - (pitch_c * CHEST_PITCH_SHARE).clamp(-MAX_CHEST_PITCH, MAX_CHEST_PITCH)).clamp(
                -MAX_HEAD_PITCH - MAX_CHEST_OVERRIDE_PITCH,
                MAX_HEAD_PITCH + MAX_CHEST_OVERRIDE_PITCH,
            );
            let target_roll = (roll_c + chest_roll - (roll_c * CHEST_ROLL_SHARE).clamp(-MAX_CHEST_ROLL, MAX_CHEST_ROLL))
                .clamp(-MAX_HEAD_ROLL - MAX_CHEST_OVERRIDE_ROLL, MAX_HEAD_ROLL + MAX_CHEST_OVERRIDE_ROLL);
            let chest_tilt =
                (Quat::from_rotation_z(chest_yaw) * Quat::from_rotation_y(chest_pitch) * Quat::from_rotation_x(chest_roll)).normalize();
            let desired =
                (Quat::from_rotation_z(target_yaw) * Quat::from_rotation_y(target_pitch) * Quat::from_rotation_x(target_roll)).normalize();
            if desired.is_finite() {
                if chest_tilt.is_finite() {
                    rotations[chest] = (rotations[chest] * chest_tilt).normalize();
                    let rem = (chest_tilt.inverse() * desired).normalize();
                    rotations[neck] = Quat::IDENTITY.slerp(rem, NECK_SHARE).normalize();
                    rotations[head] = Quat::IDENTITY.slerp(rem, HEAD_SHARE).normalize();
                } else {
                    rotations[neck] = Quat::IDENTITY.slerp(desired, NECK_SHARE).normalize();
                    rotations[head] = Quat::IDENTITY.slerp(desired, HEAD_SHARE).normalize();
                }
            }
        }
    }

    // 2. Left & right arm + wrist analytic 2-bone IK.
    if targets.hands.iter().all(Option::is_none) {
        return;
    }
    let world = rig.world_with(rotations, pelvis, positions, scale);
    let arms = [
        (0usize, "mShoulderLeft", "mElbowLeft", "mWristLeft", false),
        (1usize, "mShoulderRight", "mElbowRight", "mWristRight", true),
    ];
    for (idx, shoulder_name, elbow_name, wrist_name, is_right) in arms {
        let Some(hand) = targets.hands[idx] else {
            continue;
        };
        if !hand.position.is_finite() || !hand.rotation.is_finite() || hand.rotation.length_squared() < 0.5 {
            continue;
        }
        let (Some(shoulder), Some(elbow), Some(wrist)) = (
            rig.names.get(shoulder_name).copied(),
            rig.names.get(elbow_name).copied(),
            rig.names.get(wrist_name).copied(),
        ) else {
            continue;
        };
        let Some(parent) = rig.parent[shoulder] else {
            continue;
        };
        let (_, parent_rot, _) = world[parent].to_scale_rotation_translation();
        let (_, shoulder_rot, shoulder_pos) = world[shoulder].to_scale_rotation_translation();
        let (_, elbow_rot, elbow_pos) = world[elbow].to_scale_rotation_translation();
        let (_, wrist_rot, wrist_pos) = world[wrist].to_scale_rotation_translation();
        if !parent_rot.is_finite() || !shoulder_pos.is_finite() || hand.position.distance(shoulder_pos) > MAX_HAND_REACH_M {
            continue;
        }

        let wrist_scale = scale.get(wrist).copied().unwrap_or(rig.scale[wrist]);
        let contact = Vec3::new(0.0, if is_right { -0.065 } else { 0.065 }, -0.02) * wrist_scale;
        let hand_rot = hand.rotation.normalize();

        let side = if is_right { -1.0 } else { 1.0 };
        let base_pole = Vec3::new(-0.30, side * 0.65, -0.70).normalize();
        // The ulna runs from the pinky edge (-X) and dorsal side (+Z) of the wrist toward the elbow.
        let ulnar_dorsal = ((hand_rot * Vec3::NEG_X) * 0.65 + (hand_rot * Vec3::Z) * 0.35).normalize_or_zero();
        let mut pole = (base_pole * 0.45 + ulnar_dorsal * 0.55).normalize_or(base_pole);
        if hand.position.z < shoulder_pos.z + 0.15 {
            pole.z = pole.z.min(-0.15);
            pole = pole.normalize_or(base_pole);
        }

        let solved = hand_ik::solve(
            [shoulder_pos, elbow_pos, wrist_pos],
            [shoulder_rot.normalize(), elbow_rot.normalize(), wrist_rot.normalize()],
            parent_rot.normalize(),
            hand_ik::Target {
                position: hand.position,
                rotation: Some(hand_rot),
                contact,
            },
            pole,
        );
        if let Some([mut s, mut e, mut w]) = solved {
            let fallback_axis = if is_right { Vec3::NEG_Y } else { Vec3::Y };
            let shoulder_scale = scale.get(shoulder).copied().unwrap_or(rig.scale[shoulder]);
            let elbow_scale = scale.get(elbow).copied().unwrap_or(rig.scale[elbow]);
            let upper_offset = positions.get(elbow).copied().unwrap_or(rig.local_pos[elbow]) * shoulder_scale;
            let fore_offset = positions.get(wrist).copied().unwrap_or(rig.local_pos[wrist]) * elbow_scale;
            let upper_axis = upper_offset.try_normalize().unwrap_or(fallback_axis);
            let fore_axis = fore_offset.try_normalize().unwrap_or(fallback_axis);

            let s_world = (parent_rot.normalize() * s).normalize();
            let upper_dir = (s_world * upper_axis).normalize_or(upper_axis);
            let fore_dir = (s_world * e * fore_axis).normalize_or(upper_dir);
            let bend_sin = upper_dir.cross(fore_dir).length().clamp(0.0, 1.0);
            if bend_sin > 0.08 {
                let bend_out = (-fore_dir - upper_dir * (-fore_dir).dot(upper_dir)).try_normalize();
                let cur_back = s_world * Vec3::NEG_X;
                let cur_back_perp = (cur_back - upper_dir * cur_back.dot(upper_dir)).try_normalize();
                if let (Some(bo), Some(cb)) = (bend_out, cur_back_perp) {
                    let ang = cb.cross(bo).dot(upper_dir).atan2(cb.dot(bo));
                    let weight = ((bend_sin - 0.08) / 0.25).clamp(0.0, 1.0);
                    let s_align = Quat::from_axis_angle(upper_axis, ang * weight).normalize();
                    s = (s * s_align).normalize();
                    e = (s_align.inverse() * e).normalize();
                }
            }

            let wrist_twist = extract_twist(w, fore_axis);
            let elbow_twist = Quat::IDENTITY.slerp(wrist_twist, 0.65).normalize();
            e = (e * elbow_twist).normalize();
            w = (elbow_twist.inverse() * w).normalize();

            let straight = (1.0 - bend_sin / 0.30).clamp(0.0, 1.0);
            if straight > 0.0 {
                let shoulder_roll_twist = extract_twist(elbow_twist, upper_axis);
                let shoulder_roll = Quat::IDENTITY.slerp(shoulder_roll_twist, 0.35 * straight).normalize();
                s = (s * shoulder_roll).normalize();
                e = (shoulder_roll.inverse() * e).normalize();
            }

            rotations[shoulder] = s;
            rotations[elbow] = e;
            rotations[wrist] = w;
        }

        // 3. Bento 5-finger adduction, per-phalanx flexion & fist/thumb opposition.
        // Local wrist frame: +X thumb side, +Y (left) / -Y (right) fingertips, -Z palm side.
        // SL's Bento bind pose splays fingers wide in a starfish; we adduct them toward
        // `forward` and bend each phalanx around its own XY-projected perpendicular axis.
        let side_suffix = if is_right { "Right" } else { "Left" };
        let forward = if is_right { Vec3::NEG_Y } else { Vec3::Y };
        let fallback_axis = if is_right { Vec3::X } else { Vec3::NEG_X };
        let d_xy = |bone_idx: usize| -> Option<Vec3> {
            let p = positions.get(bone_idx).copied().unwrap_or(rig.local_pos[bone_idx]);
            Vec3::new(p.x, p.y, 0.0).try_normalize()
        };

        // Four fingers: Index (1), Middle (2), Ring (3), Pinky (4).
        let finger_specs: [(usize, &str, [f32; 3]); 4] = [
            (1, "Index", [1.38, 1.62, 1.05]),
            (2, "Middle", [1.40, 1.65, 1.05]),
            (3, "Ring", [1.42, 1.65, 1.05]),
            (4, "Pinky", [1.42, 1.60, 1.05]),
        ];
        for (f_idx, finger_name, fist_angles) in finger_specs {
            let raw_curl = hand.fingers[f_idx];
            if !raw_curl.is_finite() {
                continue;
            }
            let curl = raw_curl.clamp(0.0, 1.0);
            let n1 = format!("mHand{finger_name}1{side_suffix}");
            let n2 = format!("mHand{finger_name}2{side_suffix}");
            let n3 = format!("mHand{finger_name}3{side_suffix}");
            let (Some(&b1), Some(&b2), Some(&b3)) = (rig.names.get(n1.as_str()), rig.names.get(n2.as_str()), rig.names.get(n3.as_str()))
            else {
                continue;
            };
            let d1_xy = d_xy(b2).unwrap_or(forward);
            let d2_xy = d_xy(b3).unwrap_or(d1_xy);
            let ax1 = d1_xy.cross(Vec3::NEG_Z).try_normalize().unwrap_or(fallback_axis);
            let ax2 = d2_xy.cross(Vec3::NEG_Z).try_normalize().unwrap_or(ax1);
            let align_z = d1_xy.cross(forward).z.atan2(d1_xy.dot(forward)).clamp(-0.85, 0.85);
            let adduct = 0.70 + 0.25 * curl;
            let open_angles = [0.06_f32, 0.10, 0.06];
            let a1 = open_angles[0] + (fist_angles[0] - open_angles[0]) * curl;
            let a2 = open_angles[1] + (fist_angles[1] - open_angles[1]) * curl;
            let a3 = open_angles[2] + (fist_angles[2] - open_angles[2]) * curl;
            rotations[b1] = (Quat::from_rotation_z(align_z * adduct) * Quat::from_axis_angle(ax1, a1)).normalize();
            rotations[b2] = Quat::from_axis_angle(ax2, a2).normalize();
            rotations[b3] = Quat::from_axis_angle(ax2, a3).normalize();
        }

        // Thumb (0): inward swing, palmar drop, and pronation across the curled fingers.
        if hand.fingers[0].is_finite() {
            let curl = hand.fingers[0].clamp(0.0, 1.0);
            let n1 = format!("mHandThumb1{side_suffix}");
            let n2 = format!("mHandThumb2{side_suffix}");
            let n3 = format!("mHandThumb3{side_suffix}");
            if let (Some(&b1), Some(&b2), Some(&b3)) = (rig.names.get(n1.as_str()), rig.names.get(n2.as_str()), rig.names.get(n3.as_str()))
            {
                let d1_raw = positions.get(b2).copied().unwrap_or(rig.local_pos[b2]);
                let d1_unit = d1_raw
                    .try_normalize()
                    .unwrap_or_else(|| Vec3::new(0.66, if is_right { -0.75 } else { 0.75 }, 0.0).normalize());
                let d1_xy = Vec3::new(d1_raw.x, d1_raw.y, 0.0).try_normalize().unwrap_or(d1_unit);
                let d2_xy = d_xy(b3).unwrap_or(d1_xy);
                let ax1 = d1_xy.cross(Vec3::NEG_Z).try_normalize().unwrap_or(fallback_axis);
                let ax2 = d2_xy.cross(Vec3::NEG_Z).try_normalize().unwrap_or(ax1);
                let align_z = d1_xy.cross(forward).z.atan2(d1_xy.dot(forward)).clamp(-1.0, 1.0);
                let swing = 0.15 + 0.40 * curl;
                let drop = 0.18 + 0.40 * curl;
                let pronation = 0.30 + 0.75 * curl;
                let roll = if is_right { -pronation } else { pronation };
                let t2 = 0.08 + 0.57 * curl;
                let t3 = 0.08 + 0.82 * curl;
                rotations[b1] =
                    (Quat::from_rotation_z(align_z * swing) * Quat::from_axis_angle(ax1, drop) * Quat::from_axis_angle(d1_unit, roll))
                        .normalize();
                rotations[b2] = Quat::from_axis_angle(ax2, t2).normalize();
                rotations[b3] = Quat::from_axis_angle(ax2, t3).normalize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::Skeleton;

    fn test_rig() -> Rig {
        let skeleton = Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton");
        Rig::new(&skeleton)
    }

    #[test]
    fn vr_ik_head_tracks_and_clamps_extreme_turns() {
        let rig = test_rig();
        let mut rot = rig.local_rot.clone();
        let pos = rig.local_pos.clone();
        let scale = rig.scale.clone();

        let desired = Quat::from_euler(glam::EulerRot::ZYX, 0.45, -0.3, 0.15);
        apply(
            &rig,
            &mut rot,
            &pos,
            Vec3::ZERO,
            &scale,
            &VrLocalTargets {
                head_rotation: Some(desired),
                hands: [None, None],
                body_offset: None,
            },
        );
        let world = rig.world_with(&rot, Vec3::ZERO, &pos, &scale);
        let head = rig.names["mHead"];
        let (_, posed_head, _) = world[head].to_scale_rotation_translation();
        assert!(posed_head.normalize().angle_between(desired) < 0.05, "head should track target");

        // 180-degree backward turn should clamp safely within MAX_HEAD_YAW.
        let backward = Quat::from_rotation_z(std::f32::consts::PI);
        apply(
            &rig,
            &mut rot,
            &pos,
            Vec3::ZERO,
            &scale,
            &VrLocalTargets {
                head_rotation: Some(backward),
                hands: [None, None],
                body_offset: None,
            },
        );
        let world = rig.world_with(&rot, Vec3::ZERO, &pos, &scale);
        let chest = rig.names["mChest"];
        let (_, chest_q, _) = world[chest].to_scale_rotation_translation();
        let (_, head_q, _) = world[head].to_scale_rotation_translation();
        let (yaw, _, _) = (chest_q.inverse() * head_q).normalize().to_euler(glam::EulerRot::ZYX);
        assert!(yaw.abs() <= MAX_HEAD_YAW + 0.02, "yaw clamped: {yaw}");
    }

    #[test]
    fn vr_ik_overrides_strong_ao_chest_twist_and_arm_pose() {
        let rig = test_rig();
        let chest = rig.names["mChest"];
        let head = rig.names["mHead"];
        let mut rot = rig.local_rot.clone();
        // Simulate an aggressive priority-6 AO twisting mChest 55 deg right and pitching back.
        rot[chest] = (Quat::from_rotation_z(-55.0_f32.to_radians()) * Quat::from_rotation_y(-20.0_f32.to_radians())).normalize();

        // User looks 40 deg left (95 deg from AO chest, beyond MAX_HEAD_YAW = 80 deg).
        let target_head = Quat::from_rotation_z(40.0_f32.to_radians());
        apply(
            &rig,
            &mut rot,
            &rig.local_pos,
            Vec3::ZERO,
            &rig.scale,
            &VrLocalTargets {
                head_rotation: Some(target_head),
                hands: [None, None],
                body_offset: None,
            },
        );
        let world = rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let (_, posed_head, _) = world[head].to_scale_rotation_translation();
        assert!(
            posed_head.normalize().angle_between(target_head) < 0.03,
            "VR head tracking must override AO chest twist: got {posed_head:?} vs {target_head:?}"
        );
    }

    #[test]
    fn vr_ik_head_tilt_tracks_roll_with_chest_lean_and_no_gimbal_lock() {
        let rig = test_rig();
        let chest = rig.names["mChest"];
        let head = rig.names["mHead"];

        // Deep right tilt (60 deg) should track exactly and share subtle tilt into mChest.
        let mut rot = rig.local_rot.clone();
        let right_tilt = Quat::from_rotation_x(60.0_f32.to_radians());
        apply(
            &rig,
            &mut rot,
            &rig.local_pos,
            Vec3::ZERO,
            &rig.scale,
            &VrLocalTargets {
                head_rotation: Some(right_tilt),
                hands: [None, None],
                body_offset: None,
            },
        );
        let world = rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let (_, chest_q, _) = world[chest].to_scale_rotation_translation();
        let (_, head_q, _) = world[head].to_scale_rotation_translation();
        assert!(
            head_q.normalize().angle_between(right_tilt) < 0.02,
            "60 deg head tilt should reach target: {:?}",
            head_q
        );
        assert!(
            (chest_q.normalize() * Vec3::Z).y < -0.2,
            "chest should lean subtly right with head tilt: {:?}",
            chest_q * Vec3::Z
        );

        // Tilted head while looking steeply down (70 deg pitch + 35 deg left roll) must not gimbal-snap.
        let mut rot = rig.local_rot.clone();
        let steep =
            (Quat::from_rotation_z(0.2) * Quat::from_rotation_y(70.0_f32.to_radians()) * Quat::from_rotation_x(-35.0_f32.to_radians()))
                .normalize();
        apply(
            &rig,
            &mut rot,
            &rig.local_pos,
            Vec3::ZERO,
            &rig.scale,
            &VrLocalTargets {
                head_rotation: Some(steep),
                hands: [None, None],
                body_offset: None,
            },
        );
        let world = rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let (_, head_q, _) = world[head].to_scale_rotation_translation();
        assert!(
            head_q.normalize().angle_between(steep) < 0.03,
            "steep pitch + roll should track cleanly without gimbal flip"
        );
    }

    #[test]
    fn vr_ik_places_both_palms_on_forward_targets_with_natural_elbows() {
        let rig = test_rig();
        let mut rot = rig.local_rot.clone();
        let pos = rig.local_pos.clone();
        let scale = rig.scale.clone();

        let base_world = rig.world_with(&rot, Vec3::ZERO, &pos, &scale);
        let l_sh = base_world[rig.names["mShoulderLeft"]].w_axis.truncate();
        let r_sh = base_world[rig.names["mShoulderRight"]].w_axis.truncate();

        let l_target = VrHandLocal {
            position: l_sh + Vec3::new(0.32, 0.02, -0.10),
            rotation: Quat::from_mat3(&glam::Mat3::from_cols(Vec3::Z, Vec3::X, Vec3::Y)).normalize(),
            fingers: [0.0; 5],
        };
        let r_target = VrHandLocal {
            position: r_sh + Vec3::new(0.34, -0.02, -0.08),
            rotation: Quat::from_mat3(&glam::Mat3::from_cols(Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y)).normalize(),
            fingers: [0.0; 5],
        };

        apply(
            &rig,
            &mut rot,
            &pos,
            Vec3::ZERO,
            &scale,
            &VrLocalTargets {
                head_rotation: None,
                hands: [Some(l_target), Some(r_target)],
                body_offset: None,
            },
        );
        let world = rig.world_with(&rot, Vec3::ZERO, &pos, &scale);
        for (wrist_name, elbow_name, target, is_right) in [
            ("mWristLeft", "mElbowLeft", l_target, false),
            ("mWristRight", "mElbowRight", r_target, true),
        ] {
            let wrist = rig.names[wrist_name];
            let elbow = rig.names[elbow_name];
            let (_, wrist_q, wrist_p) = world[wrist].to_scale_rotation_translation();
            let elbow_p = world[elbow].w_axis.truncate();
            let contact = Vec3::new(0.0, if is_right { -0.065 } else { 0.065 }, -0.02) * scale[wrist];
            let palm = wrist_p + wrist_q.normalize() * contact;
            assert!(
                palm.distance(target.position) < 0.02,
                "{wrist_name} palm missed target: {palm:?} vs {:?}",
                target.position
            );
            assert!(
                wrist_q.normalize().angle_between(target.rotation) < 0.02,
                "{wrist_name} wrist orientation mismatch"
            );
            let sh_p = if is_right { r_sh } else { l_sh };
            assert!(
                elbow_p.z < sh_p.z,
                "{wrist_name} elbow should bend downward: {elbow_p:?} vs {sh_p:?}"
            );
        }
    }

    #[test]
    fn vr_ik_rejects_nan_and_out_of_range_targets() {
        let rig = test_rig();
        let original = rig.local_rot.clone();
        let mut rot = original.clone();
        let pos = rig.local_pos.clone();
        let scale = rig.scale.clone();

        apply(
            &rig,
            &mut rot,
            &pos,
            Vec3::ZERO,
            &scale,
            &VrLocalTargets {
                head_rotation: Some(Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)),
                hands: [
                    Some(VrHandLocal {
                        position: Vec3::new(100.0, 0.0, 0.0),
                        rotation: Quat::IDENTITY,
                        fingers: [0.0; 5],
                    }),
                    Some(VrHandLocal {
                        position: Vec3::new(f32::NAN, 0.0, 0.0),
                        rotation: Quat::IDENTITY,
                        fingers: [0.0; 5],
                    }),
                ],
                body_offset: None,
            },
        );
        assert_eq!(rot, original);
    }

    #[test]
    fn vr_ik_curls_bento_fingers_toward_palm() {
        let rig = test_rig();
        let base_world = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let l_sh = base_world[rig.names["mShoulderLeft"]].w_axis.truncate();
        let r_sh = base_world[rig.names["mShoulderRight"]].w_axis.truncate();

        let run = |curl: f32| {
            let mut rot = rig.local_rot.clone();
            apply(
                &rig,
                &mut rot,
                &rig.local_pos,
                Vec3::ZERO,
                &rig.scale,
                &VrLocalTargets {
                    head_rotation: None,
                    hands: [
                        Some(VrHandLocal {
                            position: l_sh + Vec3::new(0.0, 0.30, 0.0),
                            rotation: Quat::IDENTITY,
                            fingers: [curl; 5],
                        }),
                        Some(VrHandLocal {
                            position: r_sh + Vec3::new(0.0, -0.30, 0.0),
                            rotation: Quat::IDENTITY,
                            fingers: [curl; 5],
                        }),
                    ],
                    body_offset: None,
                },
            );
            let world = rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
            (rot, world)
        };

        let (_, open_world) = run(0.0);
        let (_, fist_world) = run(1.0);
        for (side_suffix, wrist_name) in [("Left", "mWristLeft"), ("Right", "mWristRight")] {
            let w_idx = rig.names[wrist_name];
            let w_inv_b = base_world[w_idx].inverse();
            let w_inv_o = open_world[w_idx].inverse();
            let w_inv_f = fist_world[w_idx].inverse();

            // Open hand (curl = 0.0) should reduce T-pose starfish lateral splay.
            for finger_name in ["Pinky", "Index"] {
                let kn_name = format!("mHand{finger_name}1{side_suffix}");
                let tip_name = format!("mHand{finger_name}3{side_suffix}");
                let kn_idx = rig.names[kn_name.as_str()];
                let t_idx = rig.names[tip_name.as_str()];
                let kn_b = w_inv_b.transform_point3(base_world[kn_idx].w_axis.truncate());
                let t_b = w_inv_b.transform_point3(base_world[t_idx].w_axis.truncate());
                let kn_o = w_inv_o.transform_point3(open_world[kn_idx].w_axis.truncate());
                let t_o = w_inv_o.transform_point3(open_world[t_idx].w_axis.truncate());
                assert!(
                    (t_o.x - kn_o.x).abs() < (t_b.x - kn_b.x).abs(),
                    "{tip_name} open hand should reduce T-pose splay: base_dx={} open_dx={}",
                    (t_b.x - kn_b.x).abs(),
                    (t_o.x - kn_o.x).abs()
                );
            }

            // Closed fist (curl = 1.0): all 4 fingers fold into the palm with tight lateral alignment.
            for finger_name in ["Index", "Middle", "Ring", "Pinky"] {
                let kn_name = format!("mHand{finger_name}1{side_suffix}");
                let tip_name = format!("mHand{finger_name}3{side_suffix}");
                let kn_idx = rig.names[kn_name.as_str()];
                let t_idx = rig.names[tip_name.as_str()];
                let kn_f = w_inv_f.transform_point3(fist_world[kn_idx].w_axis.truncate());
                let tip_o = w_inv_o.transform_point3(open_world[t_idx].w_axis.truncate());
                let tip_f = w_inv_f.transform_point3(fist_world[t_idx].w_axis.truncate());
                assert!(
                    tip_f.z < kn_f.z - 0.02 && tip_f.z < tip_o.z,
                    "{tip_name} should curl palmar into palm (-Z): knuckle={kn_f:?} open={tip_o:?} fist={tip_f:?}"
                );
                assert!(
                    tip_f.z < 0.015,
                    "{tip_name} should stay on palmar side (not dorsal): fist={tip_f:?}"
                );
                assert!(
                    tip_f.y.abs() < kn_f.y.abs(),
                    "{tip_name} should fold back past 90 deg into palm: knuckle={kn_f:?} fist={tip_f:?}"
                );
                assert!(
                    (tip_f.x - kn_f.x).abs() < 0.025,
                    "{tip_name} should align tightly in fist: knuckle={kn_f:?} fist={tip_f:?}"
                );
            }

            // Closed fist thumb curls palmar AND opposes inward (-X) across the palm.
            let th_name = format!("mHandThumb3{side_suffix}");
            let th_idx = rig.names[th_name.as_str()];
            let th_o = w_inv_o.transform_point3(open_world[th_idx].w_axis.truncate());
            let th_f = w_inv_f.transform_point3(fist_world[th_idx].w_axis.truncate());
            assert!(
                th_f.z < th_o.z - 0.02,
                "{th_name} should curl toward palm (-Z): open={th_o:?} fist={th_f:?}"
            );
            assert!(
                th_f.x < th_o.x - 0.015,
                "{th_name} should oppose inward (-X) across palm: open={th_o:?} fist={th_f:?}"
            );
        }
    }

    #[test]
    fn vr_ik_arms_distribute_forearm_twist_and_swing_elbow_naturally() {
        let rig = test_rig();
        let base_world = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let l_sh = base_world[rig.names["mShoulderLeft"]].w_axis.truncate();
        let r_sh = base_world[rig.names["mShoulderRight"]].w_axis.truncate();

        let run_arm = |is_right: bool, hand_rot: Quat| {
            let mut rot = rig.local_rot.clone();
            let sh = if is_right { r_sh } else { l_sh };
            let target = VrHandLocal {
                position: sh + Vec3::new(0.32, if is_right { -0.02 } else { 0.02 }, -0.10),
                rotation: hand_rot.normalize(),
                fingers: [0.0; 5],
            };
            apply(
                &rig,
                &mut rot,
                &rig.local_pos,
                Vec3::ZERO,
                &rig.scale,
                &VrLocalTargets {
                    head_rotation: None,
                    hands: if is_right { [None, Some(target)] } else { [Some(target), None] },
                    body_offset: None,
                },
            );
            let world = rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
            (rot, world, target)
        };

        let cases = [
            (
                false,
                1.0_f32,
                "mElbowLeft",
                "mWristLeft",
                Quat::from_mat3(&glam::Mat3::from_cols(Vec3::Z, Vec3::X, Vec3::Y)).normalize(),
                std::f32::consts::FRAC_PI_2,
            ),
            (
                true,
                -1.0_f32,
                "mElbowRight",
                "mWristRight",
                Quat::from_mat3(&glam::Mat3::from_cols(Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y)).normalize(),
                -std::f32::consts::FRAC_PI_2,
            ),
        ];
        for (is_right, side, elbow_name, wrist_name, neutral, down_roll) in cases {
            let arm_axis = if is_right { Vec3::NEG_Y } else { Vec3::Y };
            let elbow_idx = rig.names[elbow_name];
            let wrist_idx = rig.names[wrist_name];
            let palm_down = (Quat::from_rotation_x(down_roll) * neutral).normalize();
            let palm_up = (Quat::from_rotation_x(-down_roll) * neutral).normalize();

            let (rot_n, world_n, tgt_n) = run_arm(is_right, neutral);
            let (rot_d, world_d, tgt_d) = run_arm(is_right, palm_down);
            let (rot_u, world_u, tgt_u) = run_arm(is_right, palm_up);

            for (label, rot, world, tgt) in [
                ("neutral", &rot_n, &world_n, &tgt_n),
                ("palm_down", &rot_d, &world_d, &tgt_d),
                ("palm_up", &rot_u, &world_u, &tgt_u),
            ] {
                let (_, wrist_q, wrist_p) = world[wrist_idx].to_scale_rotation_translation();
                let contact = Vec3::new(0.0, if is_right { -0.065 } else { 0.065 }, -0.02) * rig.scale[wrist_idx];
                let palm = wrist_p + wrist_q.normalize() * contact;
                assert!(
                    palm.distance(tgt.position) < 0.02,
                    "{wrist_name} {label} palm missed: {palm:?} vs {:?}",
                    tgt.position
                );
                assert!(
                    wrist_q.normalize().angle_between(tgt.rotation) < 0.02,
                    "{wrist_name} {label} orientation mismatch"
                );
                let wt = extract_twist(rot[wrist_idx], arm_axis);
                let wt_ang = wt.angle_between(Quat::IDENTITY);
                assert!(wt_ang < 0.75, "{wrist_name} {label} carried too much twist: {wt_ang:.3} rad");
            }

            let elbow_diff = rot_d[elbow_idx].angle_between(rot_u[elbow_idx]);
            assert!(
                elbow_diff > 0.3,
                "{elbow_name} should rotate naturally between palm-up and palm-down: {elbow_diff:.3} rad"
            );
            let elbow_down = world_d[elbow_idx].w_axis.truncate();
            let elbow_up = world_u[elbow_idx].w_axis.truncate();
            assert!(
                (elbow_down.y - elbow_up.y) * side > 0.02,
                "{elbow_name} should swing outward when palm turns down: down={elbow_down:?} up={elbow_up:?}"
            );
        }
    }

    #[test]
    fn vr_visual_head_shift_aligns_eyes_and_keeps_controllers_world_pinned() {
        let base_pos = Vec3::new(10.0, 20.0, 30.0);
        let base_rot = Quat::from_rotation_z(0.5);
        let eye_local = Vec3::new(0.12, 0.0, 0.72);
        let unshifted_eye = base_pos + base_rot * eye_local;

        // Sub-18 cm horizontal lean (below BodyFollow threshold) and vertical crouch.
        let head_world = unshifted_eye + Vec3::new(0.11, -0.07, -0.35);
        let shift = visual_head_shift(head_world, base_pos, base_rot, eye_local);
        assert!(shift.abs_diff_eq(Vec3::new(0.11, -0.07, -0.35), 1e-5));
        assert!((base_pos + shift + base_rot * eye_local).abs_diff_eq(head_world, 1e-5));

        // Right-stick rig turn leaves head_world fixed while base_rot turns 90 deg right.
        let turned_rot = Quat::from_rotation_z(0.5 - std::f32::consts::FRAC_PI_2);
        let turn_shift = visual_head_shift(head_world, base_pos, turned_rot, eye_local);
        assert!((base_pos + turn_shift + turned_rot * eye_local).abs_diff_eq(head_world, 1e-5));

        // Controllers converted through the shifted skeleton model still round-trip to the exact world point.
        let shifted_model = Mat4::from_rotation_translation(turned_rot, base_pos + turn_shift);
        let hand_world = head_world + Vec3::new(0.35, -0.25, -0.30);
        let targets = VrWorldTargets {
            head_rotation: Some(turned_rot),
            hands: [
                None,
                Some(VrHandWorld {
                    position: hand_world,
                    rotation: turned_rot,
                    fingers: [0.0; 5],
                }),
            ],
        };
        let local = targets.to_local(shifted_model).expect("to_local");
        let hand_local = local.hands[1].expect("right hand");
        assert!(shifted_model.transform_point3(hand_local.position).abs_diff_eq(hand_world, 1e-4));

        // Extreme spikes clamp cleanly and non-finite inputs return zero.
        let far = unshifted_eye + Vec3::new(10.0, 0.0, -5.0);
        let clamped = visual_head_shift(far, base_pos, base_rot, eye_local);
        assert!((clamped.truncate().length() - MAX_VR_VISUAL_SHIFT_XY).abs() < 1e-4);
        assert!((clamped.z - (-MAX_VR_VISUAL_SHIFT_Z_DOWN)).abs() < 1e-4);
        assert_eq!(visual_head_shift(Vec3::splat(f32::NAN), base_pos, base_rot, eye_local), Vec3::ZERO);
    }

    #[test]
    fn vr_arm_ik_preserves_hand_contact_with_joint_offset_override() {
        let rig = test_rig();
        let mut local_pos = rig.local_pos.clone();
        let shoulder_l = rig.names["mShoulderLeft"];
        let wrist_l = rig.names["mWristLeft"];
        // Simulate a mesh joint-position override with a substantial X component.
        local_pos[wrist_l] = Vec3::new(0.10, 0.205, 0.0);

        let mut rotations = vec![Quat::IDENTITY; rig.len()];
        let rest_world = rig.world_with(&rotations, Vec3::ZERO, &local_pos, &rig.scale);
        let (_, _, shoulder_pos) = rest_world[shoulder_l].to_scale_rotation_translation();
        let target_pos = shoulder_pos + Vec3::new(0.28, 0.10, -0.18);
        let target_rot = (Quat::from_rotation_y(0.75) * Quat::from_rotation_x(0.4)).normalize();
        let targets = VrLocalTargets {
            head_rotation: None,
            hands: [
                Some(VrHandLocal {
                    position: target_pos,
                    rotation: target_rot,
                    fingers: [0.0; 5],
                }),
                None,
            ],
            body_offset: None,
        };
        apply(&rig, &mut rotations, &local_pos, Vec3::ZERO, &rig.scale, &targets);
        let solved = rig.world_with(&rotations, Vec3::ZERO, &local_pos, &rig.scale);
        let (_, w_rot, w_pos) = solved[wrist_l].to_scale_rotation_translation();
        let contact = Vec3::new(0.0, 0.065, -0.02) * rig.scale[wrist_l];
        let palm_pos = w_pos + w_rot.normalize() * contact;
        assert!(
            palm_pos.distance(target_pos) < 0.015,
            "palm left target with joint override: palm={palm_pos:?}, target={target_pos:?}"
        );
    }
}
