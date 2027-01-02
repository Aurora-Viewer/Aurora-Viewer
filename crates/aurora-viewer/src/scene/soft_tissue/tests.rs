// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::time::Duration;

    fn rigs() -> (AvatarLibrary, PhysicsRig, SoftTissueRig) {
        let lib = AvatarLibrary::load();
        let phys = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let soft = SoftTissueRig::new(&lib.rig).expect("soft tissue rig");
        (lib, phys, soft)
    }

    fn base_palette(lib: &AvatarLibrary, chest_rot: Quat) -> Vec<[[f32; 4]; 4]> {
        let rig = &lib.rig;
        let mut rot = rig.local_rot.clone();
        let chest = rig.names["mChest"];
        rot[chest] = chest_rot;
        rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect()
    }

    fn female_params() -> Params {
        let b = Behavior {
            mass: 0.25,
            gravity: 6.0,
            drag: 0.15,
            max_effect: 1.0,
            spring: 14.0,
            gain: 10.0,
            damping: 0.45,
        };
        Params::with(false, [Some(b); 6])
    }

    fn active_settings() -> SoftTissueSettings {
        SoftTissueSettings {
            scope: SoftTissueScope::AllAvatars,
            ..SoftTissueSettings::default()
        }
    }

    #[test]
    fn rest_with_full_sag_compensation_leaves_palette_unchanged() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let rest_pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);

        for k in 0..120 {
            let mut pal = rest_pal.clone();
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut pal);
            for &j in &soft.volumes {
                let a = Mat4::from_cols_array_2d(&pal[j]);
                let b = Mat4::from_cols_array_2d(&rest_pal[j]);
                assert!(a.abs_diff_eq(b, 1e-4), "joint {j} drifted at rest: {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn torso_twist_drives_opposite_bilateral_pec_motion() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        settings.rotational_inertia = 1.2;
        settings.bilateral_independence = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);

        let mut max_opposite = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let yaw = if t > 0.2 { 0.55 * ((t - 0.2) * 8.0).sin() } else { 0.0 };
            let pal = base_palette(&lib, Quat::from_rotation_z(yaw));
            state.update(&phys, &soft, &params, &settings, start + Duration::from_secs_f32(t), root, &pal);
            let d = state.zone_displacements();
            if d[0].x * d[1].x < 0.0 {
                max_opposite = max_opposite.max((d[0].x - d[1].x).abs());
            }
        }
        assert!(max_opposite > 1e-3, "expected opposite left/right twist lag, got {max_opposite}");

        settings.rotational_inertia = 0.0;
        let mut locked = SoftTissueState::new(start);
        let mut max_locked = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let yaw = if t > 0.2 { 0.55 * ((t - 0.2) * 8.0).sin() } else { 0.0 };
            let pal = base_palette(&lib, Quat::from_rotation_z(yaw));
            locked.update(&phys, &soft, &params, &settings, start + Duration::from_secs_f32(t), root, &pal);
            let d = locked.zone_displacements();
            max_locked = max_locked.max((d[0].x - d[1].x).abs());
        }
        assert!(
            max_locked < 1e-4,
            "expected near-zero bilateral twist lag when disabled: {max_locked}"
        );
    }

    #[test]
    fn bounce_preserves_volume_and_produces_pendulum_tilt() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        settings.squash_stretch = 1.0;
        settings.pendulum_tilt = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let rest_pal = base_palette(&lib, Quat::IDENTITY);
        let pec = soft.volumes[0];
        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&rest_pal[pec]));
        let rest_det = rest_lin.determinant();

        let mut max_tilt = 0.0_f32;
        let mut max_dz = 0.0_f32;
        for k in 0..120 {
            let t = k as f32 / 60.0;
            let hop = if (0.2..0.5).contains(&t) {
                0.08 * ((t - 0.2) / 0.3 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let root = (Vec3::new(0.0, 0.0, 1.5 + hop), Quat::IDENTITY);
            let mut pal = rest_pal.clone();
            state.update(&phys, &soft, &params, &settings, start + Duration::from_secs_f32(t), root, &pal);
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut pal);

            let cur_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec]));
            let cur_det = cur_lin.determinant();
            assert!(
                ((cur_det / rest_det) - 1.0).abs() < 0.02,
                "volume not preserved: rest={rest_det}, cur={cur_det}"
            );
            let axis_shift = cur_lin.x_axis.normalize().distance(rest_lin.x_axis.normalize());
            max_tilt = max_tilt.max(axis_shift);
            max_dz = max_dz.max(state.zone_displacements()[0].z.abs());
        }
        assert!(max_dz > 0.004, "expected vertical bounce: {max_dz}");
        assert!(max_tilt > 0.01, "expected pendulum tilt: {max_tilt}");
    }

    #[test]
    fn reclining_world_gravity_pulls_toward_ribcage_without_standing_sag() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.world_gravity_alignment = true;
        settings.rest_sag_compensation = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let supine_pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 0.5), Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));

        for k in 0..180 {
            state.update(
                &phys,
                &soft,
                &params,
                &settings,
                start + Duration::from_millis(k * 16),
                root,
                &supine_pal,
            );
        }
        let d = state.zone_displacements()[0];
        assert!(d.x < -0.005, "expected supine gravity along -X: {d:?}");
        assert!(d.z.abs() < 1e-3, "expected no phantom Z drift while supine: {d:?}");
    }

    #[test]
    fn arm_capsule_collision_pushes_and_deforms_pec() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");

        // Place left upper arm pressing directly against the outer (+Y) side of LEFT_PEC.
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        pal[sh][3] = [pec_pos.x, pec_pos.y + 0.055, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, pec_pos.y + 0.055, pec_pos.z - 0.12, 1.0];

        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let rest_det = rest_lin.determinant();

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let after_pos = Vec3::from_slice(&deformed[pec_j][3][..3]);
        let after_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&deformed[pec_j]));
        let after_det = after_lin.determinant();

        // Pushed inward (-Y) toward sternum
        assert!(
            after_pos.y < pec_pos.y - 0.005,
            "expected inward push: before={pec_pos:?} after={after_pos:?}"
        );
        // Compressed laterally along Y, bulged forward (+X) and vertically (+Z)
        let sx = after_lin.x_axis.length() / rest_lin.x_axis.length();
        let sy = after_lin.y_axis.length() / rest_lin.y_axis.length();
        let sz = after_lin.z_axis.length() / rest_lin.z_axis.length();
        assert!(sy < 0.94, "expected lateral compression along arm contact normal Y, got sy={sy}");
        assert!(sx > 1.03 && sz > 1.03, "expected forward/vertical bulge, got sx={sx}, sz={sz}");
        assert!(
            ((after_det / rest_det) - 1.0).abs() < 0.02,
            "volume not preserved under arm squish: {after_det} vs {rest_det}"
        );
    }

    #[test]
    fn forearm_squeeze_triggers_bilateral_cleavage_squish_without_crossing() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let l_pec = soft.volumes[0];
        let r_pec = soft.volumes[1];
        let l_el = soft.left_elbow.expect("mElbowLeft");
        let l_wr = soft.left_wrist.expect("mWristLeft");
        let r_el = soft.right_elbow.expect("mElbowRight");
        let r_wr = soft.right_wrist.expect("mWristRight");

        let pos_l = Vec3::from_slice(&pal[l_pec][3][..3]);
        let pos_r = Vec3::from_slice(&pal[r_pec][3][..3]);
        // Press both forearms inward against the outer sides of both breasts.
        pal[l_el][3] = [pos_l.x + 0.01, pos_l.y + 0.045, pos_l.z + 0.08, 1.0];
        pal[l_wr][3] = [pos_l.x + 0.01, pos_l.y + 0.045, pos_l.z - 0.08, 1.0];
        pal[r_el][3] = [pos_r.x + 0.01, pos_r.y - 0.045, pos_r.z + 0.08, 1.0];
        pal[r_wr][3] = [pos_r.x + 0.01, pos_r.y - 0.045, pos_r.z - 0.08, 1.0];

        let rest_lin_l = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[l_pec]));
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let after_l = Vec3::from_slice(&deformed[l_pec][3][..3]);
        let after_r = Vec3::from_slice(&deformed[r_pec][3][..3]);
        let after_lin_l = Mat3::from_mat4(Mat4::from_cols_array_2d(&deformed[l_pec]));
        let sy = after_lin_l.y_axis.length() / rest_lin_l.y_axis.length();
        let sz = after_lin_l.z_axis.length() / rest_lin_l.z_axis.length();

        let rest_gap = pos_l.y - pos_r.y;
        let after_gap = after_l.y - after_r.y;
        assert!(
            after_gap < rest_gap - 0.025,
            "expected arms from sides to visibly close cleavage gap: rest={rest_gap:.4} after={after_gap:.4}"
        );
        assert!(
            after_l.y > after_r.y + 0.03,
            "lobes should not cross midline: L={after_l:?} R={after_r:?}"
        );
        assert!(sy < 0.92 && sz > 1.04, "expected bilateral cleavage flatten/bulge: sy={sy} sz={sz}");
    }

    #[test]
    fn front_hand_press_compresses_inward_and_bulges_outward() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let el = soft.left_elbow.expect("mElbowLeft");
        let wr = soft.left_wrist.expect("mWristLeft");

        // Press left forearm/hand straight inward against the front (+X) of LEFT_PEC.
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        pal[el][3] = [pec_pos.x + 0.045, pec_pos.y + 0.10, pec_pos.z, 1.0];
        pal[wr][3] = [pec_pos.x + 0.045, pec_pos.y - 0.04, pec_pos.z, 1.0];

        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let rest_det = rest_lin.determinant();

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let after_pos = Vec3::from_slice(&deformed[pec_j][3][..3]);
        let after_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&deformed[pec_j]));
        let after_det = after_lin.determinant();

        let sx = after_lin.x_axis.length() / rest_lin.x_axis.length();
        let sy = after_lin.y_axis.length() / rest_lin.y_axis.length();
        let sz = after_lin.z_axis.length() / rest_lin.z_axis.length();

        assert!(
            after_pos.x < pec_pos.x - 0.005,
            "expected inward (-X) push: before={pec_pos:?} after={after_pos:?}"
        );
        assert!(sx < 0.94, "expected front-to-back compression along X, got sx={sx}");
        assert!(sy > 1.02 && sz > 1.02, "expected outward spread in Y/Z, got sy={sy} sz={sz}");
        assert!(
            ((after_det / rest_det) - 1.0).abs() < 0.02,
            "volume not preserved: {after_det} vs {rest_det}"
        );
    }

    #[test]
    fn outer_arm_contact_stays_flush_without_phantom_gap() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);

        // 1. Arm separated by 1.5 cm outside skin -> must NOT deform early.
        let arm_r_mid = 0.5 * (0.044 + 0.032);
        let lobe_r = 0.054;
        let far_y = pec_pos.y + arm_r_mid + lobe_r + 0.015;
        pal[sh][3] = [pec_pos.x, far_y, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, far_y, pec_pos.z - 0.12, 1.0];

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut out_far = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_far);
        let far_pos = Vec3::from_slice(&out_far[pec_j][3][..3]);
        assert!(
            (far_pos.y - pec_pos.y).abs() < 1e-4,
            "separated arm should not push early: before={pec_pos:?} after={far_pos:?}"
        );

        // 2. Arm pressing 2.5 cm past skin contact -> outer surface stays flush on arm skin (< 2 mm error).
        let touch_y = pec_pos.y + arm_r_mid + lobe_r - 0.025;
        pal[sh][3] = [pec_pos.x, touch_y, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, touch_y, pec_pos.z - 0.12, 1.0];

        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(16), root, &pal);
        let mut out_touch = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_touch);

        let after_pos = Vec3::from_slice(&out_touch[pec_j][3][..3]);
        let after_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&out_touch[pec_j]));
        let sy = after_lin.y_axis.length() / rest_lin.y_axis.length();
        let outer_breast_y = after_pos.y + lobe_r * sy;
        let inner_arm_y = touch_y - arm_r_mid;
        let gap = (inner_arm_y - outer_breast_y).abs();
        assert!(
            gap < 0.0025,
            "expected outer breast surface flush with arm (gap < 2.5mm), got gap={:.4}m (arm={:.4}, breast={:.4})",
            gap,
            inner_arm_y,
            outer_breast_y
        );
    }

    #[test]
    fn phase5i_unified_ribcage_and_bento_finger_anticlip_conformity() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut s = active_settings();
        s.pose_anticlip_enabled = true;
        s.pose_anticlip_strength = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pelvis_p = Vec3::from_slice(&pal[soft.parents[1]][3][..3]);
        let chest_p = Vec3::from_slice(&pal[soft.parents[0]][3][..3]);
        let wr_l = lib.rig.names["mWristLeft"];
        let el_l = lib.rig.names["mElbowLeft"];

        // 1. Place left hand beside left hip with Bento index finger stabbing inward into the hip flank.
        let hip_center = pelvis_p + Vec3::new(0.005, 0.125, 0.055);
        let f1 = soft.hand_fingers[0][1][0].expect("mHandIndex1Left");
        let f2 = soft.hand_fingers[0][1][1].expect("mHandIndex2Left");
        let f3 = soft.hand_fingers[0][1][2].expect("mHandIndex3Left");
        pal[el_l][3] = [hip_center.x, hip_center.y + 0.14, hip_center.z + 0.24, 1.0];
        pal[wr_l][3] = [hip_center.x, hip_center.y + 0.11, hip_center.z + 0.04, 1.0];
        pal[f1][3] = [hip_center.x, hip_center.y + 0.09, hip_center.z + 0.01, 1.0];
        pal[f2][3] = [hip_center.x, hip_center.y + 0.055, hip_center.z, 1.0];
        pal[f3][3] = [hip_center.x, hip_center.y + 0.025, hip_center.z - 0.01, 1.0];
        let seg_len_before = Vec3::from_slice(&pal[f1][3][..3]).distance(Vec3::from_slice(&pal[f2][3][..3]));

        // 2. Drive right forearm straight into the under-breast ribcage.
        let el_r = lib.rig.names["mElbowRight"];
        let wr_r = lib.rig.names["mWristRight"];
        let rib_pt = pelvis_p.lerp(chest_p, 0.70);
        pal[el_r][3] = [rib_pt.x + 0.08, rib_pt.y - 0.18, rib_pt.z, 1.0];
        pal[wr_r][3] = [rib_pt.x + 0.04, rib_pt.y - 0.01, rib_pt.z, 1.0];

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        let mut out = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut out);

        let f3_before = Vec3::from_slice(&pal[f3][3][..3]);
        let f3_after = Vec3::from_slice(&out[f3][3][..3]);
        assert!(
            f3_after.y > f3_before.y + 0.015,
            "hip-penetrating Bento fingertip must conform outward onto hip contour ({:.4} -> {:.4})",
            f3_before.y,
            f3_after.y
        );
        let seg_len_after = Vec3::from_slice(&out[f1][3][..3]).distance(Vec3::from_slice(&out[f2][3][..3]));
        assert!(
            (seg_len_after - seg_len_before).abs() < 1e-4,
            "Bento finger conformity must preserve exact phalanx length"
        );
        let wr_r_before = Vec3::from_slice(&pal[wr_r][3][..3]).distance(rib_pt);
        let wr_r_after = Vec3::from_slice(&out[wr_r][3][..3]).distance(rib_pt);
        assert!(
            wr_r_after > wr_r_before + 0.015,
            "forearm crossing into under-breast ribcage must yield outward ({:.4} -> {:.4})",
            wr_r_before,
            wr_r_after
        );
    }

    #[test]
    fn gender_profiles_respect_male_and_female_rules() {
        let (lib, phys, soft) = rigs();
        let male_params = Params::with(
            true,
            [
                None,
                None,
                None,
                Some(Behavior {
                    mass: 0.3,
                    gravity: 0.0,
                    drag: 0.15,
                    max_effect: 1.0,
                    spring: 16.0,
                    gain: 10.0,
                    damping: 0.5,
                }),
                None,
                Some(Behavior {
                    mass: 0.3,
                    gravity: 0.0,
                    drag: 0.15,
                    max_effect: 1.0,
                    spring: 16.0,
                    gain: 10.0,
                    damping: 0.5,
                }),
            ],
        );

        let mut settings = active_settings();
        settings.male_pec_inertia = 0.0;
        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state_no_pec = SoftTissueState::new(start);

        let mut max_pec_off = 0.0_f32;
        let mut max_belly = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let hop = if (0.2..0.5).contains(&t) {
                0.08 * ((t - 0.2) / 0.3 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let root = (Vec3::new(0.0, 0.0, 1.5 + hop), Quat::IDENTITY);
            state_no_pec.update(
                &phys,
                &soft,
                &male_params,
                &settings,
                start + Duration::from_secs_f32(t),
                root,
                &pal,
            );
            let d = state_no_pec.zone_displacements();
            max_pec_off = max_pec_off.max(d[0].length());
            max_belly = max_belly.max(d[3].length());
        }
        assert!(
            max_pec_off < 1e-6,
            "male chest should stay still when male_pec_inertia=0: {max_pec_off}"
        );
        assert!(max_belly > 1e-3, "male belly should still animate: {max_belly}");

        settings.male_pec_inertia = 0.5;
        let mut state_pec = SoftTissueState::new(start);
        let mut max_pec_on = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let hop = if (0.2..0.5).contains(&t) {
                0.08 * ((t - 0.2) / 0.3 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let root = (Vec3::new(0.0, 0.0, 1.5 + hop), Quat::IDENTITY);
            state_pec.update(
                &phys,
                &soft,
                &male_params,
                &settings,
                start + Duration::from_secs_f32(t),
                root,
                &pal,
            );
            max_pec_on = max_pec_on.max(state_pec.zone_displacements()[0].length());
        }
        assert!(
            max_pec_on > 1e-4 && max_pec_on < 0.015,
            "expected subtle male pec inertia: {max_pec_on}"
        );
    }

    #[test]
    fn teleport_and_ao_snap_guard_prevent_blowups() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);

        for k in 0..30 {
            state.update(
                &phys,
                &soft,
                &params,
                &settings,
                start + Duration::from_millis(k * 16),
                (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
                &pal,
            );
        }
        state.update(
            &phys,
            &soft,
            &params,
            &settings,
            start + Duration::from_millis(496),
            (Vec3::new(0.0, 0.0, 121.5), Quat::IDENTITY),
            &pal,
        );
        state.update(
            &phys,
            &soft,
            &params,
            &settings,
            start + Duration::from_millis(512),
            (Vec3::new(0.9, 0.0, 121.5), Quat::IDENTITY),
            &pal,
        );
        for d in state.zone_displacements() {
            assert!(d.is_finite() && d.length() < 1e-3, "unexpected snap kick: {d:?}");
        }
    }

    #[test]
    fn other_avatar_hand_and_world_surface_deform_tissue_flush() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.other_avatar_collisions = true;
        settings.world_collisions = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let rest_det = rest_lin.determinant();

        let root = (Vec3::new(10.0, 10.0, 1.5), Quat::IDENTITY);
        let owner = uuid::Uuid::from_u128(1);
        let partner = uuid::Uuid::from_u128(2);
        let pec_world = root.0 + pec_pos;

        // 1. Partner's hand capsule presses straight inward (+X) against LEFT_PEC.
        let partner_hand = LimbCapsule {
            a: pec_world + Vec3::new(0.055, -0.03, 0.0),
            b: pec_world + Vec3::new(0.055, 0.04, 0.0),
            radius_a: 0.024,
            radius_b: 0.020,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            soft_limb: false,
        };
        let world_avatars = vec![(partner, root.0 + Vec3::new(0.4, 0.0, 0.0), vec![partner_hand])];

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        state.collect_external_colliders(&soft, &settings, root, owner, &world_avatars, |_, _, _, _| None, &pal);
        let mut after_partner = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut after_partner);

        let pos_p = Vec3::from_slice(&after_partner[pec_j][3][..3]);
        let lin_p = Mat3::from_mat4(Mat4::from_cols_array_2d(&after_partner[pec_j]));
        let sx_p = lin_p.x_axis.length() / rest_lin.x_axis.length();
        assert!(
            pos_p.x < pec_pos.x - 0.005,
            "partner hand should press chest inward: {pos_p:?} vs {pec_pos:?}"
        );
        assert!(sx_p < 0.94, "partner hand should flatten along X: sx={sx_p}");
        assert!(((lin_p.determinant() / rest_det) - 1.0).abs() < 0.02, "volume not preserved");

        // 2. Rigid wall directly in front of LEFT_PEC (3 cm in front of center) flattens tissue flush.
        let wall_x_world = pec_world.x + 0.030;
        let mut wall_state = SoftTissueState::new(start);
        wall_state.update(&phys, &soft, &params, &settings, start, root, &pal);
        wall_state.collect_external_colliders(
            &soft,
            &settings,
            root,
            owner,
            &[],
            |origin, dir, _, _| {
                (dir.x > 0.7 && (origin.y - pec_world.y).abs() < 0.03).then_some((
                    Vec3::new(wall_x_world, origin.y, origin.z),
                    -Vec3::X,
                    Vec3::ZERO,
                ))
            },
            &pal,
        );
        let mut after_wall = pal.clone();
        wall_state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut after_wall);

        let pos_w = Vec3::from_slice(&after_wall[pec_j][3][..3]);
        let lin_w = Mat3::from_mat4(Mat4::from_cols_array_2d(&after_wall[pec_j]));
        let sx_w = lin_w.x_axis.length() / rest_lin.x_axis.length();
        let front_surface = pos_w.x + 0.054 * sx_w;
        assert!(sx_w < 0.92, "wall should flatten front-to-back: sx={sx_w}");
        assert!(
            (front_surface - (pec_pos.x + 0.030)).abs() < 0.004,
            "front surface should sit flush against wall: surface={front_surface:.4} wall={:.4}",
            pec_pos.x + 0.030
        );
    }

    #[test]
    fn stage_2c_wearable_headroom_knee_and_bilateral_chest_detuning() {
        use super::solver::{build_materials, ease_wearable};
    
        // 1. Standard [0..1] wearable inputs pass through 1:1; extreme legacy 3.0 eases to 1.40.
        assert_eq!(ease_wearable(0.0, 1.0, 0.5), 0.0);
        assert_eq!(ease_wearable(0.65, 1.0, 0.5), 0.65);
        assert_eq!(ease_wearable(1.0, 1.0, 0.5), 1.0);
        assert!((ease_wearable(3.0, 1.0, 0.5) - 1.40).abs() < 1e-6);
    
        // 2. Left and right chest frequencies have subtle ~2.5% natural detuning while keeping equal max_amp.
        let (_, phys, soft) = rigs();
        let params = female_params();
        let settings = active_settings();
        let mats = build_materials(&phys, &soft, &params, &settings, 0.0);
        assert_ne!(mats[0].omega2.z, mats[1].omega2.z);
        let freq_ratio = (mats[1].omega2.z / mats[0].omega2.z).sqrt();
        assert!((freq_ratio - (1.0125 / 0.9875)).abs() < 1e-4, "got ratio={freq_ratio}");
        assert!((mats[0].max_amp - mats[1].max_amp).length() < 1e-6);
    }
    #[test]
    fn stage_2a_friends_scope_and_per_avatar_overrides_stay_cohesive_and_honor_worn_layers() {
        let mut s = SoftTissueSettings::default();
        s.max_distance = 25.0;
        s.max_avatars = 4;
    
        // 1. FriendsOnly scope enhances self + nearby friends, leaving non-friends on Legacy.
        s.scope = SoftTissueScope::FriendsOnly;
        assert_eq!(
            s.resolve_avatar(true, true, false, 0, false, true, 0.0, 0),
            ResolvedAvatarPhysics::Enhanced
        );
        assert_eq!(
            s.resolve_avatar(true, false, true, 0, false, true, 10.0, 0),
            ResolvedAvatarPhysics::Enhanced
        );
        assert_eq!(
            s.resolve_avatar(true, false, false, 0, false, true, 10.0, 0),
            ResolvedAvatarPhysics::Legacy
        );
    
        // 2. Right-click AlwaysEnhanced (1) works even when global scope is Off or SelfOnly,
        //    and preserves whichever Enhanced Tier (EnhancedBone vs ModalRom) the user selected.
        s.scope = SoftTissueScope::Off;
        for tier in [SoftTissueTier::EnhancedBone, SoftTissueTier::ModalRom] {
            s.tier = tier;
            assert_eq!(
                s.resolve_avatar(true, false, false, 1, false, true, 40.0, 99),
                ResolvedAvatarPhysics::Enhanced
            );
            assert_eq!(s.tier, tier);
        }
    
        // 3. Right-click AlwaysLegacy (2) and Off (3) override AllAvatars scope.
        s.scope = SoftTissueScope::AllAvatars;
        assert_eq!(
            s.resolve_avatar(true, false, true, 2, false, true, 5.0, 0),
            ResolvedAvatarPhysics::Legacy
        );
        assert_eq!(
            s.resolve_avatar(true, false, true, 3, false, true, 5.0, 0),
            ResolvedAvatarPhysics::Off
        );
    
        // 4. Strictly honor worn SL physics layers: fallback_unworn NEVER leaks to other avatars,
        //    even if they are Friends or marked AlwaysEnhanced.
        s.fallback_unworn = true;
        assert!(s.allows_fallback(true));
        assert!(!s.allows_fallback(false));
    }
    #[test]
    fn stage_1b3_channel1_extra_packs_up_to_16_capsules_and_8_planes() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.other_avatar_collisions = true;
        settings.world_collisions = true;
        settings.gpu_indentation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let t0 = Instant::now();
        let mut state = SoftTissueState::new(t0);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, t0, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let pec_c = state.zone_centers_skel[0];
        let pec_r = state.zone_radii_skel[0];
        for c in &mut state.colliders.upper {
            *c = None;
        }
        for c in &mut state.colliders.fingers {
            *c = None;
        }
        for c in &mut state.colliders.thighs {
            *c = None;
        }
        for c in &mut state.colliders.calves {
            *c = None;
        }
        state.colliders.torso = None;
        state.extra_valid_mask = 0;
        state.face_valid_mask = 0;

        for i in 0..12 {
            let gap = match i {
                0..=9 => -0.005 + (i as f32) * 0.003,
                10 => 0.070,
                _ => 0.082,
            };
            let cx = pec_c.x + pec_r + 0.025 + gap;
            state.external_capsules.push(LimbCapsule {
                a: Vec3::new(cx, pec_c.y, pec_c.z),
                b: Vec3::new(cx, pec_c.y + 0.04, pec_c.z),
                radius_a: 0.025,
                radius_b: 0.025,
                vel_a: Vec3::ZERO,
                vel_b: Vec3::ZERO,
                soft_limb: i % 2 == 1,
            });
        }
        let normals = [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::new(0.7071, 0.7071, 0.0).normalize(),
        ];
        for (idx, n) in normals.into_iter().enumerate() {
            let z = idx % 4;
            let zc = state.zone_centers_skel[z];
            let zr = state.zone_radii_skel[z];
            state.world_planes.push(ContactPlane {
                point: zc - n * (zr * 0.85),
                normal: n,
                velocity: Vec3::ZERO,
                zone: z as u8,
            });
        }

        let (_, extra) = state.gpu_blocks(&phys, &soft, &params, &settings);
        let ext = extra.expect("Channel-1 extra block must be present");
        let cap_n = ext[0][0][0].round() as usize;
        let pln_n = ext[0][0][1].round() as usize;
        let soft_mask = ext[0][0][3].round() as u32;
        assert!(cap_n > 8 && cap_n <= 16, "Channel 1 must exceed old 8-capsule cap: got {cap_n}");
        assert_eq!(pln_n, 6, "Channel 1 must pack all 6 distinct planes beyond old 4-plane cap");
        assert!(soft_mask != 0, "soft_pair_mask must flag soft-limb capsules");
        assert_eq!(ext[1][0][0], 1.0, "closest contacting capsule must have full 1.0 fade weight");
        let last_fade = ext[1][(cap_n - 1) / 4][(cap_n - 1) % 4];
        assert!(
            last_fade > 0.0 && last_fade < 1.0,
            "outer-fringe capsule (~7.5 cm gap) should have smooth partial fade weight, got {last_fade}"
        );
    }

    #[test]
    fn gpu_block_packs_modal_rom_and_closest_colliders() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.gpu_indentation = 1.0;
        settings.modal_strength = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        pal[sh][3] = [pec_pos.x, pec_pos.y + 0.06, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, pec_pos.y + 0.06, pec_pos.z - 0.12, 1.0];

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        state.collect_external_colliders(
            &soft,
            &settings,
            root,
            uuid::Uuid::from_u128(1),
            &[],
            |origin, dir, _, _| (dir.x > 0.7).then_some((origin + Vec3::X * 0.03, -Vec3::X, Vec3::ZERO)),
            &pal,
        );
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(block[0][3][3], aurora_render::AVATAR_SNOW_MARK);
        assert_eq!(block[0][0][0] as usize, soft.volumes[0]);
        assert!(block[0][1][0] >= 1.0, "expected at least one packed arm capsule");
        assert!(block[0][1][1] >= 1.0, "expected at least one packed world plane");
        assert!(block[1][0][3] > 0.03, "expected positive zone radius");

        // EnhancedBone tier leaves header unmarked so shaders skip in 1 branch.
        settings.tier = SoftTissueTier::EnhancedBone;
        let off_block = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(off_block[0][3][3], 0.0);
    }

    #[test]
    fn anisotropic_backing_pushes_free_side_more_and_squishes_backed_front_more() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");

        let arm_r_mid = 0.5 * (0.044 + 0.032);
        let lobe_r = 0.054;
        let pen = 0.028;
        let offset = arm_r_mid + lobe_r - pen;
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        // 1. Free-side press (+Y -> pushes inward -Y toward cleavage)
        let mut pal_side = pal.clone();
        pal_side[sh][3] = [pec_pos.x, pec_pos.y + offset, pec_pos.z + 0.12, 1.0];
        pal_side[el][3] = [pec_pos.x, pec_pos.y + offset, pec_pos.z - 0.12, 1.0];
        let mut st_side = SoftTissueState::new(start);
        st_side.update(&phys, &soft, &params, &settings, start, root, &pal_side);
        let mut out_side = pal_side.clone();
        st_side.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_side);
        let side_push = (pec_pos.y - Vec3::from_slice(&out_side[pec_j][3][..3]).y).abs();
        let side_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&out_side[pec_j]));
        let side_squish = 1.0 - (side_lin.y_axis.length() / rest_lin.y_axis.length());

        // 2. Backed front press (+X -> pushes backward -X into ribcage) with identical penetration
        let mut pal_front = pal.clone();
        pal_front[sh][3] = [pec_pos.x + offset, pec_pos.y, pec_pos.z + 0.12, 1.0];
        pal_front[el][3] = [pec_pos.x + offset, pec_pos.y, pec_pos.z - 0.12, 1.0];
        let mut st_front = SoftTissueState::new(start);
        st_front.update(&phys, &soft, &params, &settings, start, root, &pal_front);
        let mut out_front = pal_front.clone();
        st_front.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_front);
        let front_push = (pec_pos.x - Vec3::from_slice(&out_front[pec_j][3][..3]).x).abs();
        let front_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&out_front[pec_j]));
        let front_squish = 1.0 - (front_lin.x_axis.length() / rest_lin.x_axis.length());

        assert!(
            side_push > front_push + 0.004,
            "free side should push more easily than backed front: side_push={side_push:.4} front_push={front_push:.4}"
        );
        assert!(
            front_squish > side_squish + 0.06,
            "backed front should squish more than free side: front_squish={front_squish:.4} side_squish={side_squish:.4}"
        );
    }

    #[test]
    fn fast_slap_and_mouse_tap_fire_impulse_and_traveling_wave() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.other_avatar_collisions = true;
        settings.impacts_enabled = true;
        settings.mouse_tap_enabled = true;
        settings.rest_sag_compensation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        let root = (Vec3::new(5.0, 5.0, 1.5), Quat::IDENTITY);
        let pec_world = root.0 + pec_pos;
        let start = Instant::now();

        // 1. Partner hand slapping inward (-X) at 2.4 m/s launches impulse + Tier 2 wave.
        let slapping_hand = LimbCapsule {
            a: pec_world + Vec3::new(0.055, -0.03, 0.0),
            b: pec_world + Vec3::new(0.055, 0.04, 0.0),
            radius_a: 0.024,
            radius_b: 0.020,
            vel_a: Vec3::new(-2.4, 0.0, 0.0),
            vel_b: Vec3::new(-2.4, 0.0, 0.0),
            soft_limb: false,
        };
        let avatars = vec![(uuid::Uuid::from_u128(2), root.0 + Vec3::new(0.4, 0.0, 0.0), vec![slapping_hand])];
        let mut state = SoftTissueState::new(start);
        // Settle past the 0.25s startup/teleport anti-phantom-slap guard (20 frames @ 16 ms).
        for k in 0..20 {
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
            let mut tmp = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut tmp);
        }
        state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(320), root, &pal);
        state.collect_external_colliders(&soft, &settings, root, uuid::Uuid::from_u128(1), &avatars, |_, _, _, _| None, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        assert!(
            state.zones[0].vel.x < -0.35,
            "slap should impart inward velocity: {:?}",
            state.zones[0].vel
        );
        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let wave_amp = Vec3::from_slice(&block[8][1][..3]).length();
        assert!(
            wave_amp > 0.003,
            "slap should pack active surface ripple into slot +8: amp={wave_amp}"
        );

        // 2. Pass-through mouse tap ray straight onto front of LEFT_PEC hits, kicks, and ripples.
        let mut tap_state = SoftTissueState::new(start);
        tap_state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut d2 = pal.clone();
        tap_state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut d2);
        let ray = (pec_world + Vec3::new(1.0, 0.0, 0.0), -Vec3::X);
        let depth = Some(pec_world + Vec3::new(0.05, 0.0, 0.0));
        let hit = tap_state.hit_test_tap(root, ray, depth).expect("tap should hit LEFT_PEC");
        assert_eq!(hit.1, 0);
        tap_state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);
        assert!(
            tap_state.zones[0].vel.x < -0.25,
            "mouse tap should kick velocity: {:?}",
            tap_state.zones[0].vel
        );
        let tap_block = tap_state.gpu_block(&phys, &soft, &params, &settings);
        assert!(
            Vec3::from_slice(&tap_block[8][1][..3]).length() > 0.003,
            "mouse tap should spawn surface wave"
        );
    }

    #[test]
    fn poser_opt_in_defaults_off_and_locked_zones_yield_to_manual_edits() {
        assert!(
            !SoftTissueSettings::default().active_in_poser,
            "Poser physics must be opt-in and off by default"
        );

        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.rest_sag_compensation = 0.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..10 {
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }

        // Lock LEFT_PEC (bit 0) as manually edited in the Poser; RIGHT_PEC (bit 1) stays simulated.
        state.set_locked_zones(1u32 << 0);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        assert_eq!(
            deformed[soft.volumes[0]], pal[soft.volumes[0]],
            "locked LEFT_PEC must stay untouched"
        );
        assert_ne!(
            deformed[soft.volumes[1]], pal[soft.volumes[1]],
            "unlocked RIGHT_PEC should still simulate"
        );
        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let mask = block[0][2][3].round() as u32;
        assert_eq!(mask & 1, 0, "locked LEFT_PEC must be excluded from Tier 2 GPU mask");
        assert_ne!(mask & 2, 0, "unlocked RIGHT_PEC should remain in Tier 2 GPU mask");

        state.clear_gpu_output();
        let cleared = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(cleared[0][2][3].round() as u32, 0, "clearing GPU output zeroes valid_mask");
    }

    #[test]
    fn bilateral_glutes_stride_moves_cheeks_independently_and_packs_gpu_block() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.bilateral_independence = 1.0;

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);

        let mut rots = lib.rig.local_rot.clone();
        let l_hip = soft.left_hip.expect("mHipLeft");
        let r_hip = soft.right_hip.expect("mHipRight");

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        for k in 0..16 {
            let phase = k as f32 * 0.22;
            rots[l_hip] = (lib.rig.local_rot[l_hip] * Quat::from_rotation_y(-0.55 * phase.sin())).normalize();
            rots[r_hip] = (lib.rig.local_rot[r_hip] * Quat::from_rotation_y(0.55 * phase.sin())).normalize();
            pal = lib
                .rig
                .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }

        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let diff_vec = state.glute_disp_locals[0] - state.glute_disp_locals[1];
        assert!(
            diff_vec.length() > 1e-3,
            "opposite hip stride must move left & right cheeks independently (diff={diff_vec:?})"
        );
        let block = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(block[9][2][3], 1.0, "Matrix +9 must flag bilateral glute block active");
        assert!(
            Vec3::from_slice(&block[9][2][..3]).length() > 5e-4,
            "Matrix +9 must pack non-zero left/right cheek differential"
        );
        assert!(
            block[9][1][3] >= 0.020,
            "Matrix +9 must pack smooth clothing-safe midline half-width"
        );
    }

    #[test]
    fn bilateral_glute_mouse_tap_kicks_target_cheek_and_skips_tail_root() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // 1. Tap right cheek (-Y) from behind (+X ray): hits RightButt (4) and kicks right cheek more than left.
        let r_cheek_w = root.0 + root.1 * state.glute_centers_skel[1];
        let hit_r_w = r_cheek_w + Vec3::new(-0.07, 0.0, 0.0);
        let ray_r = (hit_r_w + Vec3::new(-0.8, 0.0, 0.0), Vec3::X);
        let hit = state.hit_test_tap(root, ray_r, Some(hit_r_w)).expect("tap on right cheek must hit");
        assert_eq!(hit.1, 4, "right cheek tap must report RightButt (zone_idx = 4)");
        state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);
        assert!(
            state.glutes[1].vel.length() > state.glutes[0].vel.length() * 3.0,
            "right cheek tap must kick right cheek much harder than left"
        );

        // 2. Click directly on Bento tail-root socket above upper sacrum midline: must NOT hijack as a glute tap.
        let mid_skel = 0.5 * (state.glute_centers_skel[0] + state.glute_centers_skel[1]);
        let tail_root_w = root.0 + root.1 * (mid_skel + Vec3::new(-0.06, 0.0, 0.095));
        let ray_tail = (tail_root_w + Vec3::new(-0.8, 0.0, 0.0), Vec3::X);
        let tail_hit = state.hit_test_tap(root, ray_tail, Some(tail_root_w));
        assert!(
            tail_hit.is_none_or(|(_, z, ..)| z != 2 && z != 4),
            "clicking Bento tail root above sacrum must not trigger a glute tap"
        );
    }

    #[test]
    fn high_intensity_and_butt_strength_scale_glute_response_strongly() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let l_hip = soft.left_hip.expect("mHipLeft");
        let r_hip = soft.right_hip.expect("mHipRight");

        let measure_peak = |intensity: f32, butt_strength: f32| -> f32 {
            let mut settings = active_settings();
            settings.tier = SoftTissueTier::ModalRom;
            settings.intensity = intensity;
            settings.butt.strength = butt_strength;
            settings.bilateral_independence = 1.0;

            let start = Instant::now();
            let mut state = SoftTissueState::new(start);
            let mut rots = lib.rig.local_rot.clone();
            let mut peak = 0.0_f32;
            for k in 0..20 {
                let phase = k as f32 * 0.25;
                rots[l_hip] = (lib.rig.local_rot[l_hip] * Quat::from_rotation_y(-0.55 * phase.sin())).normalize();
                rots[r_hip] = (lib.rig.local_rot[r_hip] * Quat::from_rotation_y(0.55 * phase.sin())).normalize();
                let mut pal: Vec<[[f32; 4]; 4]> = lib
                    .rig
                    .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
                    .into_iter()
                    .map(|m| m.to_cols_array_2d())
                    .collect();
                let t_k = start + Duration::from_millis(k * 16);
                state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
                state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut pal);
                peak = peak
                    .max(state.glute_disp_locals[0].length())
                    .max(state.glute_disp_locals[1].length());
            }
            peak
        };

        let normal_peak = measure_peak(1.0, 1.0);
        let max_peak = measure_peak(3.0, 4.0);
        assert!(
            normal_peak > 0.004,
            "normal 1.0 glute stride should be clearly active ({normal_peak:.4} m)"
        );
        assert!(
            max_peak > normal_peak * 2.5 && max_peak.is_finite(),
            "max intensity + butt strength must scale glute travel strongly (normal={normal_peak:.4} m, max={max_peak:.4} m)"
        );
    }

    #[test]
    fn full_body_extra_zones_simulate_and_pack_gpu_block() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let mut rots = lib.rig.local_rot.clone();
        let l_hip = soft.left_hip.expect("mHipLeft");
        let l_sh = soft.left_shoulder.expect("mShoulderLeft");
        let l_kn = soft.left_knee.expect("mKneeLeft");

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        for k in 0..14 {
            let p = k as f32 * 0.25;
            rots[l_hip] = (lib.rig.local_rot[l_hip] * Quat::from_rotation_y(-0.5 * p.sin())).normalize();
            rots[l_sh] = (lib.rig.local_rot[l_sh] * Quat::from_rotation_x(0.45 * p.sin())).normalize();
            rots[l_kn] = (lib.rig.local_rot[l_kn] * Quat::from_rotation_y(0.4 * p.sin().abs())).normalize();
            pal = lib
                .rig
                .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let extra_mask = block[10][3][3].round() as u32;
        assert_eq!(extra_mask, 0xFF, "all 8 full-body extra zones should be active in Matrix +10");
        assert!(
            Vec3::from_slice(&block[11][2][..3]).length() > 5e-4,
            "left thigh should displace on stride"
        );
        assert!(
            Vec3::from_slice(&block[15][2][..3]).length() > 2e-4,
            "left upper arm should displace on swing"
        );
        assert!(
            Vec3::from_slice(&block[17][2][..3]).length() > 2e-4,
            "left calf should displace on stride"
        );
    }

    #[test]
    fn full_body_universal_tap_hits_thigh_arm_and_calf() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // Tap left thigh (zone_id 5), left upper arm (9), and left calf (11)
        for (ez, expected_id) in [(0usize, 5usize), (4, 9), (6, 11)] {
            let eg = state.extra_gpu[ez];
            let mid_skel = eg.pa_skel.lerp(eg.pb_skel, 0.45);
            let surf_w = root.0 + root.1 * (mid_skel + Vec3::new(0.0, 0.05, 0.0));
            let ray = (surf_w + Vec3::new(0.0, 0.8, 0.0), Vec3::NEG_Y);
            let hit = state
                .hit_test_tap(root, ray, Some(surf_w))
                .unwrap_or_else(|| panic!("expected tap hit on extra zone {ez}"));
            assert_eq!(hit.1, expected_id);
            state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);
            assert!(
                state.extras[ez].vel.length() > 0.18,
                "extra zone {ez} must receive tap velocity kick"
            );
        }
    }

    #[test]
    fn full_body_coplanar_seat_planes_merge_across_butt_and_thighs() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.world_collisions = true;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // Inject coplanar horizontal seat plane touching Butt (2), L Thigh (4), and R Thigh (5).
        let butt_c = state.glute_centers_skel[0];
        let seat_z = butt_c.z - 0.04;
        state.world_planes.clear();
        state.world_planes.push(ContactPlane {
            point: Vec3::new(butt_c.x, 0.0, seat_z),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 2,
        });
        for ez in 0..2 {
            let eg = state.extra_gpu[ez];
            let tc = eg.pa_skel.lerp(eg.pb_skel, 0.45);
            state.world_planes.push(ContactPlane {
                point: Vec3::new(tc.x, tc.y, tc.z - 0.04),
                normal: Vec3::Z,
                velocity: Vec3::ZERO,
                zone: (4 + ez) as u8,
            });
        }
        // Align Z heights to simulate a flat bench under glutes & thighs.
        let flat_z = state.world_planes[0].point.z;
        for p in &mut state.world_planes {
            p.point.z = flat_z;
        }
        // Place thigh centers near the flat bench height so both qualify.
        state.extra_gpu[0].pa_skel.z = flat_z + 0.03;
        state.extra_gpu[0].pb_skel.z = flat_z + 0.03;
        state.extra_gpu[1].pa_skel.z = flat_z + 0.03;
        state.extra_gpu[1].pb_skel.z = flat_z + 0.03;

        let (block, extra) = state.gpu_blocks(&phys, &soft, &params, &settings);
        let ext = extra.expect("Channel-1 extra block must be present when seat plane is active");
        let plane_count = block[0][1][1].round() as u32;
        let zmask = ext[10][1][3].round() as u32;
        assert_eq!(plane_count, 1, "coplanar seat hits should merge into 1 GPU plane");
        assert_eq!(ext[0][0][1].round() as u32, 1);
        assert_eq!(zmask & ((1 << 2) | (1 << 4) | (1 << 5)), (1 << 2) | (1 << 4) | (1 << 5));
    }

    #[test]
    fn bone_core_thigh_tap_fires_ripple_and_biases_inner_posterior_flesh() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // Left thigh bias must point medial (-Y) & posterior (-X), not outer lateral (+Y IT band).
        let l_bias = state.extra_gpu[0].bias_dir_skel;
        assert!(
            l_bias.x < -0.3 && l_bias.y < -0.2,
            "left thigh softest flesh must bias inner-posterior (got {l_bias:?})"
        );
        // Right thigh bias must mirror to medial (+Y) & posterior (-X).
        let r_bias = state.extra_gpu[1].bias_dir_skel;
        assert!(
            r_bias.x < -0.3 && r_bias.y > 0.2,
            "right thigh softest flesh must bias inner-posterior (got {r_bias:?})"
        );

        // Tapping front of left thigh spawns a crisp surface ripple while keeping transverse limb shift restrained.
        let eg = state.extra_gpu[0];
        let mid_skel = eg.pa_skel.lerp(eg.pb_skel, 0.45);
        let front_w = root.0 + root.1 * (mid_skel + Vec3::new(0.07, 0.0, 0.0));
        let ray = (front_w + Vec3::new(0.8, 0.0, 0.0), Vec3::NEG_X);
        let hit = state.hit_test_tap(root, ray, Some(front_w)).expect("front thigh tap must hit");
        assert_eq!(hit.1, 5);
        state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);

        assert!(
            state.waves[0].active && state.waves[0].initial_amp >= 0.014,
            "thigh tap must launch a visible surface ripple"
        );
        assert!(
            state.extras[0].vel.length() > 0.30 && state.extras[0].vel.length() < 0.65,
            "thigh tap must give subtle damped flesh shiver, not rigid sideways shift (vel={:?})",
            state.extras[0].vel
        );
    }

    #[test]
    fn anatomical_compression_packs_four_planes_arms_only_torso_and_bone_floor() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.world_collisions = true;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        // Bring left upper arm close to torso ribcage so own-torso collider activates for arms.
        let chest_p = Vec3::from_slice(&pal[soft.parents[0]][3][..3]);
        let pelvis_p = Vec3::from_slice(&pal[soft.parents[1]][3][..3]);
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");
        pal[sh][3] = [chest_p.x, chest_p.y + 0.14, chest_p.z, 1.0];
        pal[el][3] = [pelvis_p.x, pelvis_p.y + 0.13, pelvis_p.z + 0.08, 1.0];

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }

        // Inject 4 non-coplanar world/ground contact planes across Butt, Thigh, Flank, and Calf.
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
        state.world_planes.clear();
        let butt_c = state.glute_centers_skel[0];
        let thigh_c = state.extra_gpu[0].pa_skel.lerp(state.extra_gpu[0].pb_skel, 0.45);
        let flank_c = state.extra_gpu[2].pa_skel;
        let calf_c = state.extra_gpu[6].pa_skel.lerp(state.extra_gpu[6].pb_skel, 0.45);
        state.world_planes.push(ContactPlane {
            point: butt_c - Vec3::Z * 0.03,
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 2,
        });
        state.world_planes.push(ContactPlane {
            point: thigh_c - Vec3::X * 0.03,
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            zone: 4,
        });
        state.world_planes.push(ContactPlane {
            point: flank_c + Vec3::Y * 0.03,
            normal: Vec3::NEG_Y,
            velocity: Vec3::ZERO,
            zone: 6,
        });
        state.world_planes.push(ContactPlane {
            point: calf_c + Vec3::X * 0.03,
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            zone: 10,
        });

        // Re-apply with deep ground plane on thigh to confirm bone-floor saturation feeds squish.
        let mut deformed2 = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed2);
        assert!(
            state.extra_gpu[0].squish > 0.35,
            "deep plane press on thigh must drive strong flank squish"
        );

        let (block, extra) = state.gpu_blocks(&phys, &soft, &params, &settings);
        let ext = extra.expect("Channel-1 extra block must be emitted for active contacts");
        let plane_count = block[0][1][1].round() as u32;
        assert_eq!(
            plane_count, 4,
            "all 4 distinct world/ground planes must pack into Channel-1 matrices +10..+11"
        );
        assert!(
            ext[11][1][3] > 0.0 && ext[11][3][3] > 0.0,
            "Channel-1 matrix +11 must store planes 2 and 3"
        );

        let cap_count = ext[0][0][0].round() as usize;
        let torso_mask = ext[0][0][2].round() as u32;
        assert!(
            torso_mask != 0,
            "own-torso collider near upper arm must set torso_only_mask in Channel-1 header"
        );
        for k in 0..cap_count {
            let m = ext[2 + k / 2];
            let c0 = (k % 2) * 2;
            assert!(m[c0][3] > 0.0 && m[c0 + 1][3] > 0.0, "Channel-1 capsule radii must be positive unquantized floats");
        }
        assert_eq!(block[3], [[0.0; 4]; 4], "Channel-0 matrix +3 should be freed");
        assert_eq!(block[19], [[0.0; 4]; 4], "Channel-0 matrix +19 should be freed");
    }

    #[test]
    fn rest_and_slow_creep_stay_calm_without_belly_or_limb_vibration() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let mut t = start;

        // 1. Standing at rest with realistic sub-millimeter idle / network jitter & uneven frame dt:
        //    Belly must have zero standing thigh overlap and zero vibration across all zones.
        let mut prev_belly = Vec3::ZERO;
        let mut max_belly_step = 0.0_f32;
        let mut max_belly_contact = 0.0_f32;
        for k in 0..45u64 {
            let dt_ms = if k % 2 == 0 { 12 } else { 20 };
            t += Duration::from_millis(dt_ms);
            let jitter = if k % 2 == 0 { 0.00035 } else { -0.00035 };
            let root = (Vec3::new(0.0, jitter, 1.5 + jitter), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut deformed = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
            let belly = state.zone_displacements()[3];
            if k > 4 {
                max_belly_step = max_belly_step.max(belly.distance(prev_belly));
                max_belly_contact = max_belly_contact.max(state.zones[3].contact_disp.length());
            }
            prev_belly = belly;
        }
        assert!(
            max_belly_contact < 0.001,
            "standing thighs must not falsely push/vibrate the belly at rest (contact={max_belly_contact:.5} m)"
        );
        assert!(
            max_belly_step < 0.0008,
            "idle jitter must not vibrate the belly (max_step={max_belly_step:.5} m)"
        );

        // 2. Very slow creep (0.08 m/s) with uneven frame pacing must stay calm,
        //    then a real upward jump immediately after must still produce strong bounce.
        let mut max_creep_vel = 0.0_f32;
        let mut x_pos = 0.0_f32;
        for k in 0..30u64 {
            let dt_ms = if k % 2 == 0 { 11 } else { 22 };
            t += Duration::from_millis(dt_ms);
            x_pos += 0.08 * (dt_ms as f32 * 0.001);
            let root = (Vec3::new(x_pos, 0.0, 1.5), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut deformed = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
            if k > 6 {
                max_creep_vel = max_creep_vel.max(state.zones[3].vel.length());
            }
        }
        assert!(
            max_creep_vel < 0.03,
            "slow steady creep with uneven frame pacing must not vibrate belly (max_vel={max_creep_vel:.4} m/s)"
        );

        let mut jump_peak = 0.0_f32;
        for k in 0..16u64 {
            t += Duration::from_millis(16);
            let dz = (k as f32 * 0.35).sin() * 0.14;
            let root = (Vec3::new(x_pos, 0.0, 1.5 + dz), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut deformed = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
            jump_peak = jump_peak.max(state.zone_displacements()[0].length());
        }
        assert!(
            jump_peak > 0.006,
            "real jump bounce must remain lively after anti-jitter filtering (peak={jump_peak:.5} m)"
        );
    }

    #[test]
    fn modal_rom_belly_stays_calm_with_small_wearable_amp_and_jitter() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = false;
        settings.belly.strength = 0.25;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let mut t = start;

        let mut prev_m = [0.0_f32; 4];
        let mut max_step = 0.0_f32;
        let mut max_lag = 0.0_f32;
        for k in 0..40u64 {
            let dt_ms = if k % 2 == 0 { 11 } else { 21 };
            t += Duration::from_millis(dt_ms);
            let jitter = if k % 2 == 0 { 0.0004 } else { -0.0004 };
            let root = (Vec3::new(jitter, jitter, 1.5 + jitter), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let modal = state.modal_frame(&phys, &soft, &params, &settings);
            let m = modal.modes[3];
            if k > 6 {
                for a in 0..4 {
                    max_step = max_step.max((m[a] - prev_m[a]).abs());
                }
                max_lag = max_lag.max(m[1].abs());
            }
            prev_m = m;
        }
        assert!(
            max_step < 0.025 && max_lag < 0.02,
            "Tier 2 belly modal coords must stay calm on idle jitter even with small max_amp (step={max_step:.4}, lag={max_lag:.4})"
        );

        // Real jump at normal 1.0 belly strength must still produce lively Tier 2 modal contour.
        settings.belly.strength = 1.0;
        let mut jump_lag = 0.0_f32;
        for k in 0..16u64 {
            t += Duration::from_millis(16);
            let dz = (k as f32 * 0.35).sin() * 0.14;
            let root = (Vec3::new(0.0, 0.0, 1.5 + dz), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let modal = state.modal_frame(&phys, &soft, &params, &settings);
            jump_lag = jump_lag.max(modal.modes[3][1].abs());
        }
        assert!(
            jump_lag > 0.08,
            "real jump must still drive belly Tier 2 modal lag (got {jump_lag:.4})"
        );
    }

    #[test]
    fn phase4a_precision_colliders_eye_teeth_locks_and_face_defaults() {
        let (lib, _phys, soft) = rigs();
        let mut settings = SoftTissueSettings::default();
        assert!(settings.cheeks.enabled && settings.lips.enabled && settings.nose.enabled);
        assert!(settings.lip_press_enabled);
        assert!(!settings.ears.enabled, "ears must default to off");

        // Switching body presets must preserve user's face toggle choices.
        settings.ears.enabled = true;
        settings.nose.enabled = false;
        settings.apply_preset(SoftTissuePreset::Soft);
        assert!(settings.ears.enabled && !settings.nose.enabled);

        // Strict rigid-lock bitmask must include eyes, lids, brows, teeth, tongue, forehead, nasal bridge, and skull,
        // and must NOT lock cheeks, lips, nose tip, or ears.
        let is_locked = |name: &str| -> bool {
            let idx = lib.rig.names[name];
            (soft.face_lock_bits[idx / 32] & (1u32 << (idx % 32))) != 0
        };
        for must_lock in [
            "mEyeLeft",
            "mEyeRight",
            "mFaceEyeAltLeft",
            "mFaceEyeLidUpperLeft",
            "mFaceEyebrowInnerLeft",
            "mFaceTeethUpper",
            "mFaceTeethLower",
            "mFaceTongueTip",
            "mFaceForeheadCenter",
            "mFaceNoseBridge",
            "mSkull",
        ] {
            assert!(is_locked(must_lock), "{must_lock} must be hard-locked rigid in face_lock_bits");
        }
        for must_allow in [
            "mFaceCheekUpperLeft",
            "mFaceLipUpperCenter",
            "mFaceLipLowerCenter",
            "mFaceNoseCenter",
            "mFaceEar2Left",
        ] {
            assert!(!is_locked(must_allow), "{must_allow} must not be hard-locked");
        }

        // Precision fingertip, face-front/chin, and mouth colliders must extract cleanly.
        let pal = base_palette(&lib, Quat::IDENTITY);
        let local = extract_colliders(&pal, &soft, 1.0, 1.0, 1.0, 0.16, [[0.0; 3]; 3]);
        assert_eq!(
            local.fingers.iter().flatten().count(),
            4,
            "all 4 Bento fingertip capsules must extract"
        );
        assert!(
            local.fingers.iter().flatten().all(|c| c.radius_b < 0.010),
            "fingertips must stay slim (< 1 cm) for localized face/body indentation"
        );
        let world_caps = extract_world_colliders(&pal, &soft, (Vec3::ZERO, Quat::IDENTITY), 1.0, 1.0, 1.0, 0.35, 0);
        assert!(
            world_caps.len() >= 16,
            "world colliders must include limbs, 4 fingertips, torso, cranium, face-front/chin, and mouth (got {})",
            world_caps.len()
        );
        assert!(
            world_caps.iter().all(|c| !c.soft_limb),
            "soft_limb_mask=0 must keep all external colliders rigid"
        );
        let soft_world_caps = extract_world_colliders(&pal, &soft, (Vec3::ZERO, Quat::IDENTITY), 1.0, 1.0, 1.0, 0.35, 0b111);
        let soft_count = soft_world_caps.iter().filter(|c| c.soft_limb).count();
        assert_eq!(soft_count, 6, "soft_limb_mask=0b111 must flag exactly L/R upper arms, thighs, and calves");
    }

    #[test]
    fn phase4b_face_zero_rest_drift_lip_press_elven_ears_and_eye_shields() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..8u64 {
            let t = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut def = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut def);
        }

        // 1. Exact 0.000 mm identity preservation at rest (zero gravity sag, zero lip press, ears off by default).
        assert_eq!(state.face_valid_mask, 0b00_1111, "cheeks, lips & nose active; ears off by default");
        for fz in 0..4 {
            assert!(
                state.face_gpu[fz].disp_skel.length() < 1e-6,
                "facial zone {fz} must stay strictly 0.000 mm at rest"
            );
        }
        assert!(
            state.face_shields.lip_press < 1e-6,
            "lip-to-lip mutual press must stay 0.000 at neutral rest"
        );

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let packed_mask = block[22][1][3].round() as u32;
        assert_eq!(packed_mask, 0b00_1111, "Matrix +22 must pack active facial mask");
        // Verify mEyeLeft bit is set in Matrix +20 (288-bit strict lock mask)
        let eye_j = lib.rig.names["mEyeLeft"];
        let eye_word = block[20][(eye_j / 18) / 4][(eye_j / 18) % 4].round() as u32;
        assert!(
            (eye_word & (1u32 << (eye_j % 18))) != 0,
            "mEyeLeft must be set in GPU lock matrix +20"
        );

        // 2. Pressing upper & lower lips closer than neutral must smoothly engage lip-to-lip cushion.
        let mut pursed = pal.clone();
        let lu = soft.lip_upper_center.expect("mFaceLipUpperCenter");
        let ll = soft.lip_lower_center.expect("mFaceLipLowerCenter");
        let mid_z = 0.5 * (pursed[lu][3][2] + pursed[ll][3][2]);
        pursed[lu][3][2] = mid_z + 0.002;
        pursed[ll][3][2] = mid_z - 0.002;
        let t_purse = start + Duration::from_millis(160);
        state.update(&phys, &soft, &params, &settings, t_purse, root, &pursed);
        let mut def_p = pursed.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut def_p);
        assert!(
            state.face_shields.lip_press > 0.35,
            "pursing lips closer than neutral must engage mutual lip press (got {})",
            state.face_shields.lip_press
        );

        // 3. Opt-in Ears with long elven ear geometry must activate, pack ear length, and respond to ear taps.
        settings.ears.enabled = true;
        let mut elven = pal.clone();
        let e1 = soft.ear1_left.expect("mFaceEar1Left");
        let e2 = soft.ear2_left.expect("mFaceEar2Left");
        elven[e2][3][0] = elven[e1][3][0] - 0.045;
        elven[e2][3][1] = elven[e1][3][1] + 0.085;
        elven[e2][3][2] = elven[e1][3][2] + 0.030;
        let t_elf = start + Duration::from_millis(192);
        state.update(&phys, &soft, &params, &settings, t_elf, root, &elven);
        let mut def_e = elven.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut def_e);
        assert_eq!(state.face_valid_mask, 0b11_1111, "enabling ears must activate bits 4 & 5");
        assert!(
            state.face_gpu[4].radius > 0.09,
            "long elven ear geometry must scale cantilever beam length (got {:.3} m)",
            state.face_gpu[4].radius
        );

        // Tap nose & elven ear: must kick oscillators cleanly without touching eyes.
        let nose_p = state.face_gpu[3].pb_skel;
        state.apply_tap_impulse(16, nose_p, -Vec3::X, &settings);
        assert!(
            state.face[3].vel.length() > 0.1,
            "nose boop tap must kick elastic cartilage oscillator"
        );
        let ear_tip = state.face_gpu[4].pa_skel + state.face_gpu[4].pb_skel * state.face_gpu[4].radius;
        state.apply_tap_impulse(17, ear_tip, -Vec3::X, &settings);
        assert!(
            state.face[4].vel.length() > 0.2,
            "elven ear tap must kick cantilever ear oscillator"
        );
    }

    #[test]
    fn phase4b_face_headroom_scales_strongly_above_default() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let (_, _, geom, _) = sample_face_geometry(&pal, &soft).expect("face geometry");

        let mut def_s = active_settings();
        def_s.tier = SoftTissueTier::ModalRom;
        def_s.ears.enabled = true;
        let def_mats = build_face_materials(&def_s, &geom);

        let mut high_s = def_s.clone();
        high_s.cheeks.strength = 3.5;
        high_s.lips.strength = 3.5;
        high_s.lip_press_strength = 3.5;
        high_s.nose.strength = 3.5;
        high_s.ears.strength = 3.5;
        high_s.sanitize();
        assert!(
            (high_s.lip_press_strength - 3.5).abs() < 1e-5,
            "lip_press_strength must allow up to 4.0"
        );
        let high_mats = build_face_materials(&high_s, &geom);

        for fz in 0..FACE_ZONES {
            assert!(
                high_mats[fz].max_amp.x > def_mats[fz].max_amp.x * 3.5,
                "facial zone {fz} max_amp must scale up strongly above default ({:.4} vs {:.4})",
                high_mats[fz].max_amp.x,
                def_mats[fz].max_amp.x
            );
            assert!(
                high_mats[fz].gain.x > def_mats[fz].gain.x * 5.0,
                "facial zone {fz} gain must scale up strongly above default ({:.4} vs {:.4})",
                high_mats[fz].gain.x,
                def_mats[fz].gain.x
            );
        }

        // High-strength cheek tap must fire a noticeably larger velocity & ripple than default while remaining calm at rest.
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut s_def = SoftTissueState::new(start);
        let mut s_high = SoftTissueState::new(start);
        for k in 0..4u64 {
            let t = start + Duration::from_millis(k * 16);
            s_def.update(&phys, &soft, &params, &def_s, t, root, &pal);
            s_high.update(&phys, &soft, &params, &high_s, t, root, &pal);
            let mut d1 = pal.clone();
            let mut d2 = pal.clone();
            s_def.apply_to_palette(&lib.rig, &phys, &soft, &params, &def_s, &mut d1);
            s_high.apply_to_palette(&lib.rig, &phys, &soft, &params, &high_s, &mut d2);
        }
        assert!(
            s_high.face_gpu[0].disp_skel.length() < 1e-6,
            "cranked facial zones must stay 0.000 mm at rest"
        );
        let cheek_p = s_def.face_gpu[0].pa_skel;
        s_def.apply_tap_impulse(13, cheek_p, -Vec3::X, &def_s);
        s_high.apply_tap_impulse(13, cheek_p, -Vec3::X, &high_s);
        assert!(
            s_high.face[0].vel.length() > s_def.face[0].vel.length() * 3.5,
            "cranked cheek tap must kick >3.5x harder ({:.3} vs {:.3})",
            s_high.face[0].vel.length(),
            s_def.face[0].vel.length()
        );
        assert!(
            s_high.waves[0].initial_amp > 0.012,
            "cranked facial ripple must clear old 6.5 mm cap (got {:.4} m)",
            s_high.waves[0].initial_amp
        );
    }

    #[test]
    fn phase4d_new_ui_controls_self_collisions_face_master_eye_shield_and_face_tap() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        // 1. Master face_enabled = false disables all facial zones cleanly.
        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        s.face_enabled = false;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        assert_eq!(st.face_valid_mask, 0, "face_enabled = false must disable all facial zones");

        // 2. face_eye_shield_scale scales orbital exclusion sphere radius.
        s.face_enabled = true;
        s.face_eye_shield_scale = 1.0;
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        let base_eye_r = st.face_shields.eye_rad;
        s.face_eye_shield_scale = 1.45;
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        assert!(
            st.face_shields.eye_rad > base_eye_r * 1.35,
            "eye shield scale must enlarge orbital protection"
        );

        // 3. face_tap_enabled & independent face_tap_strength.
        let cheek_p = st.face_gpu[0].pa_skel;
        s.face_tap_enabled = false;
        st.apply_tap_impulse(13, cheek_p, -Vec3::X, &s);
        assert!(st.face[0].vel.length() < 1e-6, "face_tap_enabled = false must block facial taps");

        s.face_tap_enabled = true;
        s.face_tap_strength = 2.5;
        s.tap_strength = 0.25; // body tap strength must not affect face tap
        st.apply_tap_impulse(13, cheek_p, -Vec3::X, &s);
        assert!(
            st.face[0].vel.length() > 0.5,
            "face_tap_strength must drive facial tap independently of body tap_strength"
        );

        // 4. self_collisions = false clears own-limb colliders.
        s.self_collisions = false;
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(48), root, &pal);
        assert!(
            st.colliders().upper.iter().all(|c| c.is_none()) && st.colliders().fingers.iter().all(|c| c.is_none()),
            "self_collisions = false must clear own-limb colliders"
        );
    }

    #[test]
    fn phase5a_pose_anticlip_defaults_off_separates_arm_torso_and_kneeling_thigh_calf() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut s = active_settings();
        assert!(!s.pose_anticlip_enabled, "pose anti-clipping must default to OFF");

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let sh_l = lib.rig.names["mShoulderLeft"];
        let el_l = lib.rig.names["mElbowLeft"];
        let hip_l = lib.rig.names["mHipLeft"];
        let knee_l = lib.rig.names["mKneeLeft"];
        let ank_l = lib.rig.names["mAnkleLeft"];

        // 1. Drive left elbow deep into torso core and hyper-flex left knee (calf folded into thigh).
        let chest_p = Vec3::from_slice(&pal[soft.parents[0]][3][..3]);
        pal[el_l][3][0] = chest_p.x;
        pal[el_l][3][1] = chest_p.y + 0.02;
        pal[el_l][3][2] = chest_p.z - 0.08;

        let knee_p = Vec3::from_slice(&pal[knee_l][3][..3]);
        let thigh_len = knee_p.distance(Vec3::from_slice(&pal[hip_l][3][..3]));
        let calf_len_before = knee_p.distance(Vec3::from_slice(&pal[ank_l][3][..3]));
        // Real kneeling pose: shin/ankle flat back along -X, thigh folded back over calf.
        let kneel_ank = knee_p + Vec3::new(-calf_len_before, 0.0, 0.0);
        let kneel_hip = knee_p + Vec3::new(-1.0, 0.0, 0.06).normalize() * thigh_len;
        pal[ank_l][3][0] = kneel_ank.x;
        pal[ank_l][3][1] = kneel_ank.y;
        pal[ank_l][3][2] = kneel_ank.z;
        pal[hip_l][3][0] = kneel_hip.x;
        pal[hip_l][3][1] = kneel_hip.y;
        pal[hip_l][3][2] = kneel_hip.z;

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        let mut off_pal = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut off_pal);
        assert!(
            Vec3::from_slice(&off_pal[el_l][3][..3]).distance(Vec3::from_slice(&pal[el_l][3][..3])) < 1e-5,
            "with pose_anticlip_enabled = false, limb bones must remain untouched"
        );

        // 2. Enable pose anti-clipping: arm must push outward from torso & kneeling knee must open while preserving bone length.
        s.pose_anticlip_enabled = true;
        let mut on_pal = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut on_pal);

        let el_before = Vec3::from_slice(&pal[el_l][3][..3]);
        let el_after = Vec3::from_slice(&on_pal[el_l][3][..3]);
        assert!(
            el_after.y > el_before.y + 0.015,
            "torso-clipping left arm must be nudged outward (y {:.3} -> {:.3})",
            el_before.y,
            el_after.y
        );

        let thigh_v_before = (Vec3::from_slice(&pal[hip_l][3][..3]) - Vec3::from_slice(&pal[knee_l][3][..3])).normalize();
        let thigh_v_after = (Vec3::from_slice(&on_pal[hip_l][3][..3]) - Vec3::from_slice(&on_pal[knee_l][3][..3])).normalize();
        let calf_v_before = (Vec3::from_slice(&pal[ank_l][3][..3]) - Vec3::from_slice(&pal[knee_l][3][..3])).normalize();
        let calf_v_after = (Vec3::from_slice(&on_pal[ank_l][3][..3]) - Vec3::from_slice(&on_pal[knee_l][3][..3])).normalize();
        assert!(
            thigh_v_after.dot(calf_v_after) < thigh_v_before.dot(calf_v_before) - 0.05,
            "hyper-flexed kneeling thigh-into-calf must open up"
        );
        let calf_len_after = Vec3::from_slice(&on_pal[knee_l][3][..3]).distance(Vec3::from_slice(&on_pal[ank_l][3][..3]));
        assert!(
            (calf_len_after - calf_len_before).abs() < 1e-4,
            "rigid-subtree rotation must preserve exact bone length"
        );
        let ank_z_before = pal[ank_l][3][2];
        let ank_z_after = on_pal[ank_l][3][2];
        assert!(
            ank_z_after >= ank_z_before - 1e-4,
            "kneeling anti-clip must not push feet downward into the ground ({:.4} -> {:.4})",
            ank_z_before,
            ank_z_after
        );
        let chest_z_before = pal[soft.parents[0]][3][2];
        let chest_z_after = on_pal[soft.parents[0]][3][2];
        assert!(
            chest_z_after > chest_z_before + 0.005,
            "kneeling anti-clip must lift upper body off lower legs ({:.4} -> {:.4})",
            chest_z_before,
            chest_z_after
        );
        let _ = sh_l;
    }

    #[test]
    fn phase5b_preview_rings_reflect_live_zone_radius_and_eye_shield_scale() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(10.0, 20.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);

        let chest_base = st.preview_rings(root, RingPreviewTarget::Chest, &s);
        let cheek_base = st.preview_rings(root, RingPreviewTarget::Cheeks, &s);
        let eye_base = st.preview_rings(root, RingPreviewTarget::EyeShield, &s);
        assert_eq!(chest_base.len(), 2, "chest preview must emit left + right rings");
        assert_eq!(cheek_base.len(), 2, "cheek preview must emit left + right facial rings");
        assert_eq!(eye_base.len(), 2, "eye-shield preview must emit left + right orbital rings");

        s.chest.contact_radius_scale = 1.45;
        s.face_eye_shield_scale = 1.40;
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        let chest_big = st.preview_rings(root, RingPreviewTarget::Chest, &s);
        let eye_big = st.preview_rings(root, RingPreviewTarget::EyeShield, &s);
        assert!(
            chest_big[0].radius > chest_base[0].radius * 1.35,
            "chest ring radius must track contact_radius_scale"
        );
        assert!(
            eye_big[0].radius > eye_base[0].radius * 1.30,
            "eye-shield ring radius must track face_eye_shield_scale"
        );
    }

    #[test]
    fn phase5c_limb_cuff_capsules_and_zone_xyz_offset_shift_rings_cleanly() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);

        // 1. Limb & belly previews must emit capsule endpoints (end = Some) for wrapped cuffs.
        let arm_rings = st.preview_rings(root, RingPreviewTarget::UpperArms, &s);
        assert_eq!(arm_rings.len(), 2, "upper arms must emit left + right capsule cuffs");
        assert!(arm_rings.iter().all(|r| r.end.is_some()), "limb rings must carry capsule endpoints");
        let belly_rings = st.preview_rings(root, RingPreviewTarget::Belly, &s);
        assert_eq!(belly_rings.len(), 1, "belly must emit a wrapped torso cuff");
        assert!(
            belly_rings[0].end.is_some(),
            "belly preview must render as a waist cuff rather than a sphere"
        );

        // 2. Raising butt Z offset by +4 cm must lift both glute rings by ~4 cm on a fresh frame palette.
        let butt_before = st.preview_rings(root, RingPreviewTarget::Butt, &s);
        s.butt.offset = [0.0, 0.0, 0.04];
        let mut def2 = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def2);
        let butt_after = st.preview_rings(root, RingPreviewTarget::Butt, &s);
        assert!(
            (butt_after[0].center.z - butt_before[0].center.z - 0.04).abs() < 0.008,
            "butt Z offset must lift glute ring cleanly ({:.4} -> {:.4})",
            butt_before[0].center.z,
            butt_after[0].center.z
        );
    }

    #[test]
    fn phase5d_presets_preserve_fit_calibration_and_reset_fit_restores_defaults() {
        let mut s = SoftTissueSettings::default();
        s.collision_clearance = 1.18;
        s.arm_collider_scale = 0.86;
        s.thigh_collider_scale = 1.24;
        s.pose_anticlip_margin = 0.72;
        s.face_eye_shield_scale = 1.32;
        s.butt.contact_radius_scale = 1.22;
        s.butt.offset = [-0.015, 0.012, 0.045];
        s.cheeks.contact_radius_scale = 0.88;
        s.cheeks.offset = [0.005, 0.010, -0.008];

        for preset in [SoftTissuePreset::Soft, SoftTissuePreset::Athletic, SoftTissuePreset::Structured] {
            s.apply_preset(preset);
            assert_eq!(s.preset, preset);
            assert!((s.collision_clearance - 1.18).abs() < 1e-5);
            assert!((s.arm_collider_scale - 0.86).abs() < 1e-5);
            assert!((s.thigh_collider_scale - 1.24).abs() < 1e-5);
            assert!((s.pose_anticlip_margin - 0.72).abs() < 1e-5);
            assert!((s.face_eye_shield_scale - 1.32).abs() < 1e-5);
            assert!((s.butt.contact_radius_scale - 1.22).abs() < 1e-5);
            assert_eq!(s.butt.offset, [-0.015, 0.012, 0.045]);
            assert!((s.cheeks.contact_radius_scale - 0.88).abs() < 1e-5);
            assert_eq!(s.cheeks.offset, [0.005, 0.010, -0.008]);
        }

        let keep_intensity = s.intensity;
        let keep_stiffness = s.stiffness;
        s.reset_fit();
        assert_eq!(s.preset, SoftTissuePreset::Structured);
        assert!((s.intensity - keep_intensity).abs() < 1e-5);
        assert!((s.stiffness - keep_stiffness).abs() < 1e-5);
        assert!((s.collision_clearance - 1.0).abs() < 1e-5);
        assert_eq!(s.butt.offset, [0.0; 3]);
        assert_eq!(s.cheeks.offset, [0.0; 3]);
    }

    #[test]
    fn phase5e_nose_and_ears_emit_rings_cuffs_scale_radius_and_preserve_ear_axis() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);

        let nose_base = st.preview_rings(root, RingPreviewTarget::Nose, &s);
        let ears_base = st.preview_rings(root, RingPreviewTarget::Ears, &s);
        let lips_base = st.preview_rings(root, RingPreviewTarget::Lips, &s);
        assert_eq!(lips_base.len(), 1, "lips must emit 1 centered ring");
        assert_eq!(nose_base.len(), 1, "nose must emit 1 tip ring");
        assert_eq!(ears_base.len(), 2, "ears must emit left + right wrapped cuffs");
        assert!(
            ears_base.iter().all(|r| r.end.is_some()),
            "ears must render as wrapped root-to-tip cuffs"
        );

        let ear_len_before = ears_base[0].center.distance(ears_base[0].end.unwrap());
        s.nose.contact_radius_scale = 1.40;
        s.nose.offset = [0.0, 0.0, 0.015];
        s.ears.contact_radius_scale = 1.35;
        s.ears.offset = [0.0, 0.012, 0.010];
        s.ears.enabled = false;
        let mut def2 = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def2);

        let nose_after = st.preview_rings(root, RingPreviewTarget::Nose, &s);
        let ears_after = st.preview_rings(root, RingPreviewTarget::Ears, &s);
        assert!(
            nose_after[0].radius > nose_base[0].radius * 1.30,
            "nose ring must scale with contact_radius_scale"
        );
        assert!(
            (nose_after[0].center.z - nose_base[0].center.z - 0.015).abs() < 0.005,
            "nose Z offset must shift tip ring"
        );
        assert_eq!(ears_after.len(), 2, "ear Fit cuffs must still show even when ears are toggled off");
        assert!(
            ears_after[0].radius > ears_base[0].radius * 1.25,
            "ear cuffs must scale with contact_radius_scale"
        );
        let ear_len_after = ears_after[0].center.distance(ears_after[0].end.unwrap());
        assert!(
            (ear_len_after - ear_len_before).abs() < 0.003,
            "ear offset must translate root without distorting ear axis length"
        );
    }

    #[test]
    fn settings_sanitize_clamps_invalid_values() {
        let mut s = SoftTissueSettings {
            intensity: f32::NAN,
            poisson_ratio: 9.0,
            stiffness: -5.0,
            collision_deform: 99.0,
            collision_clearance: 0.01,
            max_avatars: 999,
            max_distance: f32::INFINITY,
            ..SoftTissueSettings::default()
        };
        s.sanitize();
        assert_eq!(s.intensity, 1.0);
        assert_eq!(s.poisson_ratio, 0.48);
        assert_eq!(s.stiffness, 0.2);
        assert_eq!(s.collision_deform, 2.0);
        assert_eq!(s.collision_clearance, 0.35);
        assert_eq!(s.max_avatars, 64);
        assert_eq!(s.max_distance, 24.0);
    }

    #[test]
    fn unworn_fallback_is_self_only_and_others_default_to_classic_sl_zones() {
        let mut s = SoftTissueSettings::default();
        assert!(!s.allows_fallback(true));
        assert!(!s.allows_fallback(false));

        s.fallback_unworn = true;
        assert!(s.allows_fallback(true));
        assert!(!s.allows_fallback(false));

        let other_default = s.for_avatar(false);
        assert!(other_default.chest.enabled && other_default.butt.enabled && other_default.belly.enabled);
        assert!(!other_default.thighs.enabled && !other_default.hips.enabled);
        assert!(!other_default.upper_arms.enabled && !other_default.calves.enabled);
        assert!(!other_default.face_enabled && !other_default.cheeks.enabled && !other_default.lips.enabled);

        let own = s.for_avatar(true);
        assert!(own.thighs.enabled && own.face_enabled);

        s.others_extra_zones = true;
        let other_opt_in = s.for_avatar(false);
        assert!(other_opt_in.thighs.enabled && other_opt_in.face_enabled);
    }

    #[test]
    fn groin_is_off_by_default_and_strictly_self_only_even_when_others_extra_enabled() {
        let mut s = SoftTissueSettings::default();
        assert!(!s.groin.enabled);

        s.groin.enabled = true;
        s.others_extra_zones = true;
        assert!(s.for_avatar(true).groin.enabled);
        assert!(!s.for_avatar(false).groin.enabled);

        s.others_extra_zones = false;
        assert!(!s.for_avatar(false).groin.enabled);
    }

    #[test]
    fn groin_pose_elevation_scales_cantilever_stiffness_and_gravity() {
        let mut s = SoftTissueSettings::default();
        s.groin.enabled = true;

        let elev_down = groin_pose_elevation(Quat::IDENTITY, Quat::IDENTITY);
        let elev_fwd = groin_pose_elevation(Quat::IDENTITY, Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));
        assert!(elev_down < 0.15, "hanging pose should read near 0: {elev_down}");
        assert!(elev_fwd > 0.85, "forward pose should read near 1: {elev_fwd}");

        let (m_down, sec_down) = build_groin_materials(&s, elev_down, 0.115, 0.0);
        let (m_fwd, _) = build_groin_materials(&s, elev_fwd, 0.115, 0.0);
        assert!(m_fwd.omega2.z > m_down.omega2.z * 1.6, "raised pose must stiffen cantilever");
        assert!(m_fwd.gravity < m_down.gravity * 0.5, "raised pose must hold angle against gravity");
        assert!(
            sec_down.enabled && sec_down.omega2.x < m_down.omega2.x,
            "secondary base stays softer"
        );
    }

    #[test]
    fn groin_thigh_corridor_lifts_forward_and_tap_is_self_only_with_poser_bit_18() {
        let mut s = SoftTissueSettings::default();
        s.groin.enabled = true;

        let mut col = BodyColliders::default();
        col.thighs[0] = Some(LimbCapsule {
            a: Vec3::new(0.06, 0.042, -0.09),
            b: Vec3::new(0.06, 0.042, -0.45),
            radius_a: 0.048,
            radius_b: 0.042,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            soft_limb: false,
        });
        col.thighs[1] = Some(LimbCapsule {
            a: Vec3::new(0.06, -0.042, -0.09),
            b: Vec3::new(0.06, -0.042, -0.45),
            radius_a: 0.048,
            radius_b: 0.042,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            soft_limb: false,
        });
        let base = Vec3::new(0.064, 0.0, -0.097);
        let tip = base + GROIN_REST_AXIS * 0.115;
        let (pushed, squish, _) = resolve_groin_collisions(
            Vec3::ZERO,
            Vec3::ZERO,
            base,
            tip,
            Quat::IDENTITY,
            0.05,
            0.025,
            0.115,
            &col,
            &[],
            &[],
            &s,
        );
        assert!(
            pushed.x > 0.01 && pushed.z > 0.005,
            "closed thighs must lift forward/up: {pushed:?}"
        );
        assert!(squish > 0.05);

        let mut st = SoftTissueState::new(Instant::now());
        st.set_locked_zones(1u32 << 18);
        assert_eq!(st.locked_zones & (1u32 << 18), 1u32 << 18);

        st.groin_gpu.active = true;
        st.groin_gpu.pelvis_rot = Quat::IDENTITY;
        st.set_own(false);
        st.apply_tap_impulse(19, tip, Vec3::new(-1.0, 0.0, 0.0), &s);
        assert_eq!(st.groin_primary.vel, Vec3::ZERO, "other avatars must ignore groin tap");

        st.set_own(true);
        st.apply_tap_impulse(19, tip, Vec3::new(-1.0, 0.0, 0.0), &s);
        assert!(st.groin_primary.vel.length() > 0.1, "own avatar groin tap must fire impulse");
    }

    #[test]
    fn groin_gpu_slots_pack_for_self_and_zero_for_others() {
        let (_lib, phys_rig, soft_rig) = rigs();
        let params = Params::fallback(true);
        let mut s = SoftTissueSettings::default();
        s.scope = SoftTissueScope::SelfOnly;
        s.tier = SoftTissueTier::ModalRom;
        s.groin.enabled = true;

        let mut st = SoftTissueState::new(Instant::now());
        st.groin_gpu = GroinGpuState {
            active: true,
            base_skel: Vec3::new(0.064, 0.0, -0.097),
            tip_skel: Vec3::new(0.071, 0.0, -0.212),
            axis_skel: GROIN_REST_AXIS,
            pelvis_rot: Quat::IDENTITY,
            radius: 0.025,
            length: 0.115,
            elevation: 0.25,
            primary_disp_skel: Vec3::new(0.012, 0.004, 0.002),
            secondary_disp_skel: Vec3::new(0.003, -0.005, -0.004),
            squish: 0.2,
            joint_idx: 42,
            attach_idx: 43,
        };

        st.set_own(false);
        let blk_other = st.gpu_block(&phys_rig, &soft_rig, &params, &s);
        assert_eq!(blk_other[30][3][2], 0.0, "groin GPU slots must stay zero for other avatars");

        st.set_own(true);
        let blk_own = st.gpu_block(&phys_rig, &soft_rig, &params, &s);
        assert_eq!(blk_own[30][3][2], 1.0, "groin GPU slots must pack for own avatar");
        assert!((blk_own[30][1][3] - 0.115).abs() < 1e-5);
        assert!((blk_own[31][0][0] - 0.012).abs() < 1e-5);
    }

    #[test]
    fn groin_oscillator_decays_cleanly_at_max_tuning_limits() {
        let mut settings = SoftTissueSettings::default();
        settings.groin.enabled = true;
        settings.stiffness = 3.0;
        settings.groin.stiffness = 4.0;
        settings.mass_scale = 0.25;
        settings.damping = 3.0;
        settings.groin.damping = 4.0;
        settings.support_compression = 1.0;
        settings.groin_pose_stiffness = 2.0;
        settings.sanitize();

        let h = 1.0_f32 / 120.0;
        for elev in [0.0_f32, 1.0] {
            let (mat_pri, _) = build_groin_materials(&settings, elev, 0.115, 0.0);
            assert!(mat_pri.enabled);
            let mut osc = ZoneOscillator {
                active: true,
                vel: Vec3::new(1.5, -1.5, 3.0),
                ..ZoneOscillator::default()
            };
            let mut z_min = f32::INFINITY;
            let mut z_max = f32::NEG_INFINITY;
            for step in 0..180 {
                step_groin_oscillator(&mut osc, &mat_pri, &settings, 0.0, Quat::IDENTITY, Vec3::ZERO, h);
                assert!(osc.disp.is_finite() && osc.vel.is_finite());
                if step >= 120 {
                    z_min = z_min.min(osc.disp.z);
                    z_max = z_max.max(osc.disp.z);
                }
            }
            assert!(
                osc.vel.length() < 1e-3,
                "groin velocity failed to decay at elev={elev}: {:?}",
                osc.vel
            );
            assert!(
                (z_max - z_min) < 1e-4,
                "groin kept oscillating at elev={elev}: span={}",
                z_max - z_min
            );
        }

        settings.groin.strength = 0.0;
        let (mat_off, mat_sec_off) = build_groin_materials(&settings, 0.0, 0.115, 0.0);
        assert!(!mat_off.enabled && !mat_sec_off.enabled);
    }

