// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Pass-through mouse skin-tap hit testing, impulse/ripple injection, and 3D Fit preview rings.

use super::*;

impl SoftTissueState {
    pub(super) fn push_wave(&mut self, hit_skel: Vec3, inward_skel: Vec3, radius: f32, initial_amp: f32) {
        let dir = inward_skel.normalize_or_zero();
        if !hit_skel.is_finite() || dir.length_squared() < 0.5 || initial_amp <= 1e-5 {
            return;
        }
        // Pick an inactive slot or overwrite the older/weaker wave.
        let slot = if !self.waves[0].active {
            0
        } else if !self.waves[1].active {
            1
        } else if self.waves[0].age >= self.waves[1].age {
            0
        } else {
            1
        };
        self.waves[slot] = ImpactWave {
            hit_skel,
            inward_skel: dir,
            radius: radius.clamp(0.025, 0.16),
            initial_amp: initial_amp.clamp(0.0, 0.042),
            age: 0.0,
            active: true,
        };
    }

    /// Ray / depth hit test against this avatar's active soft-tissue zones for pass-through mouse taps.
    /// Returns `(ray_t, zone_idx, hit_skel, inward_dir_skel)`.
    /// Collect world-space 3D boundary rings for the currently hovered/dragged tuner slider.
    pub fn preview_rings(&self, root: (Vec3, Quat), target: RingPreviewTarget, settings: &SoftTissueSettings) -> Vec<WorldRing> {
        let mut out = Vec::new();
        let push = |out: &mut Vec<WorldRing>, c_skel: Vec3, r: f32, is_core: bool| {
            if c_skel.is_finite() && r.is_finite() && r > 0.004 {
                out.push(WorldRing {
                    center: root.0 + root.1 * c_skel,
                    end: None,
                    radius: r,
                    is_core,
                });
            }
        };

        let push_cap = |out: &mut Vec<WorldRing>, a_skel: Vec3, b_skel: Vec3, r: f32, is_core: bool| {
            if a_skel.is_finite() && b_skel.is_finite() && r.is_finite() && r > 0.004 {
                let wa = root.0 + root.1 * a_skel;
                let wb = root.0 + root.1 * b_skel;
                out.push(WorldRing {
                    center: wa,
                    end: (wa.distance_squared(wb) > 1e-4).then_some(wb),
                    radius: r,
                    is_core,
                });
            }
        };

        let push_extra = |out: &mut Vec<WorldRing>, pair: [usize; 2], scale: f32, core: bool| {
            for ez in pair {
                if self.extra_valid_mask & (1u32 << ez) != 0 {
                    let eg = self.extra_gpu[ez];
                    push_cap(out, eg.pa_skel, eg.pb_skel, eg.radius * scale, core);
                }
            }
        };

        let face_src = if self.face_preview_valid {
            Some(&self.face_preview)
        } else if self.face_valid_mask != 0 {
            Some(&self.face_gpu)
        } else {
            None
        };
        let push_face = |out: &mut Vec<WorldRing>, indices: &[usize]| {
            let Some(arr) = face_src else {
                return;
            };
            for &fz in indices {
                if !self.face_preview_valid && (self.face_valid_mask & (1u32 << fz)) == 0 {
                    continue;
                }
                let fg = arr[fz];
                let r =
                    (fg.contact_r * settings.collision_clearance * face_zone_tuning(fz, settings).contact_radius_scale).clamp(0.008, 0.085);
                match fz {
                    0 | 1 => push(out, fg.pa_skel, r, false),
                    2 => push(out, fg.pa_skel.lerp(fg.pb_skel, 0.5), r, false),
                    3 => push(out, fg.pb_skel, r, false),
                    4 | 5 => {
                        let axis = fg.pb_skel.normalize_or_zero();
                        let len = fg.radius.clamp(0.024, 0.16);
                        if axis.length_squared() > 0.5 {
                            push_cap(out, fg.pa_skel, fg.pa_skel + axis * len, r, false);
                        } else {
                            push(out, fg.pa_skel, r, false);
                        }
                    }
                    _ => {}
                }
            }
        };

        let push_belly = |out: &mut Vec<WorldRing>| {
            if self.zone_valid_mask & (1u32 << 3) != 0 {
                let c = self.zone_centers_skel[3];
                let r = self.zone_radii_skel[3];
                let up = (self.zone_parent_rots[3] * Vec3::Z).normalize_or(Vec3::Z);
                let half_h = (r * 0.85).clamp(0.05, 0.13);
                push_cap(out, c - up * half_h, c + up * half_h, r, false);
            }
        };

        match target {
            RingPreviewTarget::Chest => {
                for i in [0usize, 1] {
                    if self.zone_valid_mask & (1u32 << i) != 0 {
                        push(&mut out, self.zone_centers_skel[i], self.zone_radii_skel[i], false);
                    }
                }
            }
            RingPreviewTarget::Butt => {
                if self.glute_valid {
                    for s in 0..2 {
                        push(&mut out, self.glute_centers_skel[s], self.glute_radii_skel[s], false);
                    }
                } else if self.zone_valid_mask & (1u32 << 2) != 0 {
                    push(&mut out, self.zone_centers_skel[2], self.zone_radii_skel[2], false);
                }
            }
            RingPreviewTarget::Belly => push_belly(&mut out),
            RingPreviewTarget::Thighs => push_extra(&mut out, [0, 1], 1.0, false),
            RingPreviewTarget::Hips => push_extra(&mut out, [2, 3], 1.0, false),
            RingPreviewTarget::UpperArms => push_extra(&mut out, [4, 5], 1.0, false),
            RingPreviewTarget::Calves => push_extra(&mut out, [6, 7], 1.0, false),
            RingPreviewTarget::Cheeks => push_face(&mut out, &[0, 1]),
            RingPreviewTarget::Lips => push_face(&mut out, &[2]),
            RingPreviewTarget::Nose => push_face(&mut out, &[3]),
            RingPreviewTarget::Ears => push_face(&mut out, &[4, 5]),
            RingPreviewTarget::Tail => {}
            RingPreviewTarget::Groin => {
                let g = if self.groin_gpu.active {
                    self.groin_gpu
                } else {
                    self.groin_preview
                };
                if g.length > 1e-3 && g.radius > 1e-3 {
                    push_cap(&mut out, g.base_skel, g.tip_skel, g.radius, false);
                    let base_c = g.base_skel + g.pelvis_rot * Vec3::new(-0.008, 0.0, -0.022);
                    push(&mut out, base_c, (g.radius * 0.92).max(0.018), true);
                }
            }
            RingPreviewTarget::EyeShield => {
                if settings.face_enabled && self.face_shields.eye_l.distance_squared(self.face_shields.eye_r) > 1e-6 {
                    push(&mut out, self.face_shields.eye_l, self.face_shields.eye_rad, true);
                    push(&mut out, self.face_shields.eye_r, self.face_shields.eye_rad, true);
                }
            }
            RingPreviewTarget::ArmColliders => {
                for cap in self.colliders.upper.iter().flatten() {
                    push_cap(&mut out, cap.a, cap.b, cap.radius_a, false);
                }
            }
            RingPreviewTarget::ThighColliders => {
                for cap in self.colliders.thighs.iter().flatten() {
                    push_cap(&mut out, cap.a, cap.b, cap.radius_a, false);
                }
            }
            RingPreviewTarget::AllClearance => {
                for i in [0usize, 1] {
                    if self.zone_valid_mask & (1u32 << i) != 0 {
                        push(&mut out, self.zone_centers_skel[i], self.zone_radii_skel[i], false);
                    }
                }
                push_belly(&mut out);
                if self.glute_valid {
                    for s in 0..2 {
                        push(&mut out, self.glute_centers_skel[s], self.glute_radii_skel[s], false);
                    }
                }
                push_extra(&mut out, [0, 1], 1.0, false);
                push_extra(&mut out, [2, 3], 1.0, false);
            }
            RingPreviewTarget::AntiClipCore => {
                let m = settings.pose_anticlip_margin.clamp(0.40, 0.90);
                let m_rib = (m + 0.24).clamp(0.76, 0.96);
                let m_hip = (m + 0.14).clamp(0.68, 0.92);
                if let Some(t) = self.colliders.torso {
                    push_cap(&mut out, t.a.lerp(t.b, 0.35), t.b, 0.118 * settings.collision_clearance * m_rib, true);
                    push_cap(&mut out, t.a, t.a.lerp(t.b, 0.45), 0.110 * settings.collision_clearance * settings.belly.contact_radius_scale.clamp(0.70, 1.45) * m, true);
                }
                push_extra(&mut out, [2, 3], m_hip, true);
                for cap in self.colliders.upper.iter().flatten() {
                    push_cap(&mut out, cap.a, cap.b, cap.radius_a * m, true);
                }
                for cap in self.colliders.thighs.iter().flatten() {
                    push_cap(&mut out, cap.a, cap.b, cap.radius_a * m, true);
                }
                for cap in self.colliders.calves.iter().flatten() {
                    push_cap(&mut out, cap.a, cap.b, cap.radius_a * m, true);
                }
            }
        }
        out
    }

