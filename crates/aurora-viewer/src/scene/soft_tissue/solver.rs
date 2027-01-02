// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! 120 Hz spring-damper integrator, zone material builders, gravity, and deformation matrices.

use super::*;

/// Pelvis-local offset (m) from the `BUTT` volume bone to the fleshy center
/// of the Left (`side = +1`) or Right (`side = -1`) cheek, cleanly below any
/// Bento tail root on the upper sacrum.
pub(super) fn extra_zone_tuning(ez: usize, settings: &SoftTissueSettings) -> ZoneTuning {
    // Re-baselined so 1.00 on every Zones slider equals the tuned natural default.
    let (mut z, s_mul, k_mul, d_mul) = match ez {
        0 | 1 => (settings.thighs, 0.60_f32, 1.20_f32, 2.30_f32),
        2 | 3 => (settings.hips, 0.50_f32, 1.00_f32, 1.00_f32),
        4 | 5 => (settings.upper_arms, 0.40_f32, 1.10_f32, 1.00_f32),
        _ => (settings.calves, 0.45_f32, 1.20_f32, 1.00_f32),
    };
    z.strength *= s_mul;
    z.stiffness *= k_mul;
    z.damping *= d_mul;
    z
}

pub(super) fn build_extra_materials(male: bool, settings: &SoftTissueSettings, submersion: f32) -> [ZoneMaterial; EXTRA_ZONES] {
    let gender_amp = if male { settings.male_amplitude_scale } else { 1.0 };
    let gender_stiff = if male { settings.male_stiffness_scale } else { 1.0 };
    let water_damp_mult = 1.0 + 2.4 * submersion * settings.underwater_damping;

    std::array::from_fn(|ez| {
        let tuning = extra_zone_tuning(ez, settings);
        if !tuning.enabled || settings.intensity <= 0.0 || tuning.strength <= 0.0 {
            return ZoneMaterial::default();
        }
        // Sensible anatomical defaults at 1.0 (thighs > flanks > upper arms > calves),
        // with full overdrive headroom when users push Intensity / Zone Strength past 1.0.
        let (base_amp, base_omega2, base_damp, base_gain, base_grav, ref_r, c_r, sup_w): (f32, f32, f32, f32, f32, f32, f32, f32) = match ez
        {
            0 | 1 => (0.025, 114.0, 5.4, 0.96, 0.18, 0.095, 0.082, 0.45), // Thighs
            2 | 3 => (0.017, 128.0, 5.8, 0.80, 0.14, 0.090, 0.075, 0.55), // Hips / Flanks
            4 | 5 => (0.014, 152.0, 6.2, 0.72, 0.12, 0.062, 0.052, 0.30), // Upper Arms
            _ => (0.013, 185.0, 6.6, 0.74, 0.08, 0.060, 0.050, 0.25),     // Calves
        };

        let sup = settings.support_compression * sup_w;
        let support_amp = 1.0 - 0.65 * sup;
        let support_stiff = 1.0 + 1.8 * sup;
        let support_damp = 1.0 + 0.9 * sup;

        let drive = (settings.intensity * tuning.strength).max(0.0);
        let amp = (base_amp * drive * gender_amp * support_amp).clamp(0.0, 0.18);
        let omega2 = ((base_omega2 / settings.mass_scale.max(0.25)) * settings.stiffness * tuning.stiffness * gender_stiff * support_stiff)
            .clamp(MIN_OMEGA2, MAX_OMEGA2);
        let damp = ((base_damp / settings.mass_scale.max(0.25)) * settings.damping * tuning.damping * support_damp * water_damp_mult)
            .clamp(0.5, 45.0);
        let gain = (base_gain * drive.powf(0.95)).clamp(0.0, 16.0);

        ZoneMaterial {
            enabled: amp > 1e-5,
            omega2: Vec3::splat(omega2),
            damping_rate: Vec3::splat(damp),
            gain: Vec3::splat(gain),
            drag: 0.14,
            gravity: base_grav,
            max_amp: Vec3::new(amp * 0.92, amp * 0.95, amp),
            ref_radius: ref_r,
            contact_radius: c_r,
        }
    })
}

