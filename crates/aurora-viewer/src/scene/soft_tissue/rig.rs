// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Soft-tissue skeleton rig landmarks, collider capsules, and segment geometry helpers.

use super::*;

/// The four anatomical collision-volume zones driven by soft-tissue physics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    LeftPec = 0,
    RightPec = 1,
    Butt = 2,
    Belly = 3,
}

impl Zone {
    pub(super) const ALL: [Zone; 4] = [Zone::LeftPec, Zone::RightPec, Zone::Butt, Zone::Belly];

    pub(super) fn parent_index(self) -> usize {
        match self {
            Zone::LeftPec | Zone::RightPec => 0, // mChest
            Zone::Butt | Zone::Belly => 1,       // mPelvis
        }
    }

    /// +1 for left side (+Y), -1 for right side (-Y), 0 for midline.
    pub(super) fn side(self) -> f32 {
        match self {
            Zone::LeftPec => 1.0,
            Zone::RightPec => -1.0,
            Zone::Butt | Zone::Belly => 0.0,
        }
    }
}

/// Joint indices resolved once from `anim::Rig`.
#[derive(Clone, Debug)]
pub struct SoftTissueRig {
    /// `[mChest, mPelvis]`
    pub parents: [usize; 2],
    /// `[LEFT_PEC, RIGHT_PEC, BUTT, BELLY]`
    pub volumes: [usize; 4],
    /// Limb joints for analytical capsule collisions (upper arms, forearms, hands, thighs).
    pub left_shoulder: Option<usize>,
    pub left_elbow: Option<usize>,
    pub left_wrist: Option<usize>,
    pub left_hand_tip: Option<usize>,
    pub right_shoulder: Option<usize>,
    pub right_elbow: Option<usize>,
    pub right_wrist: Option<usize>,
    pub right_hand_tip: Option<usize>,
    pub left_hip: Option<usize>,
    pub left_knee: Option<usize>,
    pub left_ankle: Option<usize>,
    pub right_hip: Option<usize>,
    pub right_knee: Option<usize>,
    pub right_ankle: Option<usize>,
    pub l_upper_leg: Option<usize>,
    pub r_upper_leg: Option<usize>,
    pub l_lower_leg: Option<usize>,
    pub r_lower_leg: Option<usize>,
    pub l_upper_arm: Option<usize>,
    pub r_upper_arm: Option<usize>,
    pub left_handle: Option<usize>,
    pub right_handle: Option<usize>,
    pub pelvis_vol: Option<usize>,
    pub neck: Option<usize>,
    pub head: Option<usize>,
    // Bento fingertip joints for precision hand/finger indentation on body and face
    pub left_index_base: Option<usize>,
    pub left_index_tip: Option<usize>,
    pub left_middle_tip: Option<usize>,
    pub right_index_base: Option<usize>,
    pub right_index_tip: Option<usize>,
    pub right_middle_tip: Option<usize>,
    /// Bento finger joint chains `[L, R][Thumb, Index, Middle, Ring, Pinky][1..=3]` for surface conformity.
    pub hand_fingers: [[[Option<usize>; 3]; 5]; 2],
    // Bento facial, eye, mouth, nose & ear landmarks (identity-preserving Phase 4)
    pub skull: Option<usize>,
    pub eye_left: Option<usize>,
    pub eye_right: Option<usize>,
    pub eye_alt_left: Option<usize>,
    pub eye_alt_right: Option<usize>,
    pub jaw: Option<usize>,
    pub chin: Option<usize>,
    pub cheek_upper_left: Option<usize>,
    pub cheek_lower_left: Option<usize>,
    pub cheek_upper_right: Option<usize>,
    pub cheek_lower_right: Option<usize>,
    pub lip_upper_center: Option<usize>,
    pub lip_lower_center: Option<usize>,
    pub lip_corner_left: Option<usize>,
    pub lip_corner_right: Option<usize>,
    pub nose_center: Option<usize>,
    pub nose_base: Option<usize>,
    pub nose_bridge: Option<usize>,
    pub ear1_left: Option<usize>,
    pub ear2_left: Option<usize>,
    pub ear1_right: Option<usize>,
    pub ear2_right: Option<usize>,
    pub groin: Option<usize>,
    pub groin_attach: Option<usize>,
    /// 288-bit strict rigid-lock mask: eyes, eyelids, eye corners, brows, teeth, tongue, forehead, nasal bridge, skull.
    pub face_lock_bits: [u32; 9],
    /// 288-bit allow masks per facial surface family (used by Phase 4B GPU shaders).
    pub face_head_bits: [u32; 9],
    pub face_lip_upper_bits: [u32; 9],
    pub face_lip_lower_bits: [u32; 9],
    pub face_nose_bits: [u32; 9],
    pub face_ear_l_bits: [u32; 9],
    pub face_ear_r_bits: [u32; 9],
}

