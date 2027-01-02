// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Opt-in pose-space anti-clipping (ribcage, hips, opposite arms, kneeling relief, and Bento fingers).

use super::*;

impl SoftTissueState {
    /// Phase 5A: Opt-in pose-space limb anti-clipping.
    /// Nudges limbs out of inner bone/muscle cores using temporally smoothed rigid-subtree
    /// rotations, then refreshes `self.colliders` so the outer ~40% flesh band still squishes flush.
    pub(super) fn apply_pose_anticlip(
        &mut self,
        rig: &Rig,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        palette: &mut [[[f32; 4]; 4]],
        apply_dt: f32,
    ) {
        let j_pos = |pal: &[[[f32; 4]; 4]], opt: Option<usize>| -> Option<Vec3> {
            let m = pal.get(opt?)?;
            let p = Vec3::from_slice(&m[3][..3]);
            p.is_finite().then_some(p)
        };
        let named = |name: &str| rig.names.get(name).copied();

        let sh_l = named("mShoulderLeft");
        let sh_r = named("mShoulderRight");
        let el_l = named("mElbowLeft");
        let el_r = named("mElbowRight");
        let wr_l = named("mWristLeft");
        let wr_r = named("mWristRight");
        let hip_l = named("mHipLeft");
        let hip_r = named("mHipRight");
        let knee_l = named("mKneeLeft");
        let knee_r = named("mKneeRight");
        let ank_l = named("mAnkleLeft");
        let ank_r = named("mAnkleRight");

        let j_rot = |pal: &[[[f32; 4]; 4]], opt: Option<usize>| -> Quat {
            opt.and_then(|idx| pal.get(idx))
                .map(|m| Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1.normalize())
                .unwrap_or(Quat::IDENTITY)
        };

        let core = settings.pose_anticlip_margin.clamp(0.40, 0.90);
        // Anatomical solidness tiers: bony ribcage/skull/iliac-crest stop earlier; soft flesh leaves room for squish.
        let core_rib = (core + 0.24).clamp(0.76, 0.96);
        let core_hip = (core + 0.14).clamp(0.68, 0.92);
        let str_g = settings.pose_anticlip_strength.clamp(0.0, 1.5);
        let clear = settings.collision_clearance;
        let arm_s = settings.arm_collider_scale;
        let thigh_s = settings.thigh_collider_scale;
        let r_uarm = 0.046 * arm_s * settings.upper_arms.contact_radius_scale * clear * core;
        let r_farm = 0.034 * arm_s * clear * core;
        let r_wrist = 0.025 * arm_s * clear * core;
        let r_palm = 0.020 * arm_s * clear * core;
        let r_thigh = 0.074 * thigh_s * settings.thighs.contact_radius_scale * clear * core;
        let r_calf = 0.052 * thigh_s * settings.calves.contact_radius_scale * clear * core;

        #[derive(Clone, Copy)]
        struct BodySurface {
            a: Vec3,
            b: Vec3,
            ra: f32,
            rb: f32,
            /// Outer resting contour used by low-mass palms and Bento fingers so they conform flat onto skin.
            skin_ra: f32,
            skin_rb: f32,
            /// 0 = all limbs test against this surface; +1 = skip left arm; -1 = skip right arm.
            skip_side: i8,
            /// True for ribcage & lower-torso capsules (tested by upper arms).
            is_torso: bool,
        }

        let build_body_surfaces = |pal: &[[[f32; 4]; 4]]| -> Vec<BodySurface> {
            let mut out = Vec::with_capacity(18);
            let pelvis_p = j_pos(pal, Some(soft_rig.parents[1]));
            let chest_p = j_pos(pal, Some(soft_rig.parents[0]));
            let pelvis_q = j_rot(pal, Some(soft_rig.parents[1]));
            let chest_q = j_rot(pal, Some(soft_rig.parents[0]));
            if let (Some(pp), Some(cp)) = (pelvis_p, chest_p) {
                // Ribcage / upper torso (under-breast costal arch & sternum): firm bony stop.
                let rib_a = pp.lerp(cp, 0.35);
                let rib_ra = 0.114 * clear * core_rib;
                let rib_rb = 0.122 * clear * core_rib;
                out.push(BodySurface {
                    a: rib_a,
                    b: cp,
                    ra: rib_ra,
                    rb: rib_rb,
                    skin_ra: (0.114 * clear * 0.96).max(rib_ra),
                    skin_rb: (0.122 * clear * 0.96).max(rib_rb),
                    skip_side: 0,
                    is_torso: true,
                });
                // Lower torso / soft belly (uses Fit belly scale & offset).
                let belly_off = pelvis_q * Vec3::from_array(settings.belly.offset);
                let belly_s = settings.belly.contact_radius_scale.clamp(0.70, 1.45);
                let belly_r = 0.110 * clear * belly_s * core;
                let belly_skin = (0.110 * clear * belly_s * 0.86).max(belly_r);
                out.push(BodySurface {
                    a: pp + belly_off,
                    b: pp.lerp(cp, 0.45) + belly_off,
                    ra: belly_r,
                    rb: belly_r,
                    skin_ra: belly_skin,
                    skin_rb: belly_skin,
                    skip_side: 0,
                    is_torso: true,
                });
                // Hips / flanks (iliac crest, exact Fit coordinates from extra_zone_geometry).
                if settings.hips.enabled {
                    let hip_outer = (0.088 * clear * settings.hips.contact_radius_scale).clamp(0.055, 0.15);
                    let hip_core_r = hip_outer * core_hip;
                    let hip_skin_r = (hip_outer * 0.94).max(hip_core_r);
                    for side in [1.0_f32, -1.0_f32] {
                        let off = Vec3::new(settings.hips.offset[0], settings.hips.offset[1] * side, settings.hips.offset[2]);
                        let c = pp + pelvis_q * (Vec3::new(0.005, side * 0.125, 0.055) + off);
                        out.push(BodySurface {
                            a: c,
                            b: c,
                            ra: hip_core_r,
                            rb: hip_core_r,
                            skin_ra: hip_skin_r,
                            skin_rb: hip_skin_r,
                            skip_side: 0,
                            is_torso: false,
                        });
                    }
                }
            }
            // Breasts (very soft inner core so resting arms still compress naturally).
            if settings.chest.enabled {
                let pec_outer = 0.068 * clear * settings.chest.contact_radius_scale;
                let pec_core = pec_outer * (core * 0.72);
                let pec_skin = (pec_outer * 0.84).max(pec_core);
                for (zi, side) in [(0usize, 1.0_f32), (1usize, -1.0_f32)] {
                    if let Some(p) = j_pos(pal, Some(soft_rig.volumes[zi])) {
                        let off = Vec3::new(settings.chest.offset[0], settings.chest.offset[1] * side, settings.chest.offset[2]);
                        let c = p + chest_q * off;
                        out.push(BodySurface {
                            a: c,
                            b: c,
                            ra: pec_core,
                            rb: pec_core,
                            skin_ra: pec_skin,
                            skin_rb: pec_skin,
                            skip_side: 0,
                            is_torso: false,
                        });
                    }
                }
            }
            // Bilateral glute cheeks.
            if settings.butt.enabled
                && let Some(bp) = j_pos(pal, Some(soft_rig.volumes[2]))
            {
                let butt_outer = 0.088 * clear * settings.butt.contact_radius_scale;
                let butt_core = butt_outer * (core * 0.78);
                let butt_skin = (butt_outer * 0.88).max(butt_core);
                for side in [1.0_f32, -1.0_f32] {
                    let off = Vec3::new(settings.butt.offset[0], settings.butt.offset[1] * side, settings.butt.offset[2]);
                    let c = bp + pelvis_q * (glute_cheek_offset(side, 1.0) + off);
                    out.push(BodySurface {
                        a: c,
                        b: c,
                        ra: butt_core,
                        rb: butt_core,
                        skin_ra: butt_skin,
                        skin_rb: butt_skin,
                        skip_side: 0,
                        is_torso: false,
                    });
                }
            }
            // Cranium (rigid skull).
            if let Some(hc) = j_pos(pal, soft_rig.head) {
                let hr = 0.088 * clear * core_rib;
                let hs = (0.088 * clear * 0.96).max(hr);
                out.push(BodySurface {
                    a: hc,
                    b: hc,
                    ra: hr,
                    rb: hr,
                    skin_ra: hs,
                    skin_rb: hs,
                    skip_side: 0,
                    is_torso: false,
                });
            }
            // Opposite upper arms & forearms (keeps crossed hands/fingers wrapping cleanly around the opposite arm).
            for (side_i, side_f, sh, el, wr) in [(1i8, 1.0_f32, sh_l, el_l, wr_l), (-1i8, -1.0_f32, sh_r, el_r, wr_r)] {
                if let (Some(sa), Some(sb)) = (j_pos(pal, sh), j_pos(pal, el)) {
                    let q = j_rot(pal, sh);
                    let off = q * Vec3::new(
                        settings.upper_arms.offset[0],
                        settings.upper_arms.offset[1] * side_f,
                        settings.upper_arms.offset[2],
                    );
                    let ua_s = arm_s * settings.upper_arms.contact_radius_scale * clear;
                    let ra = 0.044 * ua_s * core_hip;
                    let rb = 0.034 * ua_s * core_hip;
                    let ska = (0.044 * ua_s * 0.94).max(ra);
                    let skb = (0.034 * ua_s * 0.94).max(rb);
                    out.push(BodySurface {
                        a: sa + off,
                        b: sb + off,
                        ra,
                        rb,
                        skin_ra: ska,
                        skin_rb: skb,
                        skip_side: side_i,
                        is_torso: false,
                    });
                }
                if let (Some(ea), Some(eb)) = (j_pos(pal, el), j_pos(pal, wr)) {
                    let fa_s = arm_s * clear;
                    let ra = 0.032 * fa_s * core;
                    let rb = 0.024 * fa_s * core;
                    let ska = (0.032 * fa_s * 0.92).max(ra);
                    let skb = (0.024 * fa_s * 0.92).max(rb);
                    out.push(BodySurface {
                        a: ea,
                        b: eb,
                        ra,
                        rb,
                        skin_ra: ska,
                        skin_rb: skb,
                        skip_side: side_i,
                        is_torso: false,
                    });
                }
            }
            // Thighs (Fit-scaled & offset).
            for (side, hp, kp) in [(1.0_f32, hip_l, knee_l), (-1.0_f32, hip_r, knee_r)] {
                if let (Some(ha), Some(hb)) = (j_pos(pal, hp), j_pos(pal, kp)) {
                    let q = j_rot(pal, hp);
                    let off = q * Vec3::new(settings.thighs.offset[0], settings.thighs.offset[1] * side, settings.thighs.offset[2]);
                    let ra = 0.074 * thigh_s * settings.thighs.contact_radius_scale * clear * core;
                    let rb = 0.054 * thigh_s * settings.thighs.contact_radius_scale * clear * core;
                    let sa = (0.074 * thigh_s * settings.thighs.contact_radius_scale * clear * 0.88).max(ra);
                    let sb = (0.054 * thigh_s * settings.thighs.contact_radius_scale * clear * 0.88).max(rb);
                    out.push(BodySurface {
                        a: ha + off,
                        b: hb + off,
                        ra,
                        rb,
                        skin_ra: sa,
                        skin_rb: sb,
                        skip_side: 0,
                        is_torso: false,
                    });
                }
            }
            // Calves (Fit-scaled & offset).
            for (side, kp, ap) in [(1.0_f32, knee_l, ank_l), (-1.0_f32, knee_r, ank_r)] {
                if let (Some(ka), Some(kb)) = (j_pos(pal, kp), j_pos(pal, ap)) {
                    let q = j_rot(pal, kp);
                    let off = q * Vec3::new(settings.calves.offset[0], settings.calves.offset[1] * side, settings.calves.offset[2]);
                    let ra = 0.052 * thigh_s * settings.calves.contact_radius_scale * clear * core;
                    let rb = 0.034 * thigh_s * settings.calves.contact_radius_scale * clear * core;
                    let sa = (0.052 * thigh_s * settings.calves.contact_radius_scale * clear * 0.88).max(ra);
                    let sb = (0.034 * thigh_s * settings.calves.contact_radius_scale * clear * 0.88).max(rb);
                    out.push(BodySurface {
                        a: ka + off,
                        b: kb + off,
                        ra,
                        rb,
                        skin_ra: sa,
                        skin_rb: sb,
                        skip_side: 0,
                        is_torso: false,
                    });
                }
            }
            out
        };

        let probe_surfaces =
            |surfaces: &[BodySurface], pt: Vec3, probe_r: f32, use_skin: bool, arm_side: i8, torso_only: bool| -> (f32, Vec3) {
                let mut best_pen = 0.0_f32;
                let mut best_push = Vec3::ZERO;
                for s in surfaces {
                    if (torso_only && !s.is_torso) || (s.skip_side != 0 && s.skip_side == arm_side) {
                        continue;
                    }
                let (cl, t) = closest_point_on_segment_t(pt, s.a, s.b);
                let rad = if use_skin {
                    s.skin_ra + (s.skin_rb - s.skin_ra) * t
                } else {
                    s.ra + (s.rb - s.ra) * t
                };
                let diff = pt - cl;
                let d = diff.length();
                let min_d = probe_r + rad;
                if d < min_d && d > 1e-4 && (min_d - d) > best_pen {
                    best_pen = min_d - d;
                    best_push = (diff / d) * best_pen;
                }
            }
            (best_pen, best_push)
        };

        let alpha = if apply_dt <= 1e-5 {
            1.0_f32
        } else {
            (1.0 - (-apply_dt * 18.0).exp()).clamp(0.18, 1.0)
        };

        let apply_rot = |slot_rot: &mut Quat, joint_opt: Option<usize>, target_dq: Quat, pal: &mut [[[f32; 4]; 4]]| {
            let smoothed = slot_rot.slerp(target_dq, alpha).normalize();
            *slot_rot = smoothed;
            if let Some(j) = joint_opt
                && smoothed.angle_between(Quat::IDENTITY) > 1e-4
            {
                rotate_subtree_in_palette(rig, pal, j, smoothed);
            }
        };

        let swing_push = |pivot: Vec3, tip: Vec3, push: Vec3, max_rad: f32| -> Quat {
            let from = (tip - pivot).normalize_or_zero();
            let to = (tip + push - pivot).normalize_or_zero();
            if from.length_squared() < 0.5 || to.length_squared() < 0.5 {
                return Quat::IDENTITY;
            }
            let dq = Quat::from_rotation_arc(from, to);
            let (axis, angle) = dq.to_axis_angle();
            let clamped = (angle * str_g).min(max_rad);
            if clamped < 1e-4 || axis.length_squared() < 0.5 {
                Quat::IDENTITY
            } else {
                Quat::from_axis_angle(axis, clamped)
            }
        };

        let surfaces = build_body_surfaces(palette);

        // 1. Upper arms vs Ribcage & Torso core (mShoulderLeft / mShoulderRight)
        for (slot, arm_side, sh, el) in [(0usize, 1i8, sh_l, el_l), (1usize, -1i8, sh_r, el_r)] {
            let mut dq = Quat::IDENTITY;
            if let (Some(p_sh), Some(p_el)) = (j_pos(palette, sh), j_pos(palette, el)) {
                let mut best_pen = 0.0_f32;
                let mut best_push = Vec3::ZERO;
                let mut best_pt = p_sh.lerp(p_el, 0.62);
                for (t_s, r_s) in [(0.55_f32, r_uarm), (0.85_f32, r_uarm * 0.88)] {
                    let pt = p_sh.lerp(p_el, t_s);
                    let (pen, push) = probe_surfaces(&surfaces, pt, r_s, false, arm_side, true);
                    if pen > best_pen {
                        best_pen = pen;
                        best_push = push;
                        best_pt = pt;
                    }
                }
                if best_pen > 1e-4 {
                    dq = swing_push(p_sh, best_pt, best_push, 0.66);
                }
            }
            apply_rot(&mut self.anticlip_rots[slot], sh, dq, palette);
        }

        // 2. Forearms, Wrists & Palms vs Ribcage, Belly, Hips, Opposite Arm, Breasts, Butt, Head & Thighs
        let arm_surfaces = build_body_surfaces(palette);
        for (slot, arm_side, el, wr, tip) in [
            (2usize, 1i8, el_l, wr_l, soft_rig.left_hand_tip),
            (3usize, -1i8, el_r, wr_r, soft_rig.right_hand_tip),
        ] {
            let mut dq = Quat::IDENTITY;
            if let (Some(p_el), Some(p_wr)) = (j_pos(palette, el), j_pos(palette, wr)) {
                let palm_p = j_pos(palette, tip)
                    .map(|pt| p_wr.lerp(pt, 0.55))
                    .unwrap_or_else(|| p_wr + (p_wr - p_el).normalize_or_zero() * 0.042);
                let samples = [
                    (p_el.lerp(p_wr, 0.38), r_farm),
                    (p_el.lerp(p_wr, 0.72), r_farm * 0.90),
                    (p_wr, r_wrist),
                    (palm_p, r_palm),
                ];
                let mut best_pen = 0.0_f32;
                let mut best_push = Vec3::ZERO;
                let mut best_pt = samples[1].0;
                for (pt, rad) in samples {
                    let (pen, push) = probe_surfaces(&arm_surfaces, pt, rad, false, arm_side, false);
                    if pen > best_pen {
                        best_pen = pen;
                        best_push = push;
                        best_pt = pt;
                    }
                }
                if best_pen > 1e-4 {
                    dq = swing_push(p_el, best_pt, best_push, 0.78);
                }
            }
            apply_rot(&mut self.anticlip_rots[slot], el, dq, palette);
        }

        // 3. Thigh vs Thigh separation (mHipLeft / mHipRight)
        let mut hip_dq_l = Quat::IDENTITY;
        let mut hip_dq_r = Quat::IDENTITY;
        if let (Some(hl), Some(kl), Some(hr), Some(kr)) = (
            j_pos(palette, hip_l),
            j_pos(palette, knee_l),
            j_pos(palette, hip_r),
            j_pos(palette, knee_r),
        ) {
            let ml = hl.lerp(kl, 0.58);
            let mr = hr.lerp(kr, 0.58);
            let diff = ml - mr;
            let dist = diff.length();
            let min_d = 2.0 * r_thigh;
            if dist < min_d && dist > 1e-4 {
                let half = (diff / dist) * (0.5 * (min_d - dist));
                hip_dq_l = swing_push(hl, ml, half, 0.38);
                hip_dq_r = swing_push(hr, mr, -half, 0.38);
            }
        }
        apply_rot(&mut self.anticlip_rots[4], hip_l, hip_dq_l, palette);
        apply_rot(&mut self.anticlip_rots[5], hip_r, hip_dq_r, palette);

        // 4. Kneeling / Deep-Squat Thigh vs Calf flexion relief.
        // When opening the knee would push the ankle/foot downward into the ground, keep the
        // knee, shin, ankle & foot planted and instead pivot the thigh upward + lift the upper body.
        let mut hip_lift_sum = Vec3::ZERO;
        let mut hip_lift_count = 0usize;
        let mut lifted_hips = [None, None];
        for (leg_i, (slot, hip, knee, ank)) in [(6usize, hip_l, knee_l, ank_l), (7usize, hip_r, knee_r, ank_r)]
            .into_iter()
            .enumerate()
        {
            let mut dq = Quat::IDENTITY;
            if let (Some(ph), Some(pk), Some(pa)) = (j_pos(palette, hip), j_pos(palette, knee), j_pos(palette, ank)) {
                let thigh_v = (ph - pk).normalize_or_zero();
                let calf_v = (pa - pk).normalize_or_zero();
                let seg_len = 0.5 * (ph.distance(pk) + pk.distance(pa)).max(0.20);
                if thigh_v.length_squared() > 0.5 && calf_v.length_squared() > 0.5 {
                    let cur_ang = thigh_v.dot(calf_v).clamp(-1.0, 1.0).acos();
                    let min_ang = (((r_thigh + r_calf) / (seg_len * 0.55)).atan()).clamp(0.38, 0.85);
                    if cur_ang < min_ang {
                        let axis = thigh_v.cross(calf_v).normalize_or_zero();
                        if axis.length_squared() > 0.5 {
                            let add = ((min_ang - cur_ang) * str_g).min(0.62);
                            dq = Quat::from_axis_angle(axis, add);
                        }
                    }
                }
            }

            let smoothed = self.anticlip_rots[slot].slerp(dq, alpha).normalize();
            self.anticlip_rots[slot] = smoothed;
            if smoothed.angle_between(Quat::IDENTITY) > 1e-4
                && let (Some(h_j), Some(k_j), Some(ph), Some(pk), Some(pa)) =
                    (hip, knee, j_pos(palette, hip), j_pos(palette, knee), j_pos(palette, ank))
            {
                let pushed_ank_z = (pk + smoothed * (pa - pk)).z;
                if pushed_ank_z < pa.z - 0.001 {
                    // Ground-anchored kneel/squat: keep knee/shin/foot planted and lift thigh + upper body.
                    let inv_dq = smoothed.inverse();
                    let delta_hip = (pk + inv_dq * (ph - pk)) - ph;
                    rotate_subtree_except_in_palette(rig, palette, h_j, k_j, pk, inv_dq);
                    hip_lift_sum += delta_hip;
                    hip_lift_count += 1;
                    lifted_hips[leg_i] = Some(h_j);
                } else {
                    rotate_subtree_in_palette(rig, palette, k_j, smoothed);
                }
            }
        }

        if hip_lift_count > 0 {
            let lift = hip_lift_sum / (hip_lift_count as f32);
            translate_palette_except_subtrees(rig, palette, &lifted_hips, lift);
        }

        // 5. Low-mass Wrist/Palm & Bento Finger surface conformity against post-pose body contours.
        let post_surfaces = build_body_surfaces(palette);
        let r_knuckle = 0.015 * clear;
        let r_finger = 0.008 * clear;
        for (side, (arm_side, el, wr)) in [(1i8, el_l, wr_l), (-1i8, el_r, wr_r)].into_iter().enumerate() {
            // 5a. Gentle wrist tilt when palm/knuckles press past the resting skin contour.
            let mut wr_dq = Quat::IDENTITY;
            if let Some(p_wr) = j_pos(palette, wr) {
                let mut best_pen = 0.0_f32;
                let mut best_push = Vec3::ZERO;
                let mut best_pt = p_wr;
                let knuckle_joints = [
                    soft_rig.hand_fingers[side][1][0],
                    soft_rig.hand_fingers[side][2][0],
                    soft_rig.hand_fingers[side][4][0],
                ];
                let mut tested_any = false;
                for kj in knuckle_joints.into_iter().flatten() {
                    if let Some(pk) = j_pos(palette, Some(kj)) {
                        tested_any = true;
                        let (pen, push) = probe_surfaces(&post_surfaces, pk, r_knuckle, true, arm_side, false);
                        if pen > best_pen {
                            best_pen = pen;
                            best_push = push;
                            best_pt = pk;
                        }
                    }
                }
                if !tested_any
                    && let Some(p_el) = j_pos(palette, el)
                {
                    let pk = p_wr + (p_wr - p_el).normalize_or_zero() * 0.055;
                    let (pen, push) = probe_surfaces(&post_surfaces, pk, r_knuckle, true, arm_side, false);
                    if pen > best_pen {
                        best_pen = pen;
                        best_push = push;
                        best_pt = pk;
                    }
                }
                if best_pen > 1e-4 {
                    wr_dq = swing_push(p_wr, best_pt, best_push, 0.52);
                }
            }
            apply_rot(&mut self.anticlip_hand_rots[side], wr, wr_dq, palette);

            // 5b. Sequential proximal-to-distal Bento finger conformity so fingers lay flat on skin.
            let hand_fallback_dir = j_pos(palette, el)
                .zip(j_pos(palette, wr))
                .map(|(pe, pw)| (pw - pe).normalize_or_zero())
                .unwrap_or(Vec3::NEG_Z);
            for f in 0..5 {
                let chain = soft_rig.hand_fingers[side][f];
                for seg in 0..3 {
                    let slot = 2 + side * 15 + f * 3 + seg;
                    let mut f_dq = Quat::IDENTITY;
                    if let Some(ja) = chain[seg]
                        && let Some(pa) = j_pos(palette, Some(ja))
                    {
                        let pb = if seg < 2 {
                            j_pos(palette, chain[seg + 1])
                        } else {
                            let prev_p = j_pos(palette, chain[1]).or_else(|| j_pos(palette, wr));
                            let dir = prev_p
                                .map(|pp| (pa - pp).normalize_or_zero())
                                .filter(|v| v.length_squared() > 0.25)
                                .unwrap_or(hand_fallback_dir);
                            Some(pa + dir * 0.024)
                        };
                        if let Some(pb) = pb
                            && pa.distance_squared(pb) > 1e-6
                        {
                            let mid = pa.lerp(pb, 0.60);
                            let (pen_b, push_b) = probe_surfaces(&post_surfaces, pb, r_finger, true, arm_side, false);
                            let (pen_m, push_m) = probe_surfaces(&post_surfaces, mid, r_finger, true, arm_side, false);
                            let (best_pen, best_push, best_pt) = if pen_b >= pen_m {
                                (pen_b, push_b, pb)
                            } else {
                                (pen_m, push_m, mid)
                            };
                            if best_pen > 1e-4 {
                                f_dq = swing_push(pa, best_pt, best_push, 0.72);
                            }
                        }
                    }
                    apply_rot(&mut self.anticlip_hand_rots[slot], chain[seg], f_dq, palette);
                }
            }
        }

        // Refresh own-limb colliders so the soft-tissue flesh solver sees the de-clipped bone pose,
        // while preserving kinetic endpoint velocities stamped during update() for slaps & ripples.
        if settings.self_collisions {
            let prev = self.colliders;
            let mut refreshed = extract_colliders(
                palette,
                soft_rig,
                settings.collision_clearance,
                settings.arm_collider_scale,
                settings.thigh_collider_scale,
                settings.collider_hinge_trim,
                [
                    settings.upper_arms.offset,
                    settings.thighs.offset,
                    settings.calves.offset,
                ],
            );
            let copy_vel = |dst: &mut [Option<LimbCapsule>], src: &[Option<LimbCapsule>]| {
                for (d_opt, s_opt) in dst.iter_mut().zip(src.iter()) {
                    if let (Some(d), Some(s)) = (d_opt.as_mut(), s_opt.as_ref()) {
                        d.vel_a = s.vel_a;
                        d.vel_b = s.vel_b;
                    }
                }
            };
            copy_vel(&mut refreshed.upper, &prev.upper);
            copy_vel(&mut refreshed.thighs, &prev.thighs);
            copy_vel(&mut refreshed.calves, &prev.calves);
            copy_vel(std::slice::from_mut(&mut refreshed.torso), std::slice::from_ref(&prev.torso));
            copy_vel(&mut refreshed.fingers, &prev.fingers);
            self.colliders = refreshed;
        } else {
            self.colliders = BodyColliders::default();
        }
    }
}

