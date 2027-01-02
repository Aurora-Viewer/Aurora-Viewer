// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Zero-rest-drift facial and cartilage solver (cheeks, lips, lip-to-lip press, nose, and ears).

use super::*;

impl SoftTissueState {
    pub(super) fn interpolated_face_disp(&self, fz: usize) -> Vec3 {
        let z = &self.face[fz];
        if !z.active {
            return Vec3::ZERO;
        }
        z.prev_disp.lerp(z.disp, self.face_alpha)
    }

    pub(super) fn step_face_update(
        &mut self,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        sample: &FrameSample,
        palette: &[[[f32; 4]; 4]],
        t: f64,
    ) {
        let Some((anchors_skel, rots_skel, geom, _)) = sample_face_geometry(palette, soft_rig) else {
            self.face_initialized = false;
            return;
        };
        let Some(chest_m) = palette.get(soft_rig.parents[0]) else {
            return;
        };
        let (_, chest_rot_s, chest_pos_s) = Mat4::from_cols_array_2d(chest_m).to_scale_rotation_translation();
        let root_rot = (sample.parents[0].1 * chest_rot_s.normalize().inverse()).normalize();
        let root_pos = sample.parents[0].0 - root_rot * chest_pos_s;

        let mut anchors_w = [Vec3::ZERO; FACE_ZONES];
        let mut rots_w = [Quat::IDENTITY; FACE_ZONES];
        for fz in 0..FACE_ZONES {
            anchors_w[fz] = root_pos + root_rot * anchors_skel[fz];
            rots_w[fz] = (root_rot * rots_skel[fz]).normalize();
        }

        let mats = build_face_materials(settings, &geom);
        for fz in 0..FACE_ZONES {
            if !mats[fz].enabled {
                self.face[fz] = ZoneOscillator::default();
            } else if !self.face[fz].active {
                // Strictly zero rest drift: gravity is 0.0 on all facial & cartilage zones.
                self.face[fz] = ZoneOscillator {
                    active: true,
                    ..ZoneOscillator::default()
                };
            }
        }

        if !self.face_initialized || t <= self.face_last_t || (t - self.face_last_t) > MAX_GAP {
            self.face_initialized = true;
            self.face_prev_anchors = anchors_w;
            self.face_step_anchors = anchors_w;
            self.face_prev_rots = rots_w;
            self.face_sim_t = t;
            self.face_last_t = t;
            self.face_alpha = 1.0;
            return;
        }

        let dt = (t - self.face_last_t).max(1e-6);
        let h = f64::from(STEP);
        let h_f32 = STEP;
        while self.face_sim_t + h <= t {
            self.face_sim_t += h;
            let f = ((self.face_sim_t - self.face_last_t) / dt).clamp(0.0, 1.0) as f32;
            for fz in 0..FACE_ZONES {
                let a = self.face_prev_anchors[fz].lerp(anchors_w[fz], f);
                let disp_w = a - self.face_step_anchors[fz];
                self.face_step_anchors[fz] = a;
                if mats[fz].enabled {
                    let r = self.face_prev_rots[fz].slerp(rots_w[fz], f);
                    step_zone(
                        &mut self.face[fz],
                        Zone::Belly,
                        &mats[fz],
                        settings,
                        self.submersion,
                        r,
                        disp_w,
                        h_f32,
                    );
                }
            }
        }
        self.face_prev_anchors = anchors_w;
        self.face_prev_rots = rots_w;
        self.face_last_t = t;
        self.face_alpha = ((t - self.face_sim_t) / h).clamp(0.0, 1.0) as f32;
    }

