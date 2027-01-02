// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Self-only male mGroin cantilever and secondary pendulum solver and collision response.

use super::*;

impl SoftTissueState {
    pub(super) fn interpolated_groin_primary(&self) -> Vec3 {
        if !self.groin_primary.active {
            return Vec3::ZERO;
        }
        self.groin_primary.prev_disp.lerp(self.groin_primary.disp, self.groin_alpha)
    }

    pub(super) fn interpolated_groin_secondary(&self) -> Vec3 {
        if !self.groin_secondary.active {
            return Vec3::ZERO;
        }
        self.groin_secondary.prev_disp.lerp(self.groin_secondary.disp, self.groin_alpha)
    }

    pub(super) fn step_groin_update(
        &mut self,
        soft_rig: &SoftTissueRig,
        male: bool,
        settings: &SoftTissueSettings,
        sample: &FrameSample,
        palette: &[[[f32; 4]; 4]],
        t: f64,
    ) {
        let Some(gj) = soft_rig.groin else {
            self.groin_initialized = false;
            self.groin_primary = ZoneOscillator::default();
            self.groin_secondary = ZoneOscillator::default();
            return;
        };
        if !self.own || !male || !settings.groin.enabled || gj >= palette.len() {
            self.groin_initialized = false;
            self.groin_primary = ZoneOscillator::default();
            self.groin_secondary = ZoneOscillator::default();
            self.groin_gpu.active = false;
            return;
        }
        let Some(pelvis_m) = palette.get(soft_rig.parents[1]) else {
            return;
        };
        let (_, pelvis_rot_s, pelvis_pos_s) = Mat4::from_cols_array_2d(pelvis_m).to_scale_rotation_translation();
        let pelvis_rot_s = pelvis_rot_s.normalize();
        let (_, groin_rot_s, groin_pos_s) = Mat4::from_cols_array_2d(&palette[gj]).to_scale_rotation_translation();
        if !groin_pos_s.is_finite() || !pelvis_pos_s.is_finite() {
            return;
        }
        let pelvis_w = sample.parents[1];
        let root_rot = (pelvis_w.1 * pelvis_rot_s.inverse()).normalize();
        let root_pos = pelvis_w.0 - root_rot * pelvis_pos_s;
        let groin_pos_w = root_pos + root_rot * groin_pos_s;
        let pelvis_rot_w = pelvis_w.1;

        let elev = groin_pose_elevation(pelvis_rot_s, groin_rot_s.normalize());
        let len = 0.115 * settings.groin_length_scale;
        let (mat_pri, mat_sec) = build_groin_materials(settings, elev, len, self.submersion);
        if !mat_pri.enabled {
            self.groin_primary = ZoneOscillator::default();
            self.groin_secondary = ZoneOscillator::default();
            self.groin_initialized = false;
            self.groin_gpu.active = false;
            return;
        }

        if !self.groin_initialized
            || t < self.groin_last_t
            || (t - self.groin_last_t) > 0.25
            || groin_pos_w.distance(self.groin_prev_anchor) > settings.snap_guard_m
        {
            self.groin_primary = ZoneOscillator {
                active: true,
                ..ZoneOscillator::default()
            };
            self.groin_secondary = ZoneOscillator {
                active: mat_sec.enabled,
                ..ZoneOscillator::default()
            };
            self.groin_initialized = true;
            self.groin_prev_anchor = groin_pos_w;
            self.groin_step_anchor = groin_pos_w;
            self.groin_prev_rot = pelvis_rot_w;
            self.groin_sim_t = t;
            self.groin_last_t = t;
            self.groin_alpha = 1.0;
            return;
        }

        let dt_frame = (t - self.groin_last_t).max(1e-5);
        let h = 1.0_f64 / 120.0;
        let h_f32 = h as f32;
        if (t - self.groin_sim_t) > h * 6.0 {
            self.groin_sim_t = t - h * 6.0;
        }

        let dq_rot = (pelvis_rot_w * self.groin_prev_rot.inverse()).normalize();
        let (rot_axis, rot_angle) = dq_rot.to_axis_angle();
        let ang_vel_w = if rot_angle.is_finite() && rot_axis.is_finite() {
            let signed_a = if rot_angle > std::f32::consts::PI {
                rot_angle - std::f32::consts::TAU
            } else {
                rot_angle
            };
            (rot_axis * (signed_a / dt_frame as f32)).clamp_length_max(12.0)
        } else {
            Vec3::ZERO
        };
        let groin_axis_w = (root_rot * groin_rot_s.normalize() * GROIN_REST_AXIS).normalize_or(-Vec3::Z);
        let twist_vel_w = ang_vel_w.cross(groin_axis_w * (len * 0.65)) * (0.55 * settings.rotational_inertia);

        self.groin_primary.active = true;
        self.groin_secondary.active = mat_sec.enabled;
        while self.groin_sim_t + h <= t {
            self.groin_sim_t += h;
            let frac = ((self.groin_sim_t - self.groin_last_t) / dt_frame).clamp(0.0, 1.0) as f32;
            let anchor_now = self.groin_prev_anchor.lerp(groin_pos_w, frac);
            let rot_now = self.groin_prev_rot.slerp(pelvis_rot_w, frac);
            let disp_w = (anchor_now - self.groin_step_anchor) + twist_vel_w * h_f32;
            self.groin_step_anchor = anchor_now;

            step_groin_oscillator(&mut self.groin_primary, &mat_pri, settings, self.submersion, rot_now, disp_w, h_f32);
            if mat_sec.enabled {
                step_groin_oscillator(
                    &mut self.groin_secondary,
                    &mat_sec,
                    settings,
                    self.submersion,
                    rot_now,
                    disp_w * 0.85,
                    h_f32,
                );
            } else {
                self.groin_secondary = ZoneOscillator::default();
            }
        }

        self.groin_prev_anchor = groin_pos_w;
        self.groin_prev_rot = pelvis_rot_w;
        self.groin_last_t = t;
        self.groin_alpha = ((t - self.groin_sim_t) / h).clamp(0.0, 1.0) as f32;
    }