#[test]
fn poser_active_skips_anticlip_while_keeping_flesh_physics() {
    let (lib, phys, soft) = rigs();
    let params = female_params();
    let mut s = active_settings();
    s.pose_anticlip_enabled = true;
    s.pose_anticlip_strength = 1.0;

    let mut pal = base_palette(&lib, Quat::IDENTITY);
    let el_l = lib.rig.names["mElbowLeft"];
    let chest_p = Vec3::from_slice(&pal[soft.parents[0]][3][..3]);
    pal[el_l][3][0] = chest_p.x;
    pal[el_l][3][1] = chest_p.y + 0.02;
    pal[el_l][3][2] = chest_p.z - 0.08;

    let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
    let start = Instant::now();
    let mut st = SoftTissueState::new(start);
    st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);

    st.set_in_poser(true);
    st.set_locked_zones(0);
    let mut poser_pal = pal.clone();
    st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut poser_pal);
    assert!(
        Vec3::from_slice(&poser_pal[el_l][3][..3]).distance(Vec3::from_slice(&pal[el_l][3][..3])) < 1e-5,
        "in_poser=true must leave manually posed limbs untouched by anti-clipping"
    );

    st.set_in_poser(false);
    let mut live_pal = pal.clone();
    st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut live_pal);
    assert!(
        Vec3::from_slice(&live_pal[el_l][3][..3]).y > Vec3::from_slice(&pal[el_l][3][..3]).y + 0.015,
        "exiting Poser must re-enable pose anti-clipping"
    );
}