    pub(super) fn apply_face_zones(&mut self, soft_rig: &SoftTissueRig, settings: &SoftTissueSettings, palette: &[[[f32; 4]; 4]], apply_dt: f32) {
        self.face_valid_mask = 0;
        self.face_preview_valid = false;
        let Some((mut anchors_skel, rots_skel, mut geom, mut shields)) = sample_face_geometry(palette, soft_rig) else {
            self.lip_prev_press = 0.0;
            return;
        };
        // Apply per-zone X/Y/Z offsets once across all 6 facial slots (0/1 Cheeks, 2 Lips, 3 Nose, 4/5 Ears)
        // and cache preview geometry so Fit indicators stay live even if an individual part is toggled off.
        for fz in 0..FACE_ZONES {
            let f_off = match fz {
                0 => Vec3::new(settings.cheeks.offset[0], settings.cheeks.offset[1], settings.cheeks.offset[2]),
                1 => Vec3::new(settings.cheeks.offset[0], -settings.cheeks.offset[1], settings.cheeks.offset[2]),
                2 => Vec3::new(settings.lips.offset[0], settings.lips.offset[1], settings.lips.offset[2]),
                3 => Vec3::new(settings.nose.offset[0], settings.nose.offset[1], settings.nose.offset[2]),
                4 => Vec3::new(settings.ears.offset[0], settings.ears.offset[1], settings.ears.offset[2]),
                _ => Vec3::new(settings.ears.offset[0], -settings.ears.offset[1], settings.ears.offset[2]),
            };
            let f_off_skel = rots_skel[fz] * f_off;
            anchors_skel[fz] += f_off_skel;
            geom[fz].pa_skel += f_off_skel;
            // Ears (4, 5) store a unit direction axis in pb_skel, not an endpoint.
            if fz < 4 {
                geom[fz].pb_skel += f_off_skel;
            }
            self.face_preview[fz] = geom[fz];
        }
        self.face_preview_valid = true;
        if !settings.face_enabled {
            self.lip_prev_press = 0.0;
            return;
        }
        let mats = build_face_materials(settings, &geom);

        // Calibrate neutral upper<->lower lip distance once so neutral rest closure = 0.000 mm.
        let cur_lip_gap = (
            soft_rig.lip_upper_center.and_then(|j| palette.get(j)),
            soft_rig.lip_lower_center.and_then(|j| palette.get(j)),
        );
        let lip_gap_opt = match cur_lip_gap {
            (Some(um), Some(lm)) => {
                let up = Vec3::from_slice(&um[3][..3]);
                let lp = Vec3::from_slice(&lm[3][..3]);
                if up.is_finite() && lp.is_finite() {
                    Some(up.distance(lp))
                } else {
                    None
                }
            }
            _ => None,
        };
        if self.lip_neutral_gap.is_none()
            && let Some(g) = lip_gap_opt
        {
            self.lip_neutral_gap = Some(g.clamp(0.010, 0.038));
        }

        let mut lip_external_squish = 0.0_f32;
        for fz in 0..FACE_ZONES {
            if !self.face[fz].active || !mats[fz].enabled || (self.locked_zones & (1u32 << (12 + fz))) != 0 {
                continue;
            }
            let base_d = self.interpolated_face_disp(fz);
            let p_rot = rots_skel[fz];
            let (raw_pushed, raw_squish) = if settings.collisions_enabled {
                resolve_face_zone_collisions(
                    fz,
                    base_d,
                    anchors_skel[fz],
                    p_rot,
                    &self.colliders,
                    &self.external_capsules,
                    &self.world_planes,
                    geom[fz].contact_r * settings.collision_clearance * face_zone_tuning(fz, settings).contact_radius_scale,
                    &mats[fz],
                    settings,
                )
            } else {
                (base_d, 0.0)
            };

            let raw_c = raw_pushed - base_d;
            let c_delta = smooth_contact_vec(self.face[fz].contact_disp, raw_c, apply_dt);
            let pushed = base_d + c_delta;
            let squish = smooth_contact_scalar(self.face_prev_squish[fz], raw_squish, apply_dt);
            self.face[fz].contact_disp = c_delta;
            self.face_prev_squish[fz] = squish;
            if fz == 2 {
                lip_external_squish = squish;
            }

            geom[fz].disp_skel = p_rot * pushed;
            geom[fz].squish = squish;
            geom[fz].parent_rot = p_rot;
            self.face_gpu[fz] = geom[fz];
            self.face_valid_mask |= 1u32 << fz;
        }

        // Neutral-calibrated mutual lip-to-lip press (0.000 mm at rest).
        let raw_lip_press = if (self.face_valid_mask & 4) != 0 && settings.lip_press_enabled {
            let own_press = match (self.lip_neutral_gap, lip_gap_opt) {
                (Some(neutral), Some(cur)) => {
                    let engage = neutral * (0.78 + 0.22 * settings.lip_press_margin);
                    if cur < engage {
                        ((engage - cur) / (neutral * 0.42).max(0.005)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            (own_press + lip_external_squish * 0.35).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let lip_press = smooth_contact_scalar(self.lip_prev_press, raw_lip_press, apply_dt);
        self.lip_prev_press = lip_press;
        let lip_drive = (settings.intensity * settings.lips.strength).max(0.0);
        let lip_over = if lip_drive <= 1.0 {
            lip_drive
        } else {
            (1.0 + (lip_drive - 1.0).powf(0.90) * 0.65).min(3.5)
        };
        shields.lip_press = lip_press;
        shields.lip_puff = (settings.lip_press_strength * lip_over).clamp(0.0, 6.0);
        shields.eye_rad = (shields.eye_rad * settings.face_eye_shield_scale).clamp(0.015, 0.055);
        self.face_shields = shields;
    }
}

pub(super) fn face_zone_tuning(fz: usize, settings: &SoftTissueSettings) -> ZoneTuning {
    match fz {
        0 | 1 => settings.cheeks,
        2 => settings.lips,
        3 => settings.nose,
        _ => settings.ears,
    }
}

pub(super) fn sample_face_geometry(
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
) -> Option<([Vec3; FACE_ZONES], [Quat; FACE_ZONES], [FaceGpuZone; FACE_ZONES], FaceGpuShields)> {
    let head_j = soft_rig.head?;
    let hm = palette.get(head_j)?;
    let (_, h_rot_raw, h_pos) = Mat4::from_cols_array_2d(hm).to_scale_rotation_translation();
    if !h_pos.is_finite() {
        return None;
    }
    let h_rot = h_rot_raw.normalize();
    let h_fwd = (h_rot * Vec3::X).normalize_or(Vec3::X);
    let h_left = (h_rot * Vec3::Y).normalize_or(Vec3::Y);
    let h_up = (h_rot * Vec3::Z).normalize_or(Vec3::Z);

    let jpos = |opt: Option<usize>| -> Option<Vec3> {
        let m = palette.get(opt?)?;
        let p = Vec3::from_slice(&m[3][..3]);
        p.is_finite().then_some(p)
    };

    // Orbital & skull shields (strict eye/skull protection)
    let eye_l = jpos(soft_rig.eye_alt_left)
        .or_else(|| jpos(soft_rig.eye_left))
        .unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.095, 0.032, 0.079));
    let eye_r = jpos(soft_rig.eye_alt_right)
        .or_else(|| jpos(soft_rig.eye_right))
        .unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.095, -0.032, 0.079));
    let eye_sep = eye_l.distance(eye_r).clamp(0.044, 0.095);
    let eye_rad = (eye_sep * 0.38).clamp(0.021, 0.032);

    let skull_p = jpos(soft_rig.skull).unwrap_or_else(|| h_pos + h_up * 0.08);
    let skull_c = h_pos.lerp(skull_p, 0.45) + h_fwd * 0.008;
    let skull_r = (eye_sep * 1.15).clamp(0.068, 0.095);
    let jaw_p = jpos(soft_rig.jaw).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.032, 0.0, 0.012));

    // Cheeks (L & R): centered cleanly below the orbital rim over the buccal pad.
    let cheek_l = match (jpos(soft_rig.cheek_upper_left), jpos(soft_rig.cheek_lower_left)) {
        (Some(u), Some(l)) => u.lerp(l, 0.58),
        (Some(u), None) => u - h_up * 0.012,
        (None, Some(l)) => l,
        (None, None) => h_pos + h_rot * Vec3::new(0.082, 0.046, 0.034),
    };
    let cheek_r = match (jpos(soft_rig.cheek_upper_right), jpos(soft_rig.cheek_lower_right)) {
        (Some(u), Some(l)) => u.lerp(l, 0.58),
        (Some(u), None) => u - h_up * 0.012,
        (None, Some(l)) => l,
        (None, None) => h_pos + h_rot * Vec3::new(0.082, -0.046, 0.034),
    };
    let cheek_bone_l = jaw_p.lerp(cheek_l, 0.45);
    let cheek_bone_r = jaw_p.lerp(cheek_r, 0.45);

    // Lips: corners + upper/lower seal plane
    let lip_u = jpos(soft_rig.lip_upper_center).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.104, 0.0, 0.018));
    let lip_l = jpos(soft_rig.lip_lower_center).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.102, 0.0, 0.002));
    let lip_mid = 0.5 * (lip_u + lip_l);
    let lip_up = (lip_u - lip_l).normalize_or(h_up);
    let lip_cl = jpos(soft_rig.lip_corner_left).unwrap_or_else(|| lip_mid + h_left * 0.024 - h_fwd * 0.008);
    let lip_cr = jpos(soft_rig.lip_corner_right).unwrap_or_else(|| lip_mid - h_left * 0.024 - h_fwd * 0.008);
    let lip_half_w = (lip_cl.distance(lip_cr) * 0.5).clamp(0.016, 0.042);

    // Nose: rigid upper bridge anchor -> base -> elastic tip
    let nose_bridge = jpos(soft_rig.nose_bridge).unwrap_or_else(|| 0.5 * (eye_l + eye_r));
    let nose_base = jpos(soft_rig.nose_base).unwrap_or_else(|| nose_bridge - h_up * 0.034 + h_fwd * 0.012);
    let nose_tip = jpos(soft_rig.nose_center).unwrap_or_else(|| nose_base + h_fwd * 0.022);
    let nose_out = (nose_tip - nose_base).normalize_or(h_fwd);

    // Ears (L & R): cantilevered beam root -> axis (adapts to human & long elven/fantasy ears)
    let make_ear = |e1: Option<usize>, e2: Option<usize>, side: f32| -> (Vec3, Vec3, f32, Vec3) {
        let root = jpos(e1).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.012, side * 0.078, 0.058));
        let tip = jpos(e2).unwrap_or_else(|| root + h_rot * Vec3::new(-0.016, side * 0.032, 0.010));
        let vec = tip - root;
        let len = vec.length().clamp(0.028, 0.140);
        let axis = vec.normalize_or((h_left * side - h_fwd * 0.35 + h_up * 0.25).normalize());
        let out_d = (h_left * side).normalize();
        (root, axis, len, out_d)
    };
    let (el_root, el_axis, el_len, el_out) = make_ear(soft_rig.ear1_left, soft_rig.ear2_left, 1.0);
    let (er_root, er_axis, er_len, er_out) = make_ear(soft_rig.ear1_right, soft_rig.ear2_right, -1.0);

    let anchors = [
        cheek_l,
        cheek_r,
        lip_mid,
        nose_tip,
        el_root + el_axis * (el_len * 0.75),
        er_root + er_axis * (er_len * 0.75),
    ];
    let rots = [h_rot; FACE_ZONES];
    let geom = [
        FaceGpuZone {
            pa_skel: cheek_l,
            pb_skel: cheek_bone_l,
            radius: 0.034,
            contact_r: 0.032,
            out_dir_skel: (cheek_l - cheek_bone_l).normalize_or((h_fwd * 0.65 + h_left * 0.75).normalize()),
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: cheek_r,
            pb_skel: cheek_bone_r,
            radius: 0.034,
            contact_r: 0.032,
            out_dir_skel: (cheek_r - cheek_bone_r).normalize_or((h_fwd * 0.65 - h_left * 0.75).normalize()),
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: lip_cl,
            pb_skel: lip_cr,
            radius: 0.017,
            contact_r: 0.018,
            out_dir_skel: h_fwd,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: nose_base,
            pb_skel: nose_tip,
            radius: 0.016,
            contact_r: 0.016,
            out_dir_skel: nose_out,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: el_root,
            pb_skel: el_axis,
            radius: el_len,
            contact_r: 0.022,
            out_dir_skel: el_out,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: er_root,
            pb_skel: er_axis,
            radius: er_len,
            contact_r: 0.022,
            out_dir_skel: er_out,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
    ];
    let shields = FaceGpuShields {
        eye_l,
        eye_r,
        eye_rad,
        skull_c,
        skull_r,
        head_fwd: h_fwd,
        head_up: h_up,
        lip_mid,
        lip_up,
        lip_half_w,
        lip_press: 0.0,
        lip_puff: 1.0,
    };
    Some((anchors, rots, geom, shields))
}