pub(super) fn compute_extra_anchors(
    pelvis: (Vec3, Quat),
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    root: (Vec3, Quat),
) -> ([Vec3; EXTRA_ZONES], [Quat; EXTRA_ZONES]) {
    let mut anchors = [pelvis.0; EXTRA_ZONES];
    let mut rots = [pelvis.1; EXTRA_ZONES];

    let seg_anchor = |ja: Option<usize>, jb: Option<usize>, frac: f32| -> Option<(Vec3, Quat)> {
        let (pa, qa) = joint_world(palette, ja?, root)?;
        let (pb, _) = joint_world(palette, jb?, root)?;
        Some((pa.lerp(pb, frac), qa))
    };

    if let Some((p, q)) = seg_anchor(soft_rig.left_hip, soft_rig.left_knee, 0.44) {
        anchors[0] = p;
        rots[0] = q;
    }
    if let Some((p, q)) = seg_anchor(soft_rig.right_hip, soft_rig.right_knee, 0.44) {
        anchors[1] = p;
        rots[1] = q;
    }
    anchors[2] = pelvis.0 + pelvis.1 * Vec3::new(0.005, 0.125, 0.055);
    rots[2] = pelvis.1;
    anchors[3] = pelvis.0 + pelvis.1 * Vec3::new(0.005, -0.125, 0.055);
    rots[3] = pelvis.1;

    if let Some((p, q)) = seg_anchor(soft_rig.left_shoulder, soft_rig.left_elbow, 0.48) {
        anchors[4] = p;
        rots[4] = q;
    }
    if let Some((p, q)) = seg_anchor(soft_rig.right_shoulder, soft_rig.right_elbow, 0.48) {
        anchors[5] = p;
        rots[5] = q;
    }
    if let Some((p, q)) = seg_anchor(soft_rig.left_knee, soft_rig.left_ankle, 0.38) {
        anchors[6] = p;
        rots[6] = q;
    }
    if let Some((p, q)) = seg_anchor(soft_rig.right_knee, soft_rig.right_ankle, 0.38) {
        anchors[7] = p;
        rots[7] = q;
    }

    (anchors, rots)
}

pub(super) fn extra_zone_geometry(
    ez: usize,
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    pelvis_pos: Vec3,
    pelvis_rot: Quat,
    settings: &SoftTissueSettings,
) -> Option<(Vec3, Vec3, Quat, f32, f32, Vec3, f32)> {
    let tuning = extra_zone_tuning(ez, settings);
    let r_scale = settings.collision_clearance * tuning.contact_radius_scale;
    let rot_of = |j: usize| -> Quat {
        palette
            .get(j)
            .map(|m| Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1.normalize())
            .unwrap_or(pelvis_rot)
    };
    match ez {
        0 | 1 => {
            let left = ez == 0;
            let side = if left { 1.0 } else { -1.0 };
            let (ja, jb) = if left {
                (soft_rig.left_hip?, soft_rig.left_knee?)
            } else {
                (soft_rig.right_hip?, soft_rig.right_knee?)
            };
            let (pa, pb) = capsule_segment(palette, Some(ja), Some(jb))?;
            let q = rot_of(ja);
            // Inner-posterior thigh fat/hamstring (-X, -side * Y); outer lateral IT band stays firmer.
            let bias = (q * Vec3::new(-0.62, -side * 0.55, 0.0)).normalize_or(Vec3::NEG_X);
            Some((
                pa,
                pb,
                q,
                (0.084 * r_scale * settings.thigh_collider_scale).clamp(0.048, 0.145),
                side,
                bias,
                0.65,
            ))
        }
        2 | 3 => {
            let side = if ez == 2 { 1.0 } else { -1.0 };
            let c = pelvis_pos + pelvis_rot * Vec3::new(0.005, side * 0.125, 0.055);
            let bias = (pelvis_rot * Vec3::new(0.0, side, 0.0)).normalize_or(Vec3::Y * side);
            Some((c, c, pelvis_rot, (0.088 * r_scale).clamp(0.055, 0.15), side, bias, 0.55))
        }
        4 | 5 => {
            let left = ez == 4;
            let side = if left { 1.0 } else { -1.0 };
            let (ja, jb) = if left {
                (soft_rig.left_shoulder?, soft_rig.left_elbow?)
            } else {
                (soft_rig.right_shoulder?, soft_rig.right_elbow?)
            };
            let (pa, pb) = capsule_segment(palette, Some(ja), Some(jb))?;
            let q = rot_of(ja);
            // Posterior/inferior tricep belly direction.
            let bias = (q * Vec3::new(-0.55, 0.0, -0.83)).normalize_or(Vec3::NEG_Z);
            Some((
                pa,
                pb,
                q,
                (0.052 * r_scale * settings.arm_collider_scale).clamp(0.036, 0.095),
                side,
                bias,
                0.55,
            ))
        }
        6 | 7 => {
            let left = ez == 6;
            let side = if left { 1.0 } else { -1.0 };
            let (ja, jb) = if left {
                (soft_rig.left_knee?, soft_rig.left_ankle?)
            } else {
                (soft_rig.right_knee?, soft_rig.right_ankle?)
            };
            let (pa, pb) = capsule_segment(palette, Some(ja), Some(jb))?;
            let q = rot_of(ja);
            // Posterior gastrocnemius belly direction (keeps front shin rigid).
            let bias = (q * Vec3::NEG_X).normalize_or(Vec3::NEG_X);
            Some((pa, pb, q, (0.054 * r_scale).clamp(0.036, 0.095), side, bias, 0.72))
        }
        _ => None,
    }
}