    pub fn hit_test_tap(&self, root: (Vec3, Quat), ray: (Vec3, Vec3), depth: Option<Vec3>) -> Option<(f32, usize, Vec3, Vec3)> {
        if self.zone_valid_mask == 0 && self.extra_valid_mask == 0 && self.face_valid_mask == 0 && !(self.own && self.groin_gpu.active) {
            return None;
        }
        let inv_root = root.1.inverse();
        let ray_o_skel = inv_root * (ray.0 - root.0);
        let ray_d_skel = (inv_root * ray.1).normalize_or_zero();
        if ray_d_skel.length_squared() < 0.5 {
            return None;
        }

        let depth_t = depth.map(|p| (p - ray.0).dot(ray.1)).filter(|&t| t > 0.0 && t.is_finite());
        let depth_skel = depth.map(|p| inv_root * (p - root.0));

        let mut best: Option<(f32, usize, Vec3, Vec3)> = None;
        let test_target = |best: &mut Option<(f32, usize, Vec3, Vec3)>, zone_id: usize, c: Vec3, r: f32, is_glute: bool| {
            let tail_blocked = |pt: Vec3| -> bool {
                if !is_glute || !self.glute_valid {
                    return false;
                }
                // Tail-root guard: ignore hits directly on the upper-rear sacrum/tail socket.
                let mid = 0.5 * (self.glute_centers_skel[0] + self.glute_centers_skel[1]);
                let rel = self.zone_parent_rots[2].inverse() * (pt - mid);
                rel.z > 0.068 && rel.y.abs() < 0.055 && rel.x < -0.02
            };

            // 1. Exact GPU pixel surface point match (handles garments/mesh bodies tightly).
            if let (Some(dt), Some(ps)) = (depth_t, depth_skel) {
                if tail_blocked(ps) {
                    return;
                }
                let pick_r = if is_glute { (r * 2.15).max(0.145) } else { (r * 2.20).max(0.125) };
                if ps.distance(c) <= pick_r {
                    let to_center = (c - ps).normalize_or_zero();
                    let inward = (ray_d_skel * 0.62 + to_center * 0.38).normalize_or(ray_d_skel);
                    let score_t = if is_glute { dt + ps.distance(c) * 0.25 } else { dt };
                    if best.is_none_or(|(bt, ..)| score_t < bt) {
                        *best = Some((score_t, zone_id, ps, inward));
                    }
                    return;
                }
            }

            // 2. Analytic sphere fallback (only if not occluded by something nearer in depth).
            let sphere_r = if is_glute { (r * 1.65).max(0.115) } else { (r * 1.65).max(0.105) };
            let oc = ray_o_skel - c;
            let b = oc.dot(ray_d_skel);
            let disc = b * b - (oc.length_squared() - sphere_r * sphere_r);
            if disc >= 0.0 {
                let t_hit = -b - disc.sqrt();
                if t_hit > 0.05 && depth_t.is_none_or(|dt| t_hit <= dt + 0.14) {
                    let hit_p = ray_o_skel + ray_d_skel * t_hit;
                    if !tail_blocked(hit_p) {
                        let to_center = (c - hit_p).normalize_or_zero();
                        let inward = (ray_d_skel * 0.62 + to_center * 0.38).normalize_or(ray_d_skel);
                        if best.is_none_or(|(bt, ..)| t_hit < bt) {
                            *best = Some((t_hit, zone_id, hit_p, inward));
                        }
                    }
                }
            }
        };

        for i in 0..4 {
            if self.zone_valid_mask & (1u32 << i) == 0 || !self.zones[i].active {
                continue;
            }
            if i == 2 && self.glute_valid {
                test_target(&mut best, 2, self.glute_centers_skel[0], self.glute_radii_skel[0].max(0.065), true);
                test_target(&mut best, 4, self.glute_centers_skel[1], self.glute_radii_skel[1].max(0.065), true);
            } else {
                test_target(&mut best, i, self.zone_centers_skel[i], self.zone_radii_skel[i].max(0.045), false);
            }
        }

        // Full-body extra zones (zone_id 5..=12: L/R Thigh, L/R Flank, L/R Upper Arm, L/R Calf).
        for ez in 0..EXTRA_ZONES {
            if self.extra_valid_mask & (1u32 << ez) == 0 || !self.extras[ez].active {
                continue;
            }
            let eg = self.extra_gpu[ez];
            let zone_id = 5 + ez;
            if ez == 2 || ez == 3 {
                test_target(&mut best, zone_id, eg.pa_skel, eg.radius.max(0.065), false);
            } else {
                let seg_a = eg.pa_skel.lerp(eg.pb_skel, 0.18);
                let seg_b = eg.pa_skel.lerp(eg.pb_skel, 0.80);
                if let (Some(dt), Some(ps)) = (depth_t, depth_skel) {
                    let (closest, _) = closest_point_on_segment_t(ps, seg_a, seg_b);
                    let pick_r = (eg.radius * 2.05).max(0.095);
                    if ps.distance(closest) <= pick_r {
                        let to_axis = (closest - ps).normalize_or_zero();
                        let inward = (ray_d_skel * 0.60 + to_axis * 0.40).normalize_or(ray_d_skel);
                        let score_t = dt + ps.distance(closest) * 0.18;
                        if best.is_none_or(|(bt, ..)| score_t < bt) {
                            best = Some((score_t, zone_id, ps, inward));
                        }
                        continue;
                    }
                }
                // Analytic fallback along 3 sample spheres spanning the fleshy segment.
                for t_s in [0.28_f32, 0.50, 0.72] {
                    let c = eg.pa_skel.lerp(eg.pb_skel, t_s);
                    let sphere_r = (eg.radius * 1.45).max(0.072);
                    let oc = ray_o_skel - c;
                    let b = oc.dot(ray_d_skel);
                    let disc = b * b - (oc.length_squared() - sphere_r * sphere_r);
                    if disc >= 0.0 {
                        let t_hit = -b - disc.sqrt();
                        if t_hit > 0.05 && depth_t.is_none_or(|dt| t_hit <= dt + 0.14) {
                            let hit_p = ray_o_skel + ray_d_skel * t_hit;
                            let to_c = (c - hit_p).normalize_or_zero();
                            let inward = (ray_d_skel * 0.60 + to_c * 0.40).normalize_or(ray_d_skel);
                            if best.is_none_or(|(bt, ..)| t_hit < bt) {
                                best = Some((t_hit, zone_id, hit_p, inward));
                            }
                        }
                    }
                }
            }
        }

        // Phase 4: Precision facial & ear tap targets (eye sockets strictly excluded).
        if self.face_valid_mask != 0 {
            let shields = self.face_shields;
            let in_eye = |pt: Vec3| -> bool {
                pt.distance(shields.eye_l) < shields.eye_rad * 1.12 || pt.distance(shields.eye_r) < shields.eye_rad * 1.12
            };
            for fz in 0..FACE_ZONES {
                if self.face_valid_mask & (1u32 << fz) == 0 || !self.face[fz].active {
                    continue;
                }
                let fg = self.face_gpu[fz];
                let zone_id = 13 + fz;
                let (seg_a, seg_b, pick_r) = if fz >= 4 {
                    // Cantilevered human & long elven/fantasy ear ray.
                    (
                        fg.pa_skel + fg.pb_skel * (fg.radius * 0.15),
                        fg.pa_skel + fg.pb_skel * (fg.radius * 2.20),
                        (fg.contact_r * 1.55).max(0.026),
                    )
                } else if fz <= 1 {
                    (fg.pa_skel, fg.pa_skel, (fg.radius * 1.35).max(0.032))
                } else {
                    (fg.pa_skel, fg.pb_skel, (fg.radius * 1.45).max(0.022))
                };
                if let (Some(dt), Some(ps)) = (depth_t, depth_skel) {
                    if in_eye(ps) {
                        continue;
                    }
                    let (cl, _) = closest_point_on_segment_t(ps, seg_a, seg_b);
                    if ps.distance(cl) <= pick_r {
                        let to_c = (cl - ps).normalize_or_zero();
                        let inward = (ray_d_skel * 0.65 + to_c * 0.35).normalize_or(ray_d_skel);
                        let score_t = dt + ps.distance(cl) * 0.15;
                        if best.is_none_or(|(bt, ..)| score_t < bt) {
                            best = Some((score_t, zone_id, ps, inward));
                        }
                        continue;
                    }
                }
                let mid = 0.5 * (seg_a + seg_b);
                let sr = (pick_r * 0.90).max(0.020);
                let oc = ray_o_skel - mid;
                let b = oc.dot(ray_d_skel);
                let disc = b * b - (oc.length_squared() - sr * sr);
                if disc >= 0.0 {
                    let t_hit = -b - disc.sqrt();
                    if t_hit > 0.05 && depth_t.is_none_or(|dt| t_hit <= dt + 0.10) {
                        let hit_p = ray_o_skel + ray_d_skel * t_hit;
                        if !in_eye(hit_p) {
                            let to_c = (mid - hit_p).normalize_or_zero();
                            let inward = (ray_d_skel * 0.65 + to_c * 0.35).normalize_or(ray_d_skel);
                            if best.is_none_or(|(bt, ..)| t_hit < bt) {
                                best = Some((t_hit, zone_id, hit_p, inward));
                            }
                        }
                    }
                }
            }
        }

        // Self-only male mGroin capsule tap (zone_id = 19).
        if self.own && self.groin_gpu.active {
            let g = self.groin_gpu;
            let pick_r = (g.radius * 1.85).max(0.036);
            if let (Some(dt), Some(ps)) = (depth_t, depth_skel) {
                let (cl, _) = closest_point_on_segment_t(ps, g.base_skel, g.tip_skel);
                if ps.distance(cl) <= pick_r {
                    let to_c = (cl - ps).normalize_or_zero();
                    let inward = (ray_d_skel * 0.65 + to_c * 0.35).normalize_or(ray_d_skel);
                    let score_t = dt + ps.distance(cl) * 0.15;
                    if best.is_none_or(|(bt, ..)| score_t < bt) {
                        best = Some((score_t, 19, ps, inward));
                    }
                }
            } else {
                let mid = 0.5 * (g.base_skel + g.tip_skel);
                let sr = (g.length * 0.55 + g.radius).max(0.045);
                let oc = ray_o_skel - mid;
                let b = oc.dot(ray_d_skel);
                let disc = b * b - (oc.length_squared() - sr * sr);
                if disc >= 0.0 {
                    let t_hit = -b - disc.sqrt();
                    if t_hit > 0.05 && depth_t.is_none_or(|dt| t_hit <= dt + 0.10) {
                        let hit_p = ray_o_skel + ray_d_skel * t_hit;
                        let to_c = (mid - hit_p).normalize_or_zero();
                        let inward = (ray_d_skel * 0.65 + to_c * 0.35).normalize_or(ray_d_skel);
                        if best.is_none_or(|(bt, ..)| t_hit < bt) {
                            best = Some((t_hit, 19, hit_p, inward));
                        }
                    }
                }
            }
        }
        best
    }