pub(super) fn build_face_materials(settings: &SoftTissueSettings, geom: &[FaceGpuZone; FACE_ZONES]) -> [ZoneMaterial; FACE_ZONES] {
    let mut out = [ZoneMaterial::default(); FACE_ZONES];
    if !settings.face_enabled {
        return out;
    }
    for fz in 0..FACE_ZONES {
        let tuning = face_zone_tuning(fz, settings);
        if !tuning.enabled || settings.intensity <= 0.0 {
            continue;
        }
        let drive = (settings.intensity * tuning.strength).max(0.0);
        // Zero gravity across all facial & cartilage zones -> exact 0.000 mm identity preservation at rest.
        // At default drive == 1.0, amplitude and gain remain at their subtle baseline values;
        // dialing strength/intensity above 1.0 unlocks generous expressive headroom.
        let (base_amp, max_amp_cap, base_omega2, base_damp, base_gain, over_gain_add, max_gain_cap) = match fz {
            0 | 1 => (0.0075_f32, 0.068_f32, 260.0_f32, 14.5_f32, 0.16_f32, 0.22_f32, 9.0_f32), // Cheeks
            2 => (0.0055_f32, 0.044_f32, 420.0_f32, 19.0_f32, 0.03_f32, 0.12_f32, 6.0_f32),     // Lips
            3 => (0.0060_f32, 0.048_f32, 950.0_f32, 26.0_f32, 0.015_f32, 0.11_f32, 6.0_f32),    // Nose
            _ => {
                // Ears: scales gracefully for short human vs. long elven/fantasy ears.
                let len_scale = (geom[fz].radius / 0.035).clamp(0.85, 2.4);
                (
                    0.012 * len_scale,
                    (0.095 * len_scale.sqrt()).min(0.16),
                    (680.0 / len_scale.sqrt()).clamp(260.0, 900.0),
                    17.5_f32,
                    0.24 * len_scale.sqrt(),
                    0.28 * len_scale.sqrt(),
                    11.0_f32,
                )
            }
        };
        let amp_scale = if drive <= 1.0 { drive } else { drive.powf(1.25) };
        let amp = (base_amp * amp_scale).clamp(0.0, max_amp_cap);
        let over = (drive - 1.0).max(0.0);
        let gain_val = if drive <= 1.0 {
            base_gain * drive
        } else {
            base_gain * (1.0 + over * 2.2 + over * over * 0.45) + over * over_gain_add
        }
        .clamp(0.0, max_gain_cap);
        let omega2 = (base_omega2 * settings.stiffness * tuning.stiffness).clamp(60.0, MAX_OMEGA2);
        let damp = (base_damp * settings.damping * tuning.damping).clamp(4.0, 48.0);
        out[fz] = ZoneMaterial {
            enabled: amp > 1e-5,
            omega2: Vec3::splat(omega2),
            damping_rate: Vec3::splat(damp),
            gain: Vec3::splat(gain_val),
            drag: 0.15,
            gravity: -1.0,
            max_amp: Vec3::splat(amp),
            ref_radius: geom[fz].radius,
            contact_radius: geom[fz].contact_r,
        };
    }
    out
}