pub(super) fn rotate_subtree_in_palette(rig: &Rig, palette: &mut [[[f32; 4]; 4]], root_joint: usize, dq: Quat) {
    let Some(root_m) = palette.get(root_joint) else {
        return;
    };
    let pivot = Vec3::from_slice(&root_m[3][..3]);
    if !pivot.is_finite() {
        return;
    }
    let delta = Mat4::from_translation(pivot) * Mat4::from_quat(dq) * Mat4::from_translation(-pivot);
    let len = palette.len().min(rig.parent.len());
    for j in 0..len {
        let mut cur = Some(j);
        let mut inside = false;
        let mut hops = 0usize;
        while let Some(idx) = cur {
            if idx == root_joint {
                inside = true;
                break;
            }
            hops += 1;
            if hops > 64 {
                break;
            }
            cur = rig.parent.get(idx).copied().flatten();
        }
        if inside {
            let m = delta * Mat4::from_cols_array_2d(&palette[j]);
            palette[j] = m.to_cols_array_2d();
        }
    }
}

pub(super) fn is_descendant_of(rig: &Rig, joint: usize, ancestor: usize) -> bool {
    let mut cur = Some(joint);
    let mut hops = 0usize;
    while let Some(idx) = cur {
        if idx == ancestor {
            return true;
        }
        hops += 1;
        if hops > 64 {
            break;
        }
        cur = rig.parent.get(idx).copied().flatten();
    }
    false
}