impl SoftTissueRig {
    pub fn new(rig: &Rig) -> Option<Self> {
        let j = |name: &str| rig.names.get(name).copied();
        fn set_bit(bits: &mut [u32; 9], idx: usize) {
            if idx < 288 {
                bits[idx / 32] |= 1u32 << (idx % 32);
            }
        }
        let mut face_lock_bits = [0u32; 9];
        let mut face_head_bits = [0u32; 9];
        let mut face_lip_upper_bits = [0u32; 9];
        let mut face_lip_lower_bits = [0u32; 9];
        let mut face_nose_bits = [0u32; 9];
        let mut face_ear_l_bits = [0u32; 9];
        let mut face_ear_r_bits = [0u32; 9];

        for (name, &idx) in &rig.names {
            let n = name.as_str();
            let locked = n.starts_with("mEye")
                || n.starts_with("mFaceEye")
                || n.starts_with("mFaceTeeth")
                || n.starts_with("mFaceTongue")
                || n.starts_with("mFaceForehead")
                || n == "mFaceNoseBridge"
                || n == "mSkull";
            if locked {
                set_bit(&mut face_lock_bits, idx);
                continue;
            }
            if n == "mHead" || n == "HEAD" || n == "mFaceRoot" || n == "mFaceJaw" || n.starts_with("mFaceCheek") {
                set_bit(&mut face_head_bits, idx);
            }
            if n.starts_with("mFaceLipUpper") || n.starts_with("mFaceLipCorner") {
                set_bit(&mut face_lip_upper_bits, idx);
            }
            if n.starts_with("mFaceLipLower") || n.starts_with("mFaceLipCorner") {
                set_bit(&mut face_lip_lower_bits, idx);
            }
            if n.starts_with("mFaceNose") && n != "mFaceNoseBridge" {
                set_bit(&mut face_nose_bits, idx);
            }
            if n == "mFaceEar1Left" || n == "mFaceEar2Left" {
                set_bit(&mut face_ear_l_bits, idx);
            }
            if n == "mFaceEar1Right" || n == "mFaceEar2Right" {
                set_bit(&mut face_ear_r_bits, idx);
            }
        }

        Some(Self {
            parents: [j("mChest")?, j("mPelvis")?],
            volumes: [j("LEFT_PEC")?, j("RIGHT_PEC")?, j("BUTT")?, j("BELLY")?],
            left_shoulder: j("mShoulderLeft"),
            left_elbow: j("mElbowLeft"),
            left_wrist: j("mWristLeft"),
            left_hand_tip: j("mHandMiddle1Left"),
            right_shoulder: j("mShoulderRight"),
            right_elbow: j("mElbowRight"),
            right_wrist: j("mWristRight"),
            right_hand_tip: j("mHandMiddle1Right"),
            left_hip: j("mHipLeft"),
            left_knee: j("mKneeLeft"),
            left_ankle: j("mAnkleLeft"),
            right_hip: j("mHipRight"),
            right_knee: j("mKneeRight"),
            right_ankle: j("mAnkleRight"),
            l_upper_leg: j("L_UPPER_LEG"),
            r_upper_leg: j("R_UPPER_LEG"),
            l_lower_leg: j("L_LOWER_LEG"),
            r_lower_leg: j("R_LOWER_LEG"),
            l_upper_arm: j("L_UPPER_ARM"),
            r_upper_arm: j("R_UPPER_ARM"),
            left_handle: j("LEFT_HANDLE"),
            right_handle: j("RIGHT_HANDLE"),
            pelvis_vol: j("PELVIS"),
            neck: j("mNeck"),
            head: j("mHead"),
            left_index_base: j("mHandIndex1Left"),
            left_index_tip: j("mHandIndex3Left"),
            left_middle_tip: j("mHandMiddle3Left"),
            right_index_base: j("mHandIndex1Right"),
            right_index_tip: j("mHandIndex3Right"),
            right_middle_tip: j("mHandMiddle3Right"),
            hand_fingers: [
                [
                    [j("mHandThumb1Left"), j("mHandThumb2Left"), j("mHandThumb3Left")],
                    [j("mHandIndex1Left"), j("mHandIndex2Left"), j("mHandIndex3Left")],
                    [j("mHandMiddle1Left"), j("mHandMiddle2Left"), j("mHandMiddle3Left")],
                    [j("mHandRing1Left"), j("mHandRing2Left"), j("mHandRing3Left")],
                    [j("mHandPinky1Left"), j("mHandPinky2Left"), j("mHandPinky3Left")],
                ],
                [
                    [j("mHandThumb1Right"), j("mHandThumb2Right"), j("mHandThumb3Right")],
                    [j("mHandIndex1Right"), j("mHandIndex2Right"), j("mHandIndex3Right")],
                    [j("mHandMiddle1Right"), j("mHandMiddle2Right"), j("mHandMiddle3Right")],
                    [j("mHandRing1Right"), j("mHandRing2Right"), j("mHandRing3Right")],
                    [j("mHandPinky1Right"), j("mHandPinky2Right"), j("mHandPinky3Right")],
                ],
            ],
            skull: j("mSkull"),
            eye_left: j("mEyeLeft"),
            eye_right: j("mEyeRight"),
            eye_alt_left: j("mFaceEyeAltLeft"),
            eye_alt_right: j("mFaceEyeAltRight"),
            jaw: j("mFaceJaw"),
            chin: j("mFaceChin"),
            cheek_upper_left: j("mFaceCheekUpperLeft"),
            cheek_lower_left: j("mFaceCheekLowerLeft"),
            cheek_upper_right: j("mFaceCheekUpperRight"),
            cheek_lower_right: j("mFaceCheekLowerRight"),
            lip_upper_center: j("mFaceLipUpperCenter"),
            lip_lower_center: j("mFaceLipLowerCenter"),
            lip_corner_left: j("mFaceLipCornerLeft"),
            lip_corner_right: j("mFaceLipCornerRight"),
            nose_center: j("mFaceNoseCenter"),
            nose_base: j("mFaceNoseBase"),
            nose_bridge: j("mFaceNoseBridge"),
            ear1_left: j("mFaceEar1Left"),
            ear2_left: j("mFaceEar2Left"),
            ear1_right: j("mFaceEar1Right"),
            ear2_right: j("mFaceEar2Right"),
            groin: j("mGroin"),
            groin_attach: j("Groin"),
            face_lock_bits,
            face_head_bits,
            face_lip_upper_bits,
            face_lip_lower_bits,
            face_nose_bits,
            face_ear_l_bits,
            face_ear_r_bits,
        })
    }
}