    pub(super) fn apply_groin_zone(
        &mut self,
        rig: &Rig,
        soft_rig: &SoftTissueRig,
        male: bool,
        settings: &SoftTissueSettings,
        palette: &mut [[[f32; 4]; 4]],
        apply_dt: f32,
    ) {
        let Some(gj) = soft_rig.groin else {
            self.groin_gpu.active = false;
            self.groin_preview.length = 0.0;
            return;
        };
        if !self.own || !male || gj >= palette.len() {
            self.groin_gpu.active = false;
            self.groin_preview.length = 0.0;
            return;
        }
        let Some(pelvis_m) = palette.get(soft_rig.parents[1]) else {
            self.groin_gpu.active = false;
            return;
        };
        let (_, pelvis_rot, _) = Mat4::from_cols_array_2d(pelvis_m).to_scale_rotation_translation();
        let pelvis_rot = pelvis_rot.normalize();
        let (_, groin_rot, groin_pos) = Mat4::from_cols_array_2d(&palette[gj]).to_scale_rotation_translation();
        if !groin_pos.is_finite() {
            self.groin_gpu.active = false;
            return;
        }
        let groin_rot = groin_rot.normalize();
        let axis_skel = (groin_rot * GROIN_REST_AXIS).normalize_or(GROIN_REST_AXIS);
        let elev = groin_pose_elevation(pelvis_rot, groin_rot);
        let length = 0.115 * settings.groin_length_scale;
        let radius = 0.025 * settings.groin.contact_radius_scale * settings.collision_clearance;
        let off_skel = pelvis_rot * Vec3::from_array(settings.groin.offset);
        let base_skel = groin_pos + off_skel;
        let tip_skel = base_skel + axis_skel * length;
        let attach_idx = soft_rig.groin_attach.map_or(0xFFFF, |j| j as u32);

        self.groin_preview = GroinGpuState {
            active: false,
            base_skel,
            tip_skel,
            axis_skel,
            pelvis_rot,
            radius,
            length,
            elevation: elev,
            primary_disp_skel: Vec3::ZERO,
            secondary_disp_skel: Vec3::ZERO,
            squish: 0.0,
            joint_idx: gj as u32,
            attach_idx,
        };

        if !settings.groin.enabled || !self.groin_primary.active || (self.locked_zones & (1u32 << 18)) != 0 {
            self.groin_gpu.active = false;
            return;
        }

        let base_d = self.interpolated_groin_primary();
        let mut pushed = base_d;
        let mut squish = 0.0_f32;
        let mut impact: Option<ImpactEvent> = None;

        if settings.collisions_enabled {
            let vel_skel = pelvis_rot * self.groin_primary.vel;
            let (p_out, sq_out, imp_out) = resolve_groin_collisions(
                base_d,
                vel_skel,
                base_skel,
                tip_skel,
                pelvis_rot,
                elev,
                radius,
                length,
                &self.colliders,
                &self.external_capsules,
                &self.world_planes,
                settings,
            );
            pushed = p_out;
            squish = sq_out;
            impact = imp_out;
        }

        let raw_c = pushed - base_d;
        let c_delta = smooth_contact_vec(self.groin_primary.contact_disp, raw_c, apply_dt);
        let pushed = base_d + c_delta;
        let squish = smooth_contact_scalar(self.groin_prev_squish, squish, apply_dt);
        self.groin_prev_squish = squish;
        self.groin_primary.contact_disp = c_delta;

        if c_delta.length_squared() > 1e-6 {
            let push_dir = c_delta.normalize();
            let v_into = self.groin_primary.vel.dot(-push_dir);
            if v_into > 0.0 {
                self.groin_primary.vel += push_dir * (v_into * 0.65);
            }
        }
        if let Some(ev) = impact
            && settings.impacts_enabled
            && settings.impact_strength > 1e-4
            && self.groin_primary.impact_cooldown <= 0.0
        {
            let excess = (ev.closing_speed - settings.impact_threshold).clamp(0.0, 4.5);
            if excess > 0.01 {
                let n_local = (pelvis_rot.inverse() * ev.inward_skel).normalize_or_zero();
                let drive = (settings.intensity * settings.groin.strength).max(0.0);
                let boost = (0.65 + 0.35 * drive.powf(0.80)).min(2.6);
                let kick = (excess * 0.48 * settings.impact_strength * boost).min(4.5);
                self.groin_primary.vel =
                    (self.groin_primary.vel + n_local * kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
                self.groin_primary.impact_cooldown = 0.14;
                let wave_amp = (excess * 0.0042 * settings.ripple_strength * (0.75 + 0.25 * boost)).clamp(0.0, 0.026);
                if wave_amp > 0.0004 {
                    self.push_wave(ev.hit_skel, ev.inward_skel, ev.radius.max(0.032), wave_amp);
                }
            }
        }

        let primary_skel = pelvis_rot * pushed;
        let sec_local = self.interpolated_groin_secondary();
        let secondary_skel = pelvis_rot * sec_local;

        let deflected_vec = (tip_skel + primary_skel - base_skel).normalize_or(axis_skel);
        let dq_raw = Quat::from_rotation_arc(axis_skel, deflected_vec);
        let (rot_axis, rot_angle) = dq_raw.to_axis_angle();
        let max_cone = 0.95 - 0.40 * elev;
        let dq = if rot_angle.is_finite() && rot_axis.is_finite() && rot_angle > 1e-5 {
            Quat::from_axis_angle(rot_axis, rot_angle.min(max_cone))
        } else {
            Quat::IDENTITY
        };
        if dq != Quat::IDENTITY {
            rotate_subtree_in_palette(rig, palette, gj, dq);
        }

        let root_shift = (primary_skel * 0.12 + secondary_skel * 0.18).clamp_length_max(0.014);
        if root_shift.is_finite() && root_shift.length_squared() > 1e-10 {
            for j_opt in [Some(gj), soft_rig.groin_attach.filter(|&a| a != gj)] {
                if let Some(j) = j_opt
                    && j < palette.len()
                {
                    palette[j][3][0] += root_shift.x;
                    palette[j][3][1] += root_shift.y;
                    palette[j][3][2] += root_shift.z;
                }
            }
        }

        let final_axis = (dq * axis_skel).normalize_or(axis_skel);
        let final_base = base_skel + root_shift;
        self.groin_gpu = GroinGpuState {
            active: true,
            base_skel: final_base,
            tip_skel: final_base + final_axis * length,
            axis_skel: final_axis,
            pelvis_rot,
            radius,
            length,
            elevation: elev,
            primary_disp_skel: primary_skel,
            secondary_disp_skel: secondary_skel,
            squish,
            joint_idx: gj as u32,
            attach_idx,
        };
        self.groin_preview = self.groin_gpu;
    }
}

/// Maps animated mGroin pitch relative to mPelvis to [0=hanging down, 1=horizontal/raised].
pub(super) fn groin_pose_elevation(pelvis_rot: Quat, groin_rot: Quat) -> f32 {
    let axis_p = (pelvis_rot.inverse() * groin_rot * GROIN_REST_AXIS).normalize_or(GROIN_REST_AXIS);
    let up_norm = ((axis_p.z + 1.0) * 0.5).clamp(0.0, 1.0);
    let fwd_norm = axis_p.x.clamp(0.0, 1.0);
    (fwd_norm * 0.55 + up_norm * 0.85).clamp(0.0, 1.0)
}

pub(super) fn build_groin_materials(settings: &SoftTissueSettings, elev: f32, length: f32, submersion: f32) -> (ZoneMaterial, ZoneMaterial) {
    let zt = &settings.groin;
    let drive = (settings.intensity * zt.strength).max(0.0);
    let mass = settings.mass_scale.max(0.25);
    let support = settings.support_compression.clamp(0.0, 1.0);
    let pose_stiff = 1.0 + elev * 1.55 * settings.groin_pose_stiffness;
    let f0 = 3.15 * ((settings.stiffness * zt.stiffness * pose_stiff * (1.0 + support * 1.25)) / mass).sqrt();
    let omega_v = std::f32::consts::TAU * f0;
    let omega_lat = omega_v * (0.82 + 0.14 * elev);
    let omega = Vec3::new(omega_v * 0.92, omega_lat, omega_v);
    let zeta = (0.34 * settings.damping * zt.damping + support * 0.25 + submersion * 0.85).clamp(0.12, 2.2);
    let grav_pose = (1.0 - 0.72 * elev * (0.5 + 0.5 * settings.groin_pose_stiffness.min(1.5)).min(1.0)).max(0.18);
    let grav = grav_pose * (1.0 - support * 0.65);
    let max_m = (length * (0.62 - 0.20 * elev) * (0.45 + 0.55 * drive.min(2.2))).clamp(0.015, length * 0.95);
    let primary = ZoneMaterial {
        enabled: zt.enabled && drive > 1e-4,
        omega2: omega * omega,
        damping_rate: omega * (2.0 * zeta),
        gain: Vec3::new(0.88, 1.08, 1.0) * (0.78 + 0.22 * drive.min(2.5)) * (1.0 - support * 0.45),
        drag: 0.22 + submersion * 1.4,
        gravity: grav,
        max_amp: Vec3::new(max_m * 0.85, max_m * 1.05, max_m),
        ref_radius: length * 0.45,
        contact_radius: 0.025 * zt.contact_radius_scale,
    };

    let sec_scale = settings.groin_base_pendulum.clamp(0.0, 2.0);
    let f_sec = 2.25 * ((settings.stiffness * zt.stiffness * (1.0 + support * 1.1)) / mass).sqrt();
    let omega_sec = Vec3::splat(std::f32::consts::TAU * f_sec);
    let zeta_sec = (0.28 * settings.damping * zt.damping + support * 0.22 + submersion * 0.90).clamp(0.10, 2.0);
    let sec_amp = (0.036 * sec_scale * (0.45 + 0.55 * drive.min(2.2))).clamp(0.0, 0.072);
    let secondary = ZoneMaterial {
        enabled: primary.enabled && sec_scale > 1e-4,
        omega2: omega_sec * omega_sec,
        damping_rate: omega_sec * (2.0 * zeta_sec),
        gain: Vec3::new(0.80, 1.05, 1.05) * (0.65 + 0.35 * sec_scale.min(1.8)) * (1.0 - support * 0.50),
        drag: 0.25 + submersion * 1.5,
        gravity: 1.10 * (1.0 - support * 0.70),
        max_amp: Vec3::splat(sec_amp),
        ref_radius: 0.028,
        contact_radius: 0.022 * zt.contact_radius_scale,
    };
    (primary, secondary)
}

pub(super) fn step_groin_oscillator(
    z: &mut ZoneOscillator,
    mat: &ZoneMaterial,
    settings: &SoftTissueSettings,
    submersion: f32,
    parent_rot: Quat,
    disp_world: Vec3,
    h: f32,
) {
    z.prev_disp = z.disp;
    z.prev_vel = z.vel;
    z.impact_cooldown = (z.impact_cooldown - h).max(0.0);

    let raw_vel = disp_world / h;
    let v_alpha = 1.0 - (-h * 24.0).exp();
    let vel_world = z.anchor_vel_world + (raw_vel - z.anchor_vel_world) * v_alpha;
    let raw_accel = (vel_world - z.anchor_vel_world) / h;
    let keep = (-h * 15.0).exp();
    let accel_world = raw_accel * (1.0 - keep) + z.anchor_accel_world * keep;
    z.anchor_vel_world = vel_world;
    z.anchor_accel_world = accel_world;

    let inv_rot = parent_rot.inverse();
    let accel_local = inv_rot * accel_world;
    let vel_local = inv_rot * vel_world;
    let a2 = accel_local.length_squared();
    let eff_accel = accel_local * (a2 / (a2 + 0.20));

    let mut force_acc = -eff_accel * mat.gain + vel_local * vel_local.length() * (0.04 * mat.drag);
    force_acc += effective_gravity_local(parent_rot, mat.gravity, settings, submersion);

    let max_m = mat.max_amp.max(Vec3::splat(1e-4));
    let norm = z.disp / max_m;
    let nl = 1.0 + settings.nonlinear_stiffening * norm.length_squared().min(2.5);
    let k = mat.omega2 * nl;
    let denom = Vec3::ONE + mat.damping_rate * h + k * (h * h);
    let v_next = (z.vel + (force_acc - k * z.disp) * h) / denom;
    z.vel = v_next.clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
    let mut next_disp = z.disp + z.vel * h;
    for axis in 0..3 {
        if next_disp[axis] > max_m[axis] {
            next_disp[axis] = max_m[axis];
            if z.vel[axis] > 0.0 {
                z.vel[axis] = 0.0;
            }
        } else if next_disp[axis] < -max_m[axis] {
            next_disp[axis] = -max_m[axis];
            if z.vel[axis] < 0.0 {
                z.vel[axis] = 0.0;
            }
        }
    }
    if !(next_disp.is_finite() && z.vel.is_finite() && accel_world.is_finite()) {
        *z = ZoneOscillator {
            active: true,
            ..ZoneOscillator::default()
        };
        return;
    }
    z.disp = next_disp;
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_groin_collisions(
    base_disp: Vec3,
    vel_skel: Vec3,
    base_skel: Vec3,
    tip_skel: Vec3,
    pelvis_rot: Quat,
    elev: f32,
    radius: f32,
    length: f32,
    colliders: &BodyColliders,
    external_capsules: &[LimbCapsule],
    world_planes: &[ContactPlane],
    settings: &SoftTissueSettings,
) -> (Vec3, f32, Option<ImpactEvent>) {
    let inv_p = pelvis_rot.inverse();
    let mut disp = base_disp;
    let mut squish = 0.0_f32;
    let mut best_impact: Option<ImpactEvent> = None;

    let mut record_impact = |hit: Vec3, inward: Vec3, rel_v: Vec3, cap_r: f32| {
        let closing = rel_v.dot(inward);
        if closing > settings.impact_threshold && best_impact.is_none_or(|b| closing > b.closing_speed) {
            best_impact = Some(ImpactEvent {
                hit_skel: hit,
                inward_skel: inward,
                rel_vel_skel: rel_v,
                closing_speed: closing,
                radius: cap_r,
                backing: 0.0,
            });
        }
    };

    if settings.self_collisions {
        let mut thigh_hits = 0u32;
        let mut thigh_pen_sum = 0.0_f32;
        for cap_opt in colliders.thighs.iter().flatten() {
            let tip_cur = tip_skel + pelvis_rot * disp;
            let (pg, pt) = groin_segment_closest(base_skel, tip_cur, cap_opt.a, cap_opt.b);
            let ab = cap_opt.b - cap_opt.a;
            let t_cap = if ab.length_squared() > 1e-8 {
                ((pt - cap_opt.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cap_r = cap_opt.radius_a + (cap_opt.radius_b - cap_opt.radius_a) * t_cap;
            let min_d = cap_r + radius;
            let diff = pg - pt;
            let d = diff.length();
            if d < min_d && d > 1e-5 {
                let pen = min_d - d;
                let n_skel = diff / d;
                let n_local = inv_p * n_skel;
                disp += n_local * (pen * 0.88);
                squish = squish.max((pen / (radius * 1.4).max(0.02)).clamp(0.0, 1.0));
                thigh_hits += 1;
                thigh_pen_sum += pen;
            }
        }
        if thigh_hits >= 2 && thigh_pen_sum > 1e-4 {
            let escape = Vec3::new(0.76, 0.0, 0.65).normalize();
            disp += escape * (thigh_pen_sum * 0.45);
        }

        for cap_opt in colliders.upper.iter().skip(2).chain(colliders.fingers.iter()).flatten() {
            let tip_cur = tip_skel + pelvis_rot * disp;
            let (pg, pt) = groin_segment_closest(base_skel, tip_cur, cap_opt.a, cap_opt.b);
            let ab = cap_opt.b - cap_opt.a;
            let t_cap = if ab.length_squared() > 1e-8 {
                ((pt - cap_opt.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cap_r = cap_opt.radius_a + (cap_opt.radius_b - cap_opt.radius_a) * t_cap;
            let min_d = cap_r + radius;
            let diff = pg - pt;
            let d = diff.length();
            if d < min_d && d > 1e-5 {
                let pen = min_d - d;
                let n_skel = diff / d;
                disp += (inv_p * n_skel) * (pen * settings.free_push_ratio.clamp(0.45, 0.98));
                squish = squish.max((pen / (radius * 1.35).max(0.02)).clamp(0.0, 1.0));
                record_impact(pg, n_skel, cap_opt.vel_a.lerp(cap_opt.vel_b, t_cap) - vel_skel, cap_r);
            }
        }
    }

    if settings.other_avatar_collisions {
        for cap in external_capsules {
            let tip_cur = tip_skel + pelvis_rot * disp;
            let (pg, pt) = groin_segment_closest(base_skel, tip_cur, cap.a, cap.b);
            let ab = cap.b - cap.a;
            let t_cap = if ab.length_squared() > 1e-8 {
                ((pt - cap.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t_cap;
            let min_d = cap_r + radius;
            let diff = pg - pt;
            let d = diff.length();
            if d < min_d && d > 1e-5 {
                let pen = min_d - d;
                let n_skel = diff / d;
                disp += (inv_p * n_skel) * (pen * settings.free_push_ratio.clamp(0.45, 0.98));
                squish = squish.max((pen / (radius * 1.35).max(0.02)).clamp(0.0, 1.0));
                record_impact(pg, n_skel, cap.vel_a.lerp(cap.vel_b, t_cap) - vel_skel, cap_r);
            }
        }
    }

    if settings.world_collisions {
        for plane in world_planes.iter().filter(|p| p.zone == 18) {
            let tip_cur = tip_skel + pelvis_rot * disp;
            let mid_cur = base_skel.lerp(tip_cur, 0.65);
            let sd = (mid_cur - plane.point).dot(plane.normal);
            if sd < radius {
                let pen = radius - sd;
                disp += (inv_p * plane.normal) * (pen * 0.92);
                squish = squish.max((pen / (radius * 1.3).max(0.02)).clamp(0.0, 1.0));
                record_impact(mid_cur, plane.normal, plane.velocity - vel_skel, radius);
            }
        }
    }

    let tip_rel_p = inv_p * (tip_skel + pelvis_rot * disp - base_skel);
    if tip_rel_p.x < -0.025 {
        let pen = -0.025 - tip_rel_p.x;
        disp.x += pen * 0.85;
        squish = squish.max((pen / 0.035).clamp(0.0, 1.0));
    }
    if elev > 0.35 && tip_rel_p.z > 0.015 && tip_rel_p.x < 0.028 {
        let pen = 0.028 - tip_rel_p.x;
        disp.x += pen * 0.78;
        squish = squish.max((pen / 0.030).clamp(0.0, 1.0));
    }

    let limit = Vec3::splat((length * 0.92).max(0.06));
    (soft_bound_vec(disp, limit), squish.clamp(0.0, 1.0), best_impact)
}