pub(super) fn glute_cheek_offset(side: f32, size_ratio: f32) -> Vec3 {
    Vec3::new(-0.026 * size_ratio, side * 0.072 * size_ratio, -0.012 * size_ratio)
}

/// World-space anchors for Left (`[0]`) and Right (`[1]`) glute cheeks, coupling
/// each cheek's pelvis-local lever arm with pelvis-relative hip/thigh stride motion.
pub(super) fn compute_glute_anchors(
    pelvis: (Vec3, Quat),
    raw_butt: Vec3,
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    root: (Vec3, Quat),
    settings: &SoftTissueSettings,
) -> [Vec3; 2] {
    let legs = [
        (1.0_f32, soft_rig.left_hip, soft_rig.left_knee),
        (-1.0_f32, soft_rig.right_hip, soft_rig.right_knee),
    ];
    let inv_pelvis = pelvis.1.inverse();
    let butt_drive = (settings.intensity * settings.butt.strength).max(0.0);
    let stride_scale = (0.55 + 0.45 * butt_drive.powf(0.85)).min(3.2);
    let stride_gain = 0.58 * settings.bilateral_independence * stride_scale;

    let lever_scale = 1.0 + 0.85 * settings.rotational_inertia * settings.bilateral_independence;
    std::array::from_fn(|s| {
        let (side, hip_j, knee_j) = legs[s];
        let mut off = glute_cheek_offset(side, 1.0);
        off.y *= lever_scale;
        let mut anchor = raw_butt + pelvis.1 * off;
        if stride_gain > 1e-4
            && let (Some(h), Some(k)) = (hip_j, knee_j)
            && let (Some((hp, _)), Some((kp, _))) = (joint_world(palette, h, root), joint_world(palette, k, root))
        {
            let upper_thigh_w = hp.lerp(kp, 0.28);
            let stride_local = inv_pelvis * (upper_thigh_w - pelvis.0);
            let shaped = Vec3::new(
                stride_local.x * 0.90,
                stride_local.y * 0.65,
                stride_local.z * 0.55 + stride_local.x * 0.72,
            );
            anchor += pelvis.1 * (shaped * stride_gain);
        }
        anchor
    })
}

pub(super) fn effective_anchors(parents: [(Vec3, Quat); 2], raw: [Vec3; 4], settings: &SoftTissueSettings) -> [Vec3; 4] {
    let chest_pos = parents[0].0;
    let pelvis_pos = parents[1].0;
    let rot_scale = settings.rotational_inertia;
    let bilat = settings.bilateral_independence;

    let lever_l = raw[0] - chest_pos;
    let lever_r = raw[1] - chest_pos;
    let lever_sym = 0.5 * (lever_l + lever_r);
    let eff_l = lever_sym + (lever_l - lever_sym) * bilat;
    let eff_r = lever_sym + (lever_r - lever_sym) * bilat;

    let lever_butt = raw[2] - pelvis_pos;
    let lever_belly = raw[3] - pelvis_pos;

    [
        chest_pos + eff_l * rot_scale,
        chest_pos + eff_r * rot_scale,
        pelvis_pos + lever_butt * rot_scale,
        pelvis_pos + lever_belly * rot_scale,
    ]
}