/// Compact analytical capsule in skeleton space (shared by Tier 1.5 CPU contact
/// and Tier 2 GPU per-vertex indentation).
#[derive(Clone, Copy, Debug, Default)]
pub struct LimbCapsule {
    pub a: Vec3,
    pub b: Vec3,
    pub radius_a: f32,
    pub radius_b: f32,
    /// Endpoint velocities (m/s) in the capsule's coordinate space for kinetic impact detection.
    pub vel_a: Vec3,
    pub vel_b: Vec3,
    /// True when this capsule represents an actively simulated soft limb eligible for mutual mid-plane flattening.
    pub soft_limb: bool,
}

/// Bounded local surface contact plane (world wall, bed, couch, prop, or terrain)
/// expressed in the avatar's skeleton space.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContactPlane {
    /// Hit point on the external solid surface in skeleton space.
    pub point: Vec3,
    /// Outward surface normal (pointing from the solid object toward the soft tissue).
    pub normal: Vec3,
    /// Surface velocity (m/s) in skeleton space (non-zero for moving physical prims/props).
    pub velocity: Vec3,
    /// Which zone (`0..4`) probed this surface hit.
    pub zone: u8,
}

/// Full set of body-part capsules extracted from the current posed skeleton.
#[derive(Clone, Copy, Debug, Default)]
pub struct BodyColliders {
    /// `[left_upper_arm, right_upper_arm, left_forearm, right_forearm, left_hand, right_hand]`
    pub upper: [Option<LimbCapsule>; 6],
    /// `[left_thigh, right_thigh]`
    pub thighs: [Option<LimbCapsule>; 2],
    /// `[left_calf, right_calf]` (kneeling, cross-legged sits, leg-on-leg contact)
    pub calves: [Option<LimbCapsule>; 2],
    /// Own ribcage/torso capsule (used strictly to flatten upper arms resting against the sides)
    pub torso: Option<LimbCapsule>,
    /// Precision Bento fingertip capsules: `[L_index, L_middle, R_index, R_middle]` (~8-10 mm)
    pub fingers: [Option<LimbCapsule>; 4],
}