#[test]
fn profiles_save_load_delete_preserve_host_settings_and_share_arc() {
    let mut s = SoftTissueSettings::default();
    s.scope = SoftTissueScope::AllAvatars;
    s.tier = SoftTissueTier::ModalRom;
    s.intensity = 1.45;
    s.support_compression = 0.65;
    s.chest.offset = [0.012, -0.008, 0.015];
    assert!(s.save_profile("Swimwear"));
    assert_eq!(s.profiles.len(), 1);

    let other = s.for_avatar(false);
    assert!(std::sync::Arc::ptr_eq(&s.profiles, &other.profiles));

    s.max_avatars = 8;
    s.max_distance = 14.0;
    s.active_in_poser = true;
    s.others_extra_zones = true;
    s.intensity = 0.50;
    s.support_compression = 0.0;
    s.chest.offset = [0.0; 3];

    assert!(s.load_profile("swimwear"));
    assert!((s.intensity - 1.45).abs() < 1e-5);
    assert!((s.support_compression - 0.65).abs() < 1e-5);
    assert_eq!(s.chest.offset, [0.012, -0.008, 0.015]);
    assert_eq!(s.scope, SoftTissueScope::AllAvatars);
    assert_eq!(s.tier, SoftTissueTier::ModalRom);
    assert_eq!(s.max_avatars, 8);
    assert!((s.max_distance - 14.0).abs() < 1e-5);
    assert!(s.active_in_poser && s.others_extra_zones);

    assert!(s.delete_profile("SWIMWEAR"));
    assert!(s.profiles.is_empty());
}