pub(super) fn build_materials(
    physics_rig: &PhysicsRig,
    soft_rig: &SoftTissueRig,
    params: &Params,
    settings: &SoftTissueSettings,
    submersion: f32,
) -> [ZoneMaterial; 4] {
    let motions = params.motions();
    let male = params.is_male();
    let support = settings.support_compression;
    let support_amp = 1.0 - 0.72 * support;
    let support_stiff = 1.0 + 2.2 * support;
    let support_damp = 1.0 + 1.1 * support;

    let water_damp_mult = 1.0 + 2.4 * submersion * settings.underwater_damping;

    let make_chest = |zone_idx: usize| -> ZoneMaterial {
        let mut tuning = settings.chest;
        tuning.strength *= 0.80;
        if !tuning.enabled || settings.intensity <= 0.0 {
            return ZoneMaterial::default();
        }
        let joint = soft_rig.volumes[zone_idx];
        let bx = motions[0];
        let bz = motions[1];
        let by = motions[2];

        if male {
            if settings.male_pec_inertia <= 0.0 {
                return ZoneMaterial::default();
            }
            let base = bz.or(by).or(bx).unwrap_or(Behavior {
                mass: 0.35,
                gravity: 0.0,
                drag: 0.2,
                max_effect: 0.5,
                spring: 26.0,
                gain: 7.0,
                damping: 0.7,
            });
            let amp = 0.014 * settings.male_pec_inertia * tuning.strength * settings.intensity * settings.male_amplitude_scale;
            let mass = (base.mass * settings.mass_scale).max(0.05);
            let stiff = (base.spring / mass) * settings.stiffness * tuning.stiffness * settings.male_stiffness_scale * support_stiff;
            let damp = (base.damping / mass + 2.5) * settings.damping * tuning.damping * support_damp * water_damp_mult;
            return ZoneMaterial {
                enabled: amp > 1e-5,
                omega2: Vec3::splat(stiff.clamp(40.0, MAX_OMEGA2)),
                damping_rate: Vec3::splat(damp.clamp(2.0, 40.0)),
                gain: Vec3::splat((base.gain / 10.0).clamp(0.1, 3.0) * 0.65),
                drag: base.drag,
                gravity: 0.0,
                max_amp: Vec3::new(amp * 0.6, amp * 0.65, amp),
                ref_radius: 0.075,
                contact_radius: 0.050,
            };
        }

        if bx.is_none() && by.is_none() && bz.is_none() {
            return ZoneMaterial::default();
        }
        let shared = bz.or(bx).or(by).unwrap_or_default();
        let mass = (shared.mass * settings.mass_scale).max(0.05);

        let amp_for = |m_idx: usize, b: Option<Behavior>, fallback_m: f32| -> f32 {
            let Some(b) = b else { return 0.0 };
            let lad_span = physics_rig.motion_volume_span(m_idx, joint, false).length();
            let base_m = if lad_span > 1e-4 { lad_span } else { fallback_m };
            let eff_max = ease_wearable(b.max_effect, 1.0, 0.5);
            (base_m * eff_max * tuning.strength * settings.intensity * support_amp).clamp(0.0, 0.095)
        };

        let mut max_amp = Vec3::new(amp_for(0, bx, 0.022), amp_for(2, by, 0.024), amp_for(1, bz, 0.032));
        if max_amp.x < 1e-4 && max_amp.z > 1e-4 {
            max_amp.x = max_amp.z * 0.45 * settings.cross_axis_coupling;
        }
        let drive = (settings.intensity * tuning.strength).max(0.0);
        let overdrive = (drive / 1.5).max(1.0).powf(0.65).min(2.6);
        max_amp = (max_amp * overdrive).min(Vec3::splat(0.22));
        if max_amp.y < 1e-4 && max_amp.z > 1e-4 {
            max_amp.y = max_amp.z * 0.55 * settings.cross_axis_coupling;
        }

        // Subtle ~2.5% bilateral natural-frequency detuning breaks robotic left/right phase-lock on symmetric gaits.
        let side_freq = if zone_idx == 0 { 0.9875_f32 } else { 1.0125_f32 };
        let side_w2 = side_freq * side_freq;
        let omega_for = |b: Option<Behavior>| -> f32 {
            let s = b.map_or(shared.spring, |x| x.spring);
            ((s / mass) * side_w2 * settings.stiffness * tuning.stiffness * support_stiff).clamp(MIN_OMEGA2, MAX_OMEGA2)
        };
        let damp_for = |b: Option<Behavior>| -> f32 {
            let d = b.map_or(shared.damping, |x| x.damping);
            ((d / mass) * settings.damping * tuning.damping * support_damp * water_damp_mult).clamp(0.4, 45.0)
        };
        let gain_drive = drive.powf(0.95);
        let gain_for = |b: Option<Behavior>| -> f32 {
            let g_eased = ease_wearable(b.map_or(shared.gain, |x| x.gain), 35.0, 20.0);
            ((g_eased / 10.0) * gain_drive).clamp(0.0, 18.0)
        };

        ZoneMaterial {
            enabled: max_amp.length_squared() > 1e-10,
            omega2: Vec3::new(omega_for(bx), omega_for(by), omega_for(bz)),
            damping_rate: Vec3::new(damp_for(bx), damp_for(by), damp_for(bz)),
            gain: Vec3::new(gain_for(bx), gain_for(by), gain_for(bz)),
            drag: shared.drag.clamp(0.0, 4.0),
            gravity: shared.gravity.max(0.0),
            max_amp,
            ref_radius: 0.085,
            contact_radius: 0.054,
        }
    };

    let make_pelvis_zone = |zone_idx: usize, m_z: usize, m_y: Option<usize>, tuning: ZoneTuning| -> ZoneMaterial {
        if !tuning.enabled || settings.intensity <= 0.0 {
            return ZoneMaterial::default();
        }
        let is_butt = zone_idx == 2;
        let bz = motions[m_z];
        let by = m_y.and_then(|idx| motions[idx]);
        if bz.is_none() && by.is_none() {
            return ZoneMaterial::default();
        }
        let shared = bz.or(by).unwrap_or_default();
        let joint = soft_rig.volumes[zone_idx];
        let gender_amp = if male { settings.male_amplitude_scale } else { 1.0 };
        let gender_stiff = if male { settings.male_stiffness_scale } else { 1.0 };
        let mass = (shared.mass * settings.mass_scale).max(0.05);

        let drive = (settings.intensity * tuning.strength).max(0.0);
        let amp_for = |m_idx: usize, b: Option<Behavior>, min_span: f32| -> f32 {
            let Some(b) = b else { return 0.0 };
            let lad_span = physics_rig.motion_volume_span(m_idx, joint, male).length();
            let base_m = lad_span.max(min_span);
            let eff_max = ease_wearable(b.max_effect, 1.0, 0.5);
            (base_m * eff_max * drive * gender_amp * support_amp).clamp(0.0, 0.24)
        };

        let az = amp_for(m_z, bz, if is_butt { 0.044 } else { 0.028 });
        let ay = m_y
            .map(|idx| amp_for(idx, by, if is_butt { 0.036 } else { 0.022 }))
            .unwrap_or_else(|| az * 0.55 * settings.cross_axis_coupling);
        let ax = if is_butt {
            az.max(ay) * 0.90
        } else {
            az.max(ay) * 0.65 * settings.cross_axis_coupling.max(0.25)
        };

        let omega_for = |b: Option<Behavior>| -> f32 {
            let s = b.map_or(shared.spring, |x| x.spring);
            ((s / mass) * settings.stiffness * tuning.stiffness * gender_stiff * support_stiff).clamp(MIN_OMEGA2, MAX_OMEGA2)
        };
        let damp_for = |b: Option<Behavior>| -> f32 {
            let d = b.map_or(shared.damping, |x| x.damping);
            ((d / mass) * settings.damping * tuning.damping * support_damp * water_damp_mult).clamp(0.5, 45.0)
        };
        let gain_mult = if is_butt { 1.85 } else { 1.15 };
        let gain_drive = drive.powf(0.95);
        let gain_for = |b: Option<Behavior>| -> f32 {
            let g_eased = ease_wearable(b.map_or(shared.gain, |x| x.gain), 35.0, 20.0);
            ((g_eased / 10.0) * gain_mult * gain_drive).clamp(0.0, 22.0)
        };

        ZoneMaterial {
            enabled: Vec3::new(ax, ay, az).length_squared() > 1e-10,
            omega2: Vec3::new(omega_for(bz), omega_for(by), omega_for(bz)),
            damping_rate: Vec3::new(damp_for(bz), damp_for(by), damp_for(bz)),
            gain: Vec3::new(gain_for(bz), gain_for(by), gain_for(bz)),
            drag: shared.drag.clamp(0.0, 4.0),
            gravity: shared.gravity.max(0.0),
            max_amp: Vec3::new(ax, ay, az),
            ref_radius: 0.11,
            contact_radius: 0.085,
        }
    };

    let mut butt_tuning = settings.butt;
    butt_tuning.strength *= 0.60;
    butt_tuning.damping *= 2.00;
    [
        make_chest(0),
        make_chest(1),
        make_pelvis_zone(2, 3, Some(4), butt_tuning),
        make_pelvis_zone(3, 5, None, settings.belly),
    ]
}