/// Extract world-space tapered capsules (arms, forearms, hands, thighs, torso, head)
/// for a posed avatar so nearby avatars can collide against it in their own skeleton space.
#[allow(clippy::too_many_arguments)]
pub fn extract_world_colliders(
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    root: (Vec3, Quat),
    clearance: f32,
    arm_scale: f32,
    thigh_scale: f32,
    hinge_trim: f32,
    soft_limb_mask: u8,
) -> Vec<LimbCapsule> {
    let local = extract_colliders(palette, soft_rig, clearance, arm_scale, thigh_scale, hinge_trim, [[0.0; 3]; 3]);
    let to_world = |cap: LimbCapsule, soft_limb: bool| LimbCapsule {
        a: root.0 + root.1 * cap.a,
        b: root.0 + root.1 * cap.b,
        radius_a: cap.radius_a,
        radius_b: cap.radius_b,
        vel_a: root.1 * cap.vel_a,
        vel_b: root.1 * cap.vel_b,
        soft_limb,
    };
    let soft_uarm = (soft_limb_mask & 1) != 0;
    let soft_thigh = (soft_limb_mask & 2) != 0;
    let soft_calf = (soft_limb_mask & 4) != 0;
    let mut out = Vec::with_capacity(18);
    for (i, cap) in local.upper.iter().enumerate() {
        if let Some(c) = cap {
            out.push(to_world(*c, i < 2 && soft_uarm));
        }
    }
    for cap in local.fingers.iter().flatten() {
        out.push(to_world(*cap, false));
    }
    for cap in local.thighs.iter().flatten() {
        out.push(to_world(*cap, soft_thigh));
    }
    for cap in local.calves.iter().flatten() {
        out.push(to_world(*cap, soft_calf));
    }
    if let Some((pelvis, chest)) = capsule_segment(palette, Some(soft_rig.parents[1]), Some(soft_rig.parents[0])) {
        out.push(to_world(
            LimbCapsule {
                a: pelvis,
                b: chest,
                radius_a: 0.130 * clearance,
                radius_b: 0.140 * clearance,
                vel_a: Vec3::ZERO,
                vel_b: Vec3::ZERO,
                soft_limb: false,
            },
            false,
        ));
    }
    if let Some((neck, head)) = capsule_segment(palette, soft_rig.neck, soft_rig.head) {
        out.push(to_world(
            LimbCapsule {
                a: neck,
                b: head,
                radius_a: 0.056 * clearance,
                radius_b: 0.088 * clearance,
                vel_a: Vec3::ZERO,
                vel_b: Vec3::ZERO,
                soft_limb: false,
            },
            false,
        ));
    }
    // Contoured face-front / chin collider for flush head-on-shoulder, cheek, or chest contact.
    if let Some(head_j) = soft_rig.head
        && let Some(hm) = palette.get(head_j)
    {
        let (_, h_rot, h_pos) = Mat4::from_cols_array_2d(hm).to_scale_rotation_translation();
        if h_pos.is_finite() {
            let h_rot = h_rot.normalize();
            let chin_p = soft_rig
                .chin
                .and_then(|j| palette.get(j))
                .map(|m| Vec3::from_slice(&m[3][..3]))
                .filter(|v| v.is_finite())
                .unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.082, 0.0, -0.025));
            let mid_face = h_pos + h_rot * Vec3::new(0.068, 0.0, 0.055);
            out.push(to_world(
                LimbCapsule {
                    a: chin_p,
                    b: mid_face,
                    radius_a: 0.044 * clearance,
                    radius_b: 0.064 * clearance,
                    vel_a: Vec3::ZERO,
                    vel_b: Vec3::ZERO,
                    soft_limb: false,
                },
                false,
            ));
        }
    }
    // Precision mouth / lip-front collider for avatar-to-avatar lip and cheek contact.
    if let Some((lc, rc)) = capsule_segment(palette, soft_rig.lip_corner_left, soft_rig.lip_corner_right) {
        out.push(to_world(
            LimbCapsule {
                a: lc,
                b: rc,
                radius_a: 0.013 * clearance,
                radius_b: 0.013 * clearance,
                vel_a: Vec3::ZERO,
                vel_b: Vec3::ZERO,
                soft_limb: false,
            },
            false,
        ));
    }
    out
}