#[test]
fn crossed_arms_anticlip_conforms_hand_around_opposite_upper_arm() {
    let (lib, phys, soft) = rigs();
    let params = female_params();
    let mut s = active_settings();
    s.pose_anticlip_enabled = true;
    s.pose_anticlip_strength = 1.0;

    let mut pal = base_palette(&lib, Quat::IDENTITY);
    let sh_l = lib.rig.names["mShoulderLeft"];
    let el_l = lib.rig.names["mElbowLeft"];
    let el_r = lib.rig.names["mElbowRight"];
    let wr_r = lib.rig.names["mWristRight"];
    let f1 = soft.hand_fingers[1][1][0].expect("mHandIndex1Right");
    let f2 = soft.hand_fingers[1][1][1].expect("mHandIndex2Right");
    let f3 = soft.hand_fingers[1][1][2].expect("mHandIndex3Right");

    let l_sh_p = Vec3::from_slice(&pal[sh_l][3][..3]);
    let l_el_p = Vec3::from_slice(&pal[el_l][3][..3]);
    let l_arm_mid = l_sh_p.lerp(l_el_p, 0.72);
    pal[el_r][3] = [l_arm_mid.x + 0.14, l_arm_mid.y - 0.18, l_arm_mid.z - 0.04, 1.0];
    pal[wr_r][3] = [l_arm_mid.x + 0.04, l_arm_mid.y - 0.02, l_arm_mid.z, 1.0];
    pal[f1][3] = [l_arm_mid.x + 0.02, l_arm_mid.y - 0.005, l_arm_mid.z, 1.0];
    pal[f2][3] = [l_arm_mid.x + 0.005, l_arm_mid.y + 0.005, l_arm_mid.z, 1.0];
    pal[f3][3] = [l_arm_mid.x - 0.005, l_arm_mid.y + 0.015, l_arm_mid.z, 1.0];

    let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
    let start = Instant::now();
    let mut st = SoftTissueState::new(start);
    st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
    let mut out = pal.clone();
    st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut out);

    let (cl_before, _) = closest_point_on_segment_t(Vec3::from_slice(&pal[f3][3][..3]), l_sh_p, l_el_p);
    let (cl_after, _) = closest_point_on_segment_t(Vec3::from_slice(&out[f3][3][..3]), l_sh_p, l_el_p);
    let dist_before = Vec3::from_slice(&pal[f3][3][..3]).distance(cl_before);
    let dist_after = Vec3::from_slice(&out[f3][3][..3]).distance(cl_after);
    assert!(
        dist_after > dist_before + 0.012,
        "crossed right hand/finger must conform outward around left upper arm ({:.4} -> {:.4})",
        dist_before,
        dist_after
    );
}