/// Unit-slope rational headroom curve for legacy SL wearable parameters:
/// values `<= knee` pass through identically (`1:1`); extreme legacy inputs ease smoothly toward `knee + headroom`.
#[inline]
pub(crate) fn ease_wearable(value: f32, knee: f32, headroom: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let excess = (value - knee).max(0.0);
    value.min(knee) + excess / (1.0 + excess / headroom)
}

pub(super) fn effective_gravity_local(parent_rot: Quat, sl_gravity: f32, settings: &SoftTissueSettings, submersion: f32) -> Vec3 {
    if settings.gravity_scale <= 0.0 || sl_gravity < 0.0 {
        return Vec3::ZERO;
    }
    let buoyancy = 1.0 - 0.85 * submersion * settings.underwater_damping.min(1.0);
    let eased_g = ease_wearable(sl_gravity, 10.0, 7.0);
    let base_g = if eased_g > 1e-4 {
        (eased_g / 10.0).clamp(0.0, 4.0)
    } else if settings.world_gravity_alignment {
        0.35
    } else {
        0.0
    };
    let mag = GRAVITY_ACCEL * base_g * settings.gravity_scale * buoyancy;
    if mag.abs() < 1e-5 {
        return Vec3::ZERO;
    }

    let g_local = if settings.world_gravity_alignment {
        parent_rot.inverse() * Vec3::new(0.0, 0.0, -mag)
    } else {
        Vec3::new(0.0, 0.0, -mag)
    };

    let upright = (parent_rot * Vec3::Z).z.clamp(0.0, 1.0);
    let cancel_z = g_local.z.min(0.0) * upright * settings.rest_sag_compensation;
    Vec3::new(g_local.x, g_local.y, g_local.z - cancel_z)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn static_equilibrium(g_local: Vec3, omega2: Vec3, max_amp: Vec3, nonlinear_stiffening: f32) -> Vec3 {
    let mut eq = Vec3::ZERO;
    for _ in 0..8 {
        let ratio = Vec3::new(
            if max_amp.x > 1e-5 { eq.x / max_amp.x } else { 0.0 },
            if max_amp.y > 1e-5 { eq.y / max_amp.y } else { 0.0 },
            if max_amp.z > 1e-5 { eq.z / max_amp.z } else { 0.0 },
        );
        let r2 = ratio.length_squared().min(4.0);
        let eff_w2 = (omega2 * (1.0 + nonlinear_stiffening * r2)).clamp(Vec3::splat(MIN_OMEGA2), Vec3::splat(MAX_OMEGA2));
        let next = (g_local / eff_w2).clamp(-max_amp, max_amp);
        eq = eq.lerp(next, 0.55);
    }
    eq
}

pub(super) fn contact_chatter_alpha(delta_mag: f32, dt: f32, chatter_band: f32) -> f32 {
    if !(1e-4..=0.12).contains(&dt) || delta_mag >= chatter_band * 2.0 {
        return 1.0;
    }
    let t = (delta_mag / (chatter_band * 2.0).max(1e-5)).clamp(0.0, 1.0);
    let smooth = 1.0 - (-dt / 0.055).exp();
    smooth + (1.0 - smooth) * (t * t)
}

pub(super) fn smooth_contact_vec(prev: Vec3, target: Vec3, dt: f32) -> Vec3 {
    // Never lag real deepening contact (keeps arm/breast & limb contacts millimeter-flush).
    if target.length_squared() >= prev.length_squared() && target.length_squared() > 0.003 * 0.003 {
        return target;
    }
    let a = contact_chatter_alpha(prev.distance(target), dt, 0.003);
    prev.lerp(target, a)
}

pub(super) fn smooth_contact_scalar(prev: f32, target: f32, dt: f32) -> f32 {
    if target >= prev && target > 0.04 {
        return target;
    }
    let a = contact_chatter_alpha((target - prev).abs(), dt, 0.06);
    prev + (target - prev) * a
}

pub(super) fn smooth_contact_mat3(prev: Mat3, target: Mat3, dt: f32) -> Mat3 {
    let prev_n = prev.x_axis.length_squared() + prev.y_axis.length_squared() + prev.z_axis.length_squared();
    let targ_n = target.x_axis.length_squared() + target.y_axis.length_squared() + target.z_axis.length_squared();
    if targ_n >= prev_n && targ_n > 0.001 {
        return target;
    }
    let diff = (target.x_axis - prev.x_axis)
        .length()
        .max((target.y_axis - prev.y_axis).length())
        .max((target.z_axis - prev.z_axis).length());
    let a = contact_chatter_alpha(diff, dt, 0.05);
    Mat3::from_cols(
        prev.x_axis.lerp(target.x_axis, a),
        prev.y_axis.lerp(target.y_axis, a),
        prev.z_axis.lerp(target.z_axis, a),
    )
}

pub(super) fn step_zone(
    z: &mut ZoneOscillator,
    zone: Zone,
    mat: &ZoneMaterial,
    settings: &SoftTissueSettings,
    submersion: f32,
    parent_rot: Quat,
    disp_world: Vec3,
    h: f32,
) {
    // 2-pole velocity -> acceleration filter suppresses 30-120 Hz quantization jitter
    // during slow motion or idle breathing while preserving 1-5 Hz body bounce impulse.
    let raw_vel = disp_world / h;
    let v_alpha = 1.0 - (-h * 24.0).exp();
    let vel_world = z.anchor_vel_world + (raw_vel - z.anchor_vel_world) * v_alpha;
    let raw_accel = (vel_world - z.anchor_vel_world) / h;
    let keep = (-h * 15.0).exp();
    let accel_world = raw_accel * (1.0 - keep) + z.anchor_accel_world * keep;

    let inv_rot = parent_rot.inverse();
    let accel_local = inv_rot * accel_world;
    let vel_local = inv_rot * vel_world;

    // Smooth C^inf micro-acceleration gate (half-power = 0.45 m/s^2): crushes idle/creep buzz
    // while passing real walking/running/jumping accelerations (2.5-15 m/s^2) at 97-99.7%.
    let a2 = accel_local.length_squared();
    let eff_accel = accel_local * (a2 / (a2 + 0.20));
    let mut force_acc = -eff_accel * mat.gain + vel_local * vel_local.length() * (0.04 * mat.drag);
    force_acc += effective_gravity_local(parent_rot, mat.gravity, settings, submersion);

    let c = settings.cross_axis_coupling * 0.28;
    if c > 1e-4 {
        match zone {
            Zone::LeftPec | Zone::RightPec => {
                force_acc.y += -zone.side() * c * eff_accel.z * mat.gain.y;
                force_acc.x += -0.6 * c * eff_accel.z * mat.gain.x;
            }
            Zone::Butt | Zone::Belly => {
                force_acc.x += -0.7 * c * eff_accel.z * mat.gain.x;
            }
        }
    }

    let ratio = Vec3::new(
        if mat.max_amp.x > 1e-5 { z.disp.x / mat.max_amp.x } else { 0.0 },
        if mat.max_amp.y > 1e-5 { z.disp.y / mat.max_amp.y } else { 0.0 },
        if mat.max_amp.z > 1e-5 { z.disp.z / mat.max_amp.z } else { 0.0 },
    );
    let r2 = ratio.length_squared().min(4.0);
    let harden = 1.0 + settings.nonlinear_stiffening * r2;
    // Clamp hardened stiffness to MAX_OMEGA2 so stiff wearables cannot numerically buzz at 120 Hz.
    let eff_omega2 = (mat.omega2 * harden).min(Vec3::splat(MAX_OMEGA2));
    let spring_acc = -z.disp * eff_omega2;

    let total_acc = force_acc + spring_acc;

    // Gentle rest-settle damping strictly below 2.2 cm/s + 0.25 m/s^2 so tiny residual tremors
    // calm cleanly to rest without dulling real slow bounces, slaps, or taps.
    let speed = z.vel.length();
    let quiet_a = 1.0 - (eff_accel.length() / 0.25).clamp(0.0, 1.0);
    let quiet_v = 1.0 - (speed / 0.022).clamp(0.0, 1.0);
    let rest_damp = 9.0 * quiet_a * quiet_v * quiet_v;

    let damp_factor = Vec3::new(
        (-(mat.damping_rate.x + rest_damp) * h).exp(),
        (-(mat.damping_rate.y + rest_damp) * h).exp(),
        (-(mat.damping_rate.z + rest_damp) * h).exp(),
    );
    let mut next_vel = (z.vel + total_acc * h) * damp_factor;
    next_vel = next_vel.clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));

    let raw_disp = z.disp + next_vel * h;
    let mut next_disp = raw_disp;

    // Anatomical ligament stop: clamp directly at max_amp and zero outward velocity
    // (avoids repeated 120 Hz tanh shrinkage that caused a phantom-velocity sawtooth
    // whenever gravity or slow leaning pressed a zone against its travel limit).
    for axis in 0..3 {
        let lim = mat.max_amp[axis];
        if lim <= 1e-6 {
            next_disp[axis] = 0.0;
            next_vel[axis] = 0.0;
        } else if next_disp[axis] > lim {
            next_disp[axis] = lim;
            if next_vel[axis] > 0.0 {
                next_vel[axis] = 0.0;
            }
        } else if next_disp[axis] < -lim {
            next_disp[axis] = -lim;
            if next_vel[axis] < 0.0 {
                next_vel[axis] = 0.0;
            }
        }
    }

    if !(next_disp.is_finite() && next_vel.is_finite() && accel_world.is_finite()) {
        *z = ZoneOscillator {
            active: true,
            ..ZoneOscillator::default()
        };
        return;
    }

    z.prev_disp = z.disp;
    z.disp = next_disp;
    z.prev_vel = z.vel;
    z.vel = next_vel;
    z.anchor_vel_world = vel_world;
    z.anchor_accel_world = accel_world;
}