pub(super) fn groin_segment_closest(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> (Vec3, Vec3) {
    let d1 = a1 - a0;
    let d2 = b1 - b0;
    let r = a0 - b0;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let (s, t) = if a <= 1e-8 && e <= 1e-8 {
        (0.0, 0.0)
    } else if a <= 1e-8 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-8 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > 1e-8 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    (a0 + d1 * s, b0 + d2 * t)
}

pub(super) fn extract_colliders(
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    clearance: f32,
    arm_scale: f32,
    thigh_scale: f32,
    hinge_trim: f32,
    limb_offsets: [[f32; 3]; 3],
) -> BodyColliders {
    let trim = hinge_trim.clamp(0.0, 0.65);
    let rot_of = |j: Option<usize>| -> Quat {
        j.and_then(|idx| palette.get(idx))
            .map(|m| Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1.normalize())
            .unwrap_or(Quat::IDENTITY)
    };
    let seg_trim_off =
        |a: Option<usize>, b: Option<usize>, t0: f32, t1: f32, ra: f32, rb: f32, scale: f32, off: [f32; 3], side: f32| -> Option<LimbCapsule> {
            let (pa, pb) = capsule_segment(palette, a, b)?;
            let off_skel = if off == [0.0; 3] {
                Vec3::ZERO
            } else {
                rot_of(a) * Vec3::new(off[0], off[1] * side, off[2])
            };
            let pa = pa + off_skel;
            let pb = pb + off_skel;
            let s = clearance * scale;
            let r_a = ra + (rb - ra) * t0;
            let r_b = ra + (rb - ra) * t1;
            Some(LimbCapsule {
                a: pa.lerp(pb, t0),
                b: pa.lerp(pb, t1),
                radius_a: r_a * s,
                radius_b: r_b * s,
                vel_a: Vec3::ZERO,
                vel_b: Vec3::ZERO,
                soft_limb: false,
            })
        };
    let seg_trim = |a: Option<usize>, b: Option<usize>, t0: f32, t1: f32, ra: f32, rb: f32, scale: f32| -> Option<LimbCapsule> {
        seg_trim_off(a, b, t0, t1, ra, rb, scale, [0.0; 3], 1.0)
    };
    let seg = |a: Option<usize>, b: Option<usize>, ra: f32, rb: f32, scale: f32| -> Option<LimbCapsule> {
        seg_trim(a, b, 0.0, 1.0, ra, rb, scale)
    };

    // Hands: use mWrist -> mHandMiddle1 if Bento exists, else project 7.0 cm along forearm direction.
    let hand = |elbow: Option<usize>, wrist: Option<usize>, tip: Option<usize>| -> Option<LimbCapsule> {
        if let Some(c) = seg(wrist, tip, 0.025, 0.020, arm_scale) {
            return Some(c);
        }
        let (pe, pw) = capsule_segment(palette, elbow, wrist)?;
        let dir = (pw - pe).normalize_or_zero();
        let s = clearance * arm_scale;
        Some(LimbCapsule {
            a: pw,
            b: pw + dir * 0.070,
            radius_a: 0.025 * s,
            radius_b: 0.020 * s,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            soft_limb: false,
        })
    };

    let distal_t1 = (1.0 - trim).max(0.28);
    let farm_t0 = (trim + 0.01).min(0.68);
    let calf_t0 = (trim + 0.01).min(0.68);
    let [uarm_off, thigh_off, calf_off] = limb_offsets;
    BodyColliders {
        upper: [
            seg_trim_off(soft_rig.left_shoulder, soft_rig.left_elbow, 0.06, distal_t1, 0.044, 0.032, arm_scale, uarm_off, 1.0),
            seg_trim_off(soft_rig.right_shoulder, soft_rig.right_elbow, 0.06, distal_t1, 0.044, 0.032, arm_scale, uarm_off, -1.0),
            seg_trim(soft_rig.left_elbow, soft_rig.left_wrist, farm_t0, 1.0, 0.032, 0.023, arm_scale),
            seg_trim(soft_rig.right_elbow, soft_rig.right_wrist, farm_t0, 1.0, 0.032, 0.023, arm_scale),
            hand(soft_rig.left_elbow, soft_rig.left_wrist, soft_rig.left_hand_tip),
            hand(soft_rig.right_elbow, soft_rig.right_wrist, soft_rig.right_hand_tip),
        ],
        thighs: [
            seg_trim_off(soft_rig.left_hip, soft_rig.left_knee, 0.22, distal_t1, 0.064, 0.048, thigh_scale, thigh_off, 1.0),
            seg_trim_off(soft_rig.right_hip, soft_rig.right_knee, 0.22, distal_t1, 0.064, 0.048, thigh_scale, thigh_off, -1.0),
        ],
        calves: [
            seg_trim_off(soft_rig.left_knee, soft_rig.left_ankle, calf_t0, 0.98, 0.046, 0.030, thigh_scale, calf_off, 1.0),
            seg_trim_off(soft_rig.right_knee, soft_rig.right_ankle, calf_t0, 0.98, 0.046, 0.030, thigh_scale, calf_off, -1.0),
        ],
        torso: seg_trim(Some(soft_rig.parents[1]), Some(soft_rig.parents[0]), 0.06, 1.0, 0.106, 0.114, 1.0),
        fingers: [
            seg(soft_rig.left_index_base, soft_rig.left_index_tip, 0.010, 0.0075, arm_scale),
            seg(soft_rig.left_hand_tip, soft_rig.left_middle_tip, 0.010, 0.0075, arm_scale),
            seg(soft_rig.right_index_base, soft_rig.right_index_tip, 0.010, 0.0075, arm_scale),
            seg(soft_rig.right_hand_tip, soft_rig.right_middle_tip, 0.010, 0.0075, arm_scale),
        ],
    }
}

pub(super) fn joint_world(palette: &[[[f32; 4]; 4]], joint: usize, root: (Vec3, Quat)) -> Option<(Vec3, Quat)> {
    let (_, r, t) = Mat4::from_cols_array_2d(palette.get(joint)?).to_scale_rotation_translation();
    Some((root.0 + root.1 * t, (root.1 * r).normalize()))
}

pub(super) fn capsule_segment(palette: &[[[f32; 4]; 4]], a: Option<usize>, b: Option<usize>) -> Option<(Vec3, Vec3)> {
    let pa = Vec3::from_slice(&palette.get(a?)?[3][..3]);
    let pb = Vec3::from_slice(&palette.get(b?)?[3][..3]);
    (pa.is_finite() && pb.is_finite() && pa.distance_squared(pb) > 1e-6).then_some((pa, pb))
}

pub(super) fn closest_point_on_segment_t(p: Vec3, a: Vec3, b: Vec3) -> (Vec3, f32) {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom <= 1e-8 {
        return (a, 0.0);
    }
    let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
    (a + ab * t, t)
}