    /// Inject a playful fingertip tap impulse and Tier 2 traveling surface ripple.
    /// `zone_idx`: 0 = LeftPec, 1 = RightPec, 2 = LeftButt (or shared Butt), 3 = Belly, 4 = RightButt.
    pub fn apply_tap_impulse(&mut self, zone_idx: usize, hit_skel: Vec3, inward_skel: Vec3, settings: &SoftTissueSettings) {
        let inward = inward_skel.normalize_or_zero();
        if inward.length_squared() < 0.5 || !hit_skel.is_finite() {
            return;
        }
        if zone_idx == 19 {
            if !self.own || !self.groin_gpu.active || !settings.mouse_tap_enabled {
                return;
            }
            let inv_p = self.groin_gpu.pelvis_rot.inverse();
            let n_local = (inv_p * inward).normalize_or_zero();
            let drive = (settings.intensity * settings.groin.strength).max(0.0);
            let boost = (0.65 + 0.35 * drive.powf(0.80)).min(2.8);
            let kick = (0.72 * settings.tap_strength * boost).min(5.0);
            self.groin_primary.vel =
                (self.groin_primary.vel + n_local * kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
            if settings.groin_base_pendulum > 1e-4 {
                let sec_kick = kick * 0.55 * settings.groin_base_pendulum.min(1.5);
                self.groin_secondary.vel =
                    (self.groin_secondary.vel + n_local * sec_kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
            }
            let wave_amp = (0.009 * settings.tap_strength * settings.ripple_strength * (0.75 + 0.25 * boost)).clamp(0.0, 0.026);
            if wave_amp > 0.0004 {
                self.push_wave(hit_skel, inward, settings.tap_radius.clamp(0.028, 0.065), wave_amp);
            }
            return;
        }
        if (13..13 + FACE_ZONES).contains(&zone_idx) {
            if !settings.face_enabled || !settings.face_tap_enabled {
                return;
            }
            let fz = zone_idx - 13;
            if self.face_valid_mask & (1u32 << fz) == 0 || !self.face[fz].active {
                return;
            }
            let fg = self.face_gpu[fz];
            let inv_p = fg.parent_rot.inverse();
            let n_local = (inv_p * inward).normalize_or_zero();
            let tuning = face_zone_tuning(fz, settings);
            let drive = (settings.intensity * tuning.strength).max(0.0);
            // Exact 1.0x at defaults; opens generous headroom when cranked past 1.0.
            let boost = if drive <= 1.0 {
                0.65 + 0.35 * drive
            } else {
                1.0 + (drive - 1.0).powf(1.20) * 1.15
            }
            .min(9.0);
            let (kick, wave_amp, w_rad) = match fz {
                0 | 1 => (0.28_f32, 0.0042_f32, 0.028_f32), // Cheeks
                2 => (0.20_f32, 0.0032_f32, 0.020_f32),     // Lips
                3 => (0.36_f32, 0.0026_f32, 0.018_f32),     // Nose tip elastic boop
                _ => (0.58_f32, 0.0_f32, 0.022_f32),        // Ear cantilever flick
            };
            let vel_kick = n_local * (kick * settings.face_tap_strength * boost);
            self.face[fz].vel = (self.face[fz].vel + vel_kick).clamp(Vec3::splat(-8.0), Vec3::splat(8.0));
            if wave_amp > 0.0 && settings.ripple_strength > 1e-4 {
                self.push_wave(
                    hit_skel,
                    inward,
                    w_rad,
                    (wave_amp * settings.face_tap_strength * settings.ripple_strength * boost).min(0.024),
                );
            }
            return;
        }
        if (5..5 + EXTRA_ZONES).contains(&zone_idx) {
            let ez = zone_idx - 5;
            if self.extra_valid_mask & (1u32 << ez) == 0 || !self.extras[ez].active {
                return;
            }
            let eg = self.extra_gpu[ez];
            let inv_p = eg.parent_rot.inverse();
            let n_local = (inv_p * inward).normalize_or_zero();
            let tuning = extra_zone_tuning(ez, settings);
            let drive = (settings.intensity * tuning.strength).max(0.0);
            let drive_boost = (0.65 + 0.35 * drive.powf(0.80)).min(2.6);

            // Bone-core tap: prioritize localized dimple + curved surface ripple over rigid limb shift.
            let (base_kick, base_wave, min_rad, max_rad) = match ez {
                0 | 1 => (0.95_f32, 0.0155_f32, 0.072_f32, 0.115_f32), // thighs (thick fat + muscle over femur)
                2 | 3 => (0.85_f32, 0.0135_f32, 0.062_f32, 0.100_f32), // hips / flanks over iliac crest
                4 | 5 => (0.80_f32, 0.0115_f32, 0.048_f32, 0.080_f32), // upper arms over humerus
                _ => (0.78_f32, 0.0105_f32, 0.046_f32, 0.076_f32),     // calves over tibia
            };
            let shaped_dir = if ez == 2 || ez == 3 {
                n_local * 0.52
            } else {
                let axis_local = (inv_p * (eg.pb_skel - eg.pa_skel)).normalize_or_zero();
                let ax = axis_local * n_local.dot(axis_local);
                let perp = n_local - ax;
                // Modest axial muscle shiver + damped transverse compression/flank-bulge (never rigid shift).
                ax * 0.58 + perp * 0.44
            };
            let kick = (base_kick * settings.tap_strength * drive_boost).min(3.8);
            self.extras[ez].vel = (self.extras[ez].vel + shaped_dir * kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));

            let wave_amp = (base_wave * settings.tap_strength * settings.ripple_strength * (0.75 + 0.25 * drive_boost)).clamp(0.0, 0.038);
            if wave_amp > 0.0004 {
                let rad = (settings.tap_radius * 1.25).clamp(min_rad, max_rad);
                self.push_wave(hit_skel, inward, rad, wave_amp);
            }
            return;
        }
        if (zone_idx == 2 || zone_idx == 4) && self.glute_valid && self.zones[2].active {
            let primary = usize::from(zone_idx == 4);
            let other = 1 - primary;
            let inv_p = self.zone_parent_rots[2].inverse();
            let n_local = (inv_p * inward).normalize_or_zero();
            let backing = n_local.dot(Vec3::new(0.78, 0.0, 0.62).normalize()).clamp(0.0, 1.0);
            let butt_drive = (settings.intensity * settings.butt.strength * 0.60).max(0.0);
            let drive_boost = (0.65 + 0.35 * butt_drive.powf(0.80)).min(2.6);
            let kick = (1.25 * (0.68 + 0.42 * (1.0 - backing)) * settings.tap_strength * drive_boost).min(5.5);
            self.glutes[primary].vel =
                (self.glutes[primary].vel + n_local * kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
            let sym = 0.04 + 0.30 * settings.glute_bridge.clamp(0.0, 1.0);
            self.glutes[other].vel =
                (self.glutes[other].vel + n_local * (kick * sym)).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
            self.zones[2].vel = 0.5 * (self.glutes[0].vel + self.glutes[1].vel);

            let wave_amp =
                (0.015 * settings.tap_strength * settings.ripple_strength * (0.82 + 0.35 * backing) * (0.75 + 0.25 * drive_boost))
                    .clamp(0.0, 0.038);
            if wave_amp > 0.0004 {
                self.push_wave(hit_skel, inward, settings.tap_radius.max(0.068), wave_amp);
            }
            return;
        }

        if zone_idx >= 4 || !self.zones[zone_idx].active {
            return;
        }
        let zone = Zone::ALL[zone_idx];
        let inv_p = self.zone_parent_rots[zone_idx].inverse();
        let n_local = (inv_p * inward).normalize_or_zero();
        let backing = match zone {
            Zone::LeftPec | Zone::RightPec => (-n_local.x).clamp(0.0, 1.0),
            Zone::Butt => n_local.dot(Vec3::new(0.78, 0.0, 0.62).normalize()).clamp(0.0, 1.0),
            Zone::Belly => (-n_local.x).clamp(0.0, 1.0),
        };

        let zone_str = match zone {
            Zone::LeftPec | Zone::RightPec => settings.chest.strength,
            Zone::Butt => settings.butt.strength,
            Zone::Belly => settings.belly.strength,
        };
        let zone_drive = (settings.intensity * zone_str).max(0.0);
        let drive_boost = (0.65 + 0.35 * zone_drive.powf(0.80)).min(2.6);

        // Cohesive push on free sides, snappier dimple & rebound on backed walls.
        let kick = (0.85 * (0.65 + 0.45 * (1.0 - backing)) * settings.tap_strength * drive_boost).min(5.5);
        self.zones[zone_idx].vel =
            (self.zones[zone_idx].vel + n_local * kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));

        let wave_amp = (0.0115 * settings.tap_strength * settings.ripple_strength * (0.80 + 0.35 * backing) * (0.75 + 0.25 * drive_boost))
            .clamp(0.0, 0.038);
        if wave_amp > 0.0004 {
            self.push_wave(hit_skel, inward, settings.tap_radius, wave_amp);
        }
    }
}

/// Per-avatar enhanced soft-tissue simulation state.
/// Which contact-radius or protection boundary is currently being previewed on the avatar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingPreviewTarget {
    Chest,
    Butt,
    Belly,
    Thighs,
    Hips,
    UpperArms,
    Calves,
    Cheeks,
    Lips,
    Nose,
    Ears,
    EyeShield,
    ArmColliders,
    ThighColliders,
    AllClearance,
    AntiClipCore,
    Groin,
    Tail,
}

/// A world-space 3D boundary ring rendered client-side in the UI accent color.
#[derive(Clone, Copy, Debug)]
pub struct WorldRing {
    pub center: Vec3,
    /// When `Some(end)`, renders as 3 wrapped capsule cuffs along `center -> end` (arms, legs, torso).
    pub end: Option<Vec3>,
    pub radius: f32,
    pub is_core: bool,
}