pub(super) fn resolve_face_zone_collisions(
    fz: usize,
    mut disp: Vec3,
    rest_center_skel: Vec3,
    parent_rot: Quat,
    colliders: &BodyColliders,
    external_capsules: &[LimbCapsule],
    world_planes: &[ContactPlane],
    contact_radius: f32,
    mat: &ZoneMaterial,
    settings: &SoftTissueSettings,
) -> (Vec3, f32) {
    let inv_rot = parent_rot.inverse();
    let soft = settings.collision_softness;
    let deform = settings.collision_deform;
    let drive = (settings.intensity * face_zone_tuning(fz, settings).strength).max(0.0);
    let contact_boost = if drive <= 1.0 {
        1.0
    } else {
        (1.0 + (drive - 1.0).powf(0.85) * 0.45).min(2.2)
    };
    let bone_floor = (contact_radius
        * match fz {
            0 | 1 => 0.44, // Cheekbone / maxilla floor
            2 => 0.40,     // Rigid dental arch (teeth) floor
            3 => 0.36,     // Septal cartilage floor
            _ => 0.55,     // Cantilevered ear cartilage
        }
        * (0.65 + 0.35 * contact_boost))
        .min(contact_radius * 0.82);
    let fat_band = bone_floor * 0.45;
    let compress = |raw_pen: f32| -> (f32, f32) {
        let s1 = raw_pen.min(fat_band);
        let p1 = s1 * 0.88;
        let rem = (raw_pen - fat_band).max(0.0);
        let room = (bone_floor - p1).max(1e-4);
        let p2 = room * (1.0 - (-0.85 * rem / (room * 1.45)).exp());
        let depth = (p1 + p2).min(bone_floor);
        (depth, (raw_pen - depth).max(0.0))
    };

    let mut squish = 0.0_f32;
    let mut apply_cap = |cap: LimbCapsule, weight: f32| {
        let cur = rest_center_skel + parent_rot * disp;
        let (cl, t) = closest_point_on_segment_t(cur, cap.a, cap.b);
        let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
        let diff = cur - cl;
        let dist = diff.length();
        let min_d = contact_radius + cap_r;
        if dist < min_d && dist > 1e-5 {
            let n_skel = diff / dist;
            let n_local = (inv_rot * n_skel).normalize_or_zero();
            let (depth, overflow) = compress((min_d - dist) * weight);
            disp += n_local * (depth * (0.45 + 0.30 * (1.0 - soft)));
            squish = (squish + ((depth + overflow * 1.25) / contact_radius.max(0.015)) * 0.85 * deform * contact_boost).min(2.4);
        }
    };

    // Own forearms, palms & precision fingertips can touch cheeks, lips, nose, and ears.
    for cap in colliders.upper[2..].iter().flatten().chain(colliders.fingers.iter().flatten()) {
        apply_cap(*cap, 0.85);
    }
    for cap in external_capsules {
        apply_cap(*cap, 0.90);
    }

    let target_zone = (12 + fz) as u8;
    for plane in world_planes {
        if plane.zone != target_zone {
            continue;
        }
        let cur = rest_center_skel + parent_rot * disp;
        let sd = (cur - plane.point).dot(plane.normal);
        if sd < contact_radius {
            let (depth, overflow) = compress(contact_radius - sd);
            let n_local = (inv_rot * plane.normal).normalize_or_zero();
            disp += n_local * (depth * (0.55 + 0.25 * (1.0 - soft)));
            squish = (squish + ((depth + overflow * 1.35) / contact_radius.max(0.015)) * 1.0 * deform * contact_boost).min(2.4);
        }
    }

    let limit = (mat.max_amp * 1.4).max(Vec3::splat(bone_floor));
    (disp.clamp(-limit, limit), squish)
}