pub(super) fn soft_bound_vec(v: Vec3, max_amp: Vec3) -> Vec3 {
    let bound = |x: f32, lim: f32| -> f32 {
        if lim <= 1e-6 {
            return 0.0;
        }
        let knee = lim * 0.70;
        let ax = x.abs();
        if ax <= knee {
            x
        } else {
            let room = lim - knee;
            x.signum() * (knee + room * ((ax - knee) / room).tanh())
        }
    };
    Vec3::new(bound(v.x, max_amp.x), bound(v.y, max_amp.y), bound(v.z, max_amp.z))
}

pub(super) fn outer_product(n: Vec3) -> Mat3 {
    Mat3::from_cols(n * n.x, n * n.y, n * n.z)
}

/// Constructs the local 3×3 deformation matrix in the parent bone's orthonormal frame:
/// 1. Pendulum cantilever tilt from inertial displacement.
/// 2. Volume-preserving inertial squash-and-stretch (Poisson ratio).
/// 3. 3D directional contact compression `normalize_det(I - C)` so arms/forearms/hands
///    flatten tissue directly along the contact normal and bulge it perpendicular to contact.
pub(super) fn build_local_deform_matrix(
    disp_local: Vec3,
    mut contact_tensor: Mat3,
    zone: Zone,
    lobe_radius: f32,
    settings: &SoftTissueSettings,
) -> Mat3 {
    let radius = lobe_radius.max(0.045);

    // 1. Pendulum tilt from inertial lag.
    let tilt = settings.pendulum_tilt;
    let (pitch, yaw, roll) = if tilt > 1e-4 {
        let max_rad = 0.26 * tilt.min(1.5);
        let pitch = (-disp_local.z / radius * 0.55 * tilt).clamp(-max_rad, max_rad);
        let yaw = (disp_local.y / radius * 0.45 * tilt).clamp(-max_rad, max_rad);
        let roll = match zone {
            Zone::LeftPec | Zone::RightPec => (disp_local.y / radius * 0.22 * tilt).clamp(-max_rad * 0.6, max_rad * 0.6),
            Zone::Butt | Zone::Belly => 0.0,
        };
        (pitch, yaw, roll)
    } else {
        (0.0, 0.0, 0.0)
    };
    let rot = Mat3::from_quat(Quat::from_euler(EulerRot::YXZ, pitch, roll, yaw));

    // 2. Inertial Poisson squash-and-stretch (volume-preserving, det = 1).
    let sq = settings.squash_stretch;
    let inertial_scale = if sq > 1e-4 {
        let nu = settings.poisson_ratio;
        let strain = (disp_local / radius) * (0.42 * sq);
        let sx_raw = (1.0 + strain.x.clamp(-0.20, 0.20)).clamp(0.82, 1.24);
        let sy_raw = (1.0 + strain.y.clamp(-0.20, 0.20)).clamp(0.82, 1.24);
        let sz_raw = (1.0 + strain.z.clamp(-0.20, 0.20)).clamp(0.82, 1.24);
        let sx = sx_raw * (sy_raw * sz_raw).powf(-0.5 * nu);
        let sy = sy_raw * (sx_raw * sz_raw).powf(-0.5 * nu);
        let sz = sz_raw * (sx_raw * sy_raw).powf(-0.5 * nu);
        let raw = Vec3::new(sx, sy, sz).clamp(Vec3::splat(0.80), Vec3::splat(1.26));
        let det = (raw.x * raw.y * raw.z).max(1e-4);
        raw * det.powf(-1.0 / 3.0)
    } else {
        Vec3::ONE
    };

    // 3. Directional contact compression tensor M_contact = normalize_det(I - C).
    // C is positive semi-definite (`sum c_k n_k n_k^T`), so bounding trace(C) <= 0.52
    // guarantees every eigenvalue of (I - C) >= 0.48 > 0 and exact volume preservation (det = 1).
    let trace = contact_tensor.x_axis.x + contact_tensor.y_axis.y + contact_tensor.z_axis.z;
    let contact_mat = if trace > 1e-5 && settings.collision_deform > 1e-4 {
        if trace > 0.52 {
            contact_tensor *= 0.52 / trace;
        }
        let a = Mat3::IDENTITY - contact_tensor;
        let det = a.determinant().max(0.05);
        a * det.powf(-1.0 / 3.0)
    } else {
        Mat3::IDENTITY
    };

    // Apply directional contact squash in parent frame on top of inertial tilt & stretch.
    contact_mat * rot * Mat3::from_diagonal(inertial_scale)
}