/// Rotate `root_joint` and its descendants around `pivot` by `dq`, excluding `excluded_joint` and its descendants.
pub(super) fn rotate_subtree_except_in_palette(
    rig: &Rig,
    palette: &mut [[[f32; 4]; 4]],
    root_joint: usize,
    excluded_joint: usize,
    pivot: Vec3,
    dq: Quat,
) {
    if !pivot.is_finite() {
        return;
    }
    let delta = Mat4::from_translation(pivot) * Mat4::from_quat(dq) * Mat4::from_translation(-pivot);
    let len = palette.len().min(rig.parent.len());
    for j in 0..len {
        if is_descendant_of(rig, j, root_joint) && !is_descendant_of(rig, j, excluded_joint) {
            let m = delta * Mat4::from_cols_array_2d(&palette[j]);
            palette[j] = m.to_cols_array_2d();
        }
    }
}

/// Translate all joints in `palette` by `offset`, except those inside `excluded_roots` subtrees.
pub(super) fn translate_palette_except_subtrees(rig: &Rig, palette: &mut [[[f32; 4]; 4]], excluded_roots: &[Option<usize>], offset: Vec3) {
    if !offset.is_finite() || offset.length_squared() < 1e-12 {
        return;
    }
    let len = palette.len().min(rig.parent.len());
    for j in 0..len {
        if excluded_roots.iter().flatten().any(|&r| is_descendant_of(rig, j, r)) {
            continue;
        }
        palette[j][3][0] += offset.x;
        palette[j][3][1] += offset.y;
        palette[j][3][2] += offset.z;
    }
}
