// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Driven morph weights, Tier 2 modal ROM coordinates, and 33-matrix GPU palette packing.

use super::*;

impl SoftTissueState {
    /// Emit driven parameter weights for SL classic/system body vertex morphs (`live_morphs.rs`).
    pub fn driven_weights(
        &self,
        physics_rig: &PhysicsRig,
        soft_rig: &SoftTissueRig,
        params: &Params,
        settings: &SoftTissueSettings,
        out: &mut Vec<(i32, f32)>,
    ) {
        out.clear();
        let materials = build_materials(physics_rig, soft_rig, params, settings, self.submersion);
        let avg_pec = 0.5 * (self.interpolated_disp(Zone::LeftPec) + self.interpolated_disp(Zone::RightPec));
        let butt = self.interpolated_disp(Zone::Butt);
        let belly = self.interpolated_disp(Zone::Belly);

        let mapped: [(usize, f32, f32); 6] = [
            (0, -avg_pec.x, materials[0].max_amp.x),
            (1, -avg_pec.z, materials[0].max_amp.z),
            (2, -avg_pec.y, materials[0].max_amp.y),
            (3, butt.z, materials[2].max_amp.z),
            (4, -butt.y, materials[2].max_amp.y),
            (5, belly.z, materials[3].max_amp.z),
        ];

        let locked_chest = (self.locked_zones & 0b0011) != 0;
        let locked_butt = (self.locked_zones & 0b0100) != 0;
        let locked_belly = (self.locked_zones & 0b1000) != 0;
        let motions = params.motions();
        for (motion_idx, disp, amp) in mapped {
            let zone_locked = match motion_idx {
                0..=2 => locked_chest,
                3..=4 => locked_butt,
                _ => locked_belly,
            };
            if zone_locked {
                continue;
            }
            let Some(b) = motions[motion_idx] else {
                continue;
            };
            let user = physics_rig.motion_user(motion_idx);
            let norm = if amp > 1e-5 {
                (user + 0.5 * (disp / amp)).clamp(0.0, 1.0)
            } else {
                user
            };
            physics_rig.driven_weights_for(motion_idx, norm, b.max_effect, params.is_male(), out);
        }
    }

    /// Produce normalized Tier 2 modal coordinates (droop, apex lag, radial bulge, shear wave)
    /// for each of the four zones.
    #[allow(dead_code)]
    pub fn modal_frame(
        &self,
        physics_rig: &PhysicsRig,
        soft_rig: &SoftTissueRig,
        params: &Params,
        settings: &SoftTissueSettings,
    ) -> ModalFrame {
        if settings.tier != SoftTissueTier::ModalRom || !settings.active() {
            return ModalFrame::default();
        }
        let materials = build_materials(physics_rig, soft_rig, params, settings, self.submersion);
        let mut frame = ModalFrame {
            active: false,
            modes: [[0.0; 4]; 4],
        };
        for (i, zone) in Zone::ALL.iter().copied().enumerate() {
            if !self.zones[i].active || !materials[i].enabled {
                continue;
            }
            let disp = self.interpolated_disp(zone) + self.zones[i].contact_disp;
            let vel = self.interpolated_vel(zone);
            // Physical floor prevents small SL wearable max_amp (especially Belly x/y)
            // from magnifying sub-millimeter idle tremor into visible Tier 2 surface buzz.
            let phys_floor = match zone {
                Zone::LeftPec | Zone::RightPec => (materials[i].contact_radius * 0.42).max(0.022),
                Zone::Butt => (materials[i].contact_radius * 0.42).max(0.032),
                Zone::Belly => (materials[i].contact_radius * 0.48).max(0.038),
            };
            let amp = materials[i].max_amp.max(Vec3::splat(phys_floor));
            let t = self.zones[i].contact_tensor;
            let contact_bulge = (t.x_axis.x + t.y_axis.y + t.z_axis.z).clamp(0.0, 1.0);

            let gate_d = |d: f32| -> f32 {
                let d2 = d * d;
                d * (d2 / (d2 + 0.0015 * 0.0015))
            };
            let vz2 = vel.z * vel.z;
            let eff_vz = vel.z * (vz2 / (vz2 + 0.06 * 0.06));

            let droop = (-disp.z / amp.z).clamp(-1.0, 1.0);
            let apex_lag = (-eff_vz / (amp.z * 16.0)).clamp(-1.0, 1.0);
            let bulge_x = if zone == Zone::Butt { gate_d(disp.x) } else { -gate_d(disp.x) };
            let bulge = ((bulge_x / amp.x) + contact_bulge).clamp(-1.0, 1.0);
            let sway = (gate_d(disp.y) / amp.y).clamp(-1.0, 1.0);
            frame.modes[i] = [droop, apex_lag, bulge, sway];
            frame.active = true;
        }
        frame
    }

    /// Pack the 8-matrix `AVATAR_SOFT_TISSUE` GPU block for Tier 2 WGSL evaluation
    /// (`object.wgsl` + `rt_pose.wgsl`). Returns all zeroes when Tier 2 is inactive
    /// so the shader skips evaluation in a single sentinel check (`m[3][3] != AVATAR_SNOW_MARK`).
    pub fn gpu_block(
        &self,
        physics_rig: &PhysicsRig,
        soft_rig: &SoftTissueRig,
        params: &Params,
        settings: &SoftTissueSettings,
    ) -> [[[f32; 4]; 4]; aurora_render::AVATAR_SOFT_TISSUE_ENTRIES as usize] {
        self.gpu_blocks(physics_rig, soft_rig, params, settings).0
    }

    /// Pack Channel 0 (BODY, 33 matrices) and optional Channel 1 (EXTRA, 14 matrices:
    /// up to 16 unquantized tapered capsules with outer-fringe fades and up to 8 merged world planes).
    pub fn gpu_blocks(
        &self,
        physics_rig: &PhysicsRig,
        soft_rig: &SoftTissueRig,
        params: &Params,
        settings: &SoftTissueSettings,
    ) -> (
        [[[f32; 4]; 4]; aurora_render::AVATAR_SOFT_TISSUE_ENTRIES as usize],
        Option<[[[f32; 4]; 4]; aurora_render::AVATAR_PHYSICS_EXTRA_ENTRIES as usize]>,
    ) {
        let mut extra_out: Option<[[[f32; 4]; 4]; aurora_render::AVATAR_PHYSICS_EXTRA_ENTRIES as usize]> = None;
        let out: [[[f32; 4]; 4]; aurora_render::AVATAR_SOFT_TISSUE_ENTRIES as usize] = (|| {
        let mut out = [[[0.0_f32; 4]; 4]; aurora_render::AVATAR_SOFT_TISSUE_ENTRIES as usize];
        let groin_active = self.own && self.groin_gpu.active;
        if settings.tier != SoftTissueTier::ModalRom
            || !settings.active()
            || (self.zone_valid_mask == 0 && self.extra_valid_mask == 0 && self.face_valid_mask == 0 && !groin_active)
        {
            return out;
        }
        let modal = self.modal_frame(physics_rig, soft_rig, params, settings);
        if !modal.active && self.extra_valid_mask == 0 && self.face_valid_mask == 0 && !groin_active {
            return out;
        }

        // Gather closest active capsules (own limbs + nearby avatars) ranked by clearance to any active zone.
        let mut ranked_caps: Vec<(f32, LimbCapsule, bool, bool)> = Vec::with_capacity(32);
        if settings.collisions_enabled && settings.gpu_indentation > 1e-4 {
            let mut consider = |cap: LimbCapsule, skip_ez: Option<usize>, soft_limb: bool| {
                let mut best_gap = f32::INFINITY;
                for i in 0..4 {
                    if self.zone_valid_mask & (1u32 << i) == 0 {
                        continue;
                    }
                    if i == 2 && self.glute_valid {
                        for s in 0..2 {
                            let c = self.glute_centers_skel[s];
                            let r = self.glute_radii_skel[s];
                            let (closest, t) = closest_point_on_segment_t(c, cap.a, cap.b);
                            let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
                            let gap = c.distance(closest) - (cap_r + r);
                            if gap < best_gap {
                                best_gap = gap;
                            }
                        }
                        continue;
                    }
                    let c = self.zone_centers_skel[i];
                    let r = self.zone_radii_skel[i];
                    let (closest, t) = closest_point_on_segment_t(c, cap.a, cap.b);
                    let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
                    let gap = c.distance(closest) - (cap_r + r);
                    if gap < best_gap {
                        best_gap = gap;
                    }
                }
                for ez in 0..EXTRA_ZONES {
                    if skip_ez == Some(ez) || self.extra_valid_mask & (1u32 << ez) == 0 {
                        continue;
                    }
                    let eg = self.extra_gpu[ez];
                    let gap = if ez == 2 || ez == 3 {
                        let (closest, t) = closest_point_on_segment_t(eg.pa_skel, cap.a, cap.b);
                        let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
                        eg.pa_skel.distance(closest) - (cap_r + eg.radius)
                    } else {
                        let ea = eg.pa_skel.lerp(eg.pb_skel, 0.16);
                        let eb = eg.pa_skel.lerp(eg.pb_skel, 0.86);
                        let (pe, pt) = groin_segment_closest(ea, eb, cap.a, cap.b);
                        let ab = cap.b - cap.a;
                        let tc = if ab.length_squared() > 1e-8 {
                            ((pt - cap.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * tc;
                        pe.distance(pt) - (cap_r + eg.radius)
                    };
                    if gap < best_gap {
                        best_gap = gap;
                    }
                }
                if groin_active {
                    let g = self.groin_gpu;
                    let (pg, pt) = groin_segment_closest(g.base_skel, g.tip_skel, cap.a, cap.b);
                    let ab = cap.b - cap.a;
                    let tc = if ab.length_squared() > 1e-8 {
                        ((pt - cap.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * tc;
                    best_gap = best_gap.min(pg.distance(pt) - (cap_r + g.radius));
                }
                for fz in 0..FACE_ZONES {
                    if self.face_valid_mask & (1u32 << fz) == 0 {
                        continue;
                    }
                    let fg = self.face_gpu[fz];
                    let fb = if fz < 4 {
                        fg.pb_skel
                    } else {
                        fg.pa_skel + fg.pb_skel * (fg.contact_r * 2.5).max(0.06)
                    };
                    let (pf, pt) = groin_segment_closest(fg.pa_skel, fb, cap.a, cap.b);
                    let ab = cap.b - cap.a;
                    let tc = if ab.length_squared() > 1e-8 {
                        ((pt - cap.a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * tc;
                    best_gap = best_gap.min(pf.distance(pt) - (cap_r + fg.contact_r));
                }
                if best_gap < 0.095 {
                    let clean = LimbCapsule {
                        radius_a: cap.radius_a.abs(),
                        radius_b: cap.radius_b.abs(),
                        ..cap
                    };
                    ranked_caps.push((best_gap, clean, false, soft_limb));
                }
            };
            let ez_active = |ez: usize| (self.extra_valid_mask & (1u32 << ez)) != 0;
            let soft_on = settings.soft_pair_midplane;
            for (i, cap) in self.colliders.upper.iter().enumerate() {
                if let Some(c) = cap {
                    let skip = if i < 2 { Some(4 + i) } else { None };
                    let soft = soft_on && skip.is_some_and(ez_active);
                    consider(*c, skip, soft);
                }
            }
            for cap in self.colliders.fingers.iter().flatten() {
                consider(*cap, None, false);
            }
            for (i, cap) in self.colliders.thighs.iter().enumerate() {
                if let Some(c) = cap {
                    consider(*c, Some(i), soft_on && ez_active(i));
                }
            }
            for (i, cap) in self.colliders.calves.iter().enumerate() {
                if let Some(c) = cap {
                    consider(*c, Some(6 + i), soft_on && ez_active(6 + i));
                }
            }
            for cap in &self.external_capsules {
                consider(*cap, None, soft_on && cap.soft_limb);
            }
            // Own torso capsule: only ranked against upper arms (ez 4/5) and flagged via negative radius_a.
            if let Some(torso) = self.colliders.torso {
                let mut best_arm_gap = f32::INFINITY;
                for ez in [4usize, 5usize] {
                    if self.extra_valid_mask & (1u32 << ez) == 0 {
                        continue;
                    }
                    let eg = self.extra_gpu[ez];
                    let c = eg.pa_skel.lerp(eg.pb_skel, 0.48);
                    let (closest, t) = closest_point_on_segment_t(c, torso.a, torso.b);
                    let cap_r = torso.radius_a + (torso.radius_b - torso.radius_a) * t;
                    best_arm_gap = best_arm_gap.min(c.distance(closest) - (cap_r + eg.radius));
                }
                if best_arm_gap < 0.065 {
                    ranked_caps.push((
                        best_arm_gap,
                        LimbCapsule {
                            radius_a: torso.radius_a.abs(),
                            radius_b: torso.radius_b.abs(),
                            ..torso
                        },
                        true,
                        false,
                    ));
                }
            }
            // Active penetrations (gap < 0) always win GPU slots ahead of near-misses in crowded scenes.
            ranked_caps.sort_by(|a, b| {
                let a_hit = a.0 < 0.0;
                let b_hit = b.0 < 0.0;
                b_hit.cmp(&a_hit).then_with(|| a.0.total_cmp(&b.0))
            });
            ranked_caps.truncate(16);
        }

        // Gather up to 2 closest world contact planes (walls, beds, furniture, terrain),
        // merging coplanar hits across Butt + Thighs/Calves into shared 12-bit zone masks.
        let mut cand_planes: Vec<(f32, ContactPlane, f32, u32)> = Vec::with_capacity(self.world_planes.len());
        if settings.collisions_enabled && settings.gpu_indentation > 1e-4 {
            for plane in &self.world_planes {
                let z_raw = plane.zone as usize;
                let (dist, r, bit) = if z_raw < 4 {
                    if self.zone_valid_mask & (1u32 << z_raw) == 0 {
                        continue;
                    }
                    let (d, r) = if z_raw == 2 && self.glute_valid {
                        let r0 = self.glute_radii_skel[0];
                        let d0 = (self.glute_centers_skel[0] - plane.point).dot(plane.normal);
                        let d1 = (self.glute_centers_skel[1] - plane.point).dot(plane.normal);
                        (d0.min(d1), r0)
                    } else {
                        let c = self.zone_centers_skel[z_raw];
                        let r = self.zone_radii_skel[z_raw];
                        ((c - plane.point).dot(plane.normal), r)
                    };
                    (d, r, 1u32 << z_raw)
                } else if z_raw == 18 {
                    if !groin_active {
                        continue;
                    }
                    let g = self.groin_gpu;
                    let mid = g.base_skel.lerp(g.tip_skel, 0.55);
                    ((mid - plane.point).dot(plane.normal), g.radius, 1u32 << 18)
                } else {
                    let ez = z_raw - 4;
                    if ez >= EXTRA_ZONES || self.extra_valid_mask & (1u32 << ez) == 0 {
                        continue;
                    }
                    let eg = self.extra_gpu[ez];
                    let c = if ez == 2 || ez == 3 {
                        eg.pa_skel
                    } else {
                        eg.pa_skel.lerp(eg.pb_skel, 0.45)
                    };
                    ((c - plane.point).dot(plane.normal), eg.radius, 1u32 << z_raw)
                };
                if dist < r + 0.05 {
                    cand_planes.push((dist - r, *plane, r * 2.6, bit));
                }
            }
            cand_planes.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        // Merge coplanar planes (e.g. ground/chair hitting Butt + Thighs + Calves + Flanks) up to 4 planes.
        let mut ranked_planes: Vec<(Vec3, Vec3, f32, u32)> = Vec::with_capacity(8);
        for (_, plane, disk_r, bit) in cand_planes {
            if let Some(slot) = ranked_planes
                .iter_mut()
                .find(|(pt, n, _, _)| n.dot(plane.normal) > 0.92 && (plane.point - *pt).dot(*n).abs() < 0.055)
            {
                let sep = slot.0.distance(plane.point);
                slot.0 = 0.5 * (slot.0 + plane.point);
                slot.1 = (slot.1 + plane.normal).normalize_or(slot.1);
                slot.2 = (slot.2.max(disk_r) + sep * 0.58).min(0.85);
                slot.3 |= bit;
            } else if ranked_planes.len() < 8 {
                ranked_planes.push((plane.point, plane.normal, disk_r, bit));
            }
        }

        if settings.collisions_enabled && settings.world_collisions && settings.gpu_indentation > 1e-4 && self.face_valid_mask != 0 {
            for plane in &self.world_planes {
                if !(12..12 + FACE_ZONES as u8).contains(&plane.zone) {
                    continue;
                }
                let fz = (plane.zone - 12) as usize;
                if self.face_valid_mask & (1u32 << fz) == 0 {
                    continue;
                }
                let bit = 1u32 << (plane.zone as u32);
                let disk_r = (self.face_gpu[fz].contact_r * 2.4).clamp(0.06, 0.16);
                if let Some(slot) = ranked_planes
                    .iter_mut()
                    .find(|(pt, n, _, _)| n.dot(plane.normal) > 0.92 && (plane.point - *pt).dot(*n).abs() < 0.055)
                {
                    let sep = slot.0.distance(plane.point);
                    slot.0 = 0.5 * (slot.0 + plane.point);
                    slot.1 = (slot.1 + plane.normal).normalize_or(slot.1);
                    slot.2 = (slot.2.max(disk_r) + sep * 0.58).min(0.85);
                    slot.3 |= bit;
                } else if ranked_planes.len() < 8 {
                    ranked_planes.push((plane.point, plane.normal, disk_r, bit));
                }
            }
        }

        let cap_count = ranked_caps.len();
        let plane_count = ranked_planes.len();
        let indent_strength = if settings.collisions_enabled {
            (settings.gpu_indentation * settings.collision_deform).clamp(0.0, 2.5)
        } else {
            0.0
        };

        // Matrix +0: Header
        out[0] = [
            [
                soft_rig.volumes[0] as f32,
                soft_rig.volumes[1] as f32,
                soft_rig.volumes[2] as f32,
                soft_rig.volumes[3] as f32,
            ],
            [cap_count as f32, plane_count as f32, indent_strength, settings.modal_strength],
            [
                settings.poisson_ratio,
                settings.collision_softness,
                settings.gpu_rim_bulge,
                self.zone_valid_mask as f32,
            ],
            [
                soft_rig.parents[0] as f32,
                soft_rig.parents[1] as f32,
                settings.free_push_ratio,
                aurora_render::AVATAR_SNOW_MARK,
            ],
        ];

        // Matrix +1: Zone centers & skin radii in skeleton space
        for i in 0..4 {
            let c = self.zone_centers_skel[i];
            out[1][i] = [c.x, c.y, c.z, self.zone_radii_skel[i]];
        }

        // Matrix +2: modal coordinates (droop, lag, bulge, sway).
        out[2] = modal.modes;

        // Channel 1 (`PHYSICS_CHANNEL_EXTRA`): up to 16 unquantized capsules + fringe fades + 8 world planes.
        // Matrices +3, +4..+7, and +19 in Channel 0 stay clean zeroes for future body expansion.
        if cap_count > 0 || plane_count > 0 {
            let mut ext = [[[0.0f32; 4]; 4]; aurora_render::AVATAR_PHYSICS_EXTRA_ENTRIES as usize];
            let mut torso_mask = 0u32;
            let mut soft_mask = 0u32;
            for (k, &(gap, ref cap, is_torso, is_soft)) in ranked_caps.iter().enumerate() {
                if is_torso {
                    torso_mask |= 1u32 << k;
                }
                if is_soft {
                    soft_mask |= 1u32 << k;
                }
                let (fade_in, fade_out) = if is_torso { (0.038f32, 0.065f32) } else { (0.055f32, 0.095f32) };
                let fade = if gap <= fade_in {
                    1.0
                } else if gap >= fade_out {
                    0.0
                } else {
                    let t = ((gap - fade_in) / (fade_out - fade_in)).clamp(0.0, 1.0);
                    1.0 - t * t * (3.0 - 2.0 * t)
                };
                ext[1][k / 4][k % 4] = fade;
                let m_idx = 2 + k / 2;
                let col = (k % 2) * 2;
                ext[m_idx][col] = [cap.a.x, cap.a.y, cap.a.z, cap.radius_a];
                ext[m_idx][col + 1] = [cap.b.x, cap.b.y, cap.b.z, cap.radius_b];
            }
            for (p_idx, (pt, norm, disk_r, zmask)) in ranked_planes.iter().enumerate() {
                let m_idx = 10 + p_idx / 2;
                let col = (p_idx % 2) * 2;
                ext[m_idx][col] = [pt.x, pt.y, pt.z, *disk_r];
                ext[m_idx][col + 1] = [norm.x, norm.y, norm.z, *zmask as f32];
            }
            ext[0][0] = [
                cap_count as f32,
                plane_count as f32,
                torso_mask as f32,
                soft_mask as f32,
            ];
            ext[0][1] = [aurora_render::AVATAR_SNOW_MARK, 0.0, 0.0, 0.0];
            extra_out = Some(ext);
        }

        // Matrix +8: Up to 2 active traveling impact/tap surface waves (2 columns per wave)
        for wi in 0..2 {
            let w = self.waves[wi];
            if !w.active || w.initial_amp <= 1e-5 {
                continue;
            }
            let cur_amp = w.initial_amp * (-settings.ripple_decay * w.age).exp();
            if cur_amp > 0.00025 {
                let phase = w.age * 24.0;
                let nv = w.inward_skel * cur_amp;
                out[8][wi * 2] = [w.hit_skel.x, w.hit_skel.y, w.hit_skel.z, w.radius];
                out[8][wi * 2 + 1] = [nv.x, nv.y, nv.z, phase];
            }
        }

        // Matrix +9: Bilateral Left/Right Glute field (clothing-safe smooth midline + tail guard)
        if self.glute_valid && (self.zone_valid_mask & (1u32 << 2)) != 0 {
            let p_rot_m = Mat3::from_quat(self.zone_parent_rots[2]);
            let avg_local = 0.5 * (self.glute_disp_locals[0] + self.glute_disp_locals[1]);
            let diff_local = 0.5 * (self.glute_disp_locals[0] - self.glute_disp_locals[1]);
            let avg_skel = p_rot_m * avg_local;
            let diff_skel = p_rot_m * diff_local;
            let amp_ref = (self.glute_radii_skel[0] * 0.35).max(0.018);
            let diff_mode = (-diff_local.z / amp_ref).clamp(-2.0, 2.0);
            let lc = self.glute_centers_skel[0];
            let rc = self.glute_centers_skel[1];
            out[9][0] = [lc.x, lc.y, lc.z, self.glute_radii_skel[0]];
            let mid_half = 0.022 + 0.024 * settings.glute_bridge.clamp(0.0, 1.0);
            out[9][1] = [rc.x, rc.y, rc.z, mid_half];
            out[9][2] = [diff_skel.x, diff_skel.y, diff_skel.z, 1.0];
            out[9][3] = [avg_skel.x, avg_skel.y, avg_skel.z, diff_mode];
        }

        // Matrix +10..+18: Full-body extra zones and PELVIS joint ID
        if self.extra_valid_mask != 0 || groin_active {
            let j_or_none = |opt: Option<usize>| opt.unwrap_or(65535) as f32;
            out[10] = [
                [
                    j_or_none(soft_rig.left_hip),
                    j_or_none(soft_rig.l_upper_leg),
                    j_or_none(soft_rig.right_hip),
                    j_or_none(soft_rig.r_upper_leg),
                ],
                [
                    j_or_none(soft_rig.left_shoulder),
                    j_or_none(soft_rig.l_upper_arm),
                    j_or_none(soft_rig.right_shoulder),
                    j_or_none(soft_rig.r_upper_arm),
                ],
                [
                    j_or_none(soft_rig.left_knee),
                    j_or_none(soft_rig.l_lower_leg),
                    j_or_none(soft_rig.right_knee),
                    j_or_none(soft_rig.r_lower_leg),
                ],
                [
                    j_or_none(soft_rig.left_handle),
                    j_or_none(soft_rig.right_handle),
                    j_or_none(soft_rig.pelvis_vol),
                    self.extra_valid_mask as f32,
                ],
            ];
        }
        if self.extra_valid_mask != 0 {
            for ez in 0..EXTRA_ZONES {
                if self.extra_valid_mask & (1u32 << ez) == 0 {
                    continue;
                }
                let eg = self.extra_gpu[ez];
                let ez_cstr = extra_zone_tuning(ez, settings).contact_strength;
                out[11 + ez] = [
                    [eg.pa_skel.x, eg.pa_skel.y, eg.pa_skel.z, eg.radius],
                    [eg.pb_skel.x, eg.pb_skel.y, eg.pb_skel.z, eg.side],
                    [eg.disp_skel.x, eg.disp_skel.y, eg.disp_skel.z, eg.squish],
                    [eg.bias_dir_skel.x, eg.bias_dir_skel.y, eg.bias_dir_skel.z, ez_cstr],
                ];
            }
        }

        // Matrices +20..+29: Phase 4 facial & cartilage block (zero drift at rest, strict eye/teeth/skull shields)
        if self.face_valid_mask != 0 {
            let mut allow_bits = [0u32; 9];
            let or_bits = |dst: &mut [u32; 9], src: &[u32; 9]| {
                for i in 0..9 {
                    dst[i] |= src[i];
                }
            };
            if self.face_valid_mask & 0b0011 != 0 {
                or_bits(&mut allow_bits, &soft_rig.face_head_bits);
            }
            if self.face_valid_mask & 0b0100 != 0 {
                or_bits(&mut allow_bits, &soft_rig.face_head_bits);
                or_bits(&mut allow_bits, &soft_rig.face_lip_upper_bits);
                or_bits(&mut allow_bits, &soft_rig.face_lip_lower_bits);
            }
            if self.face_valid_mask & 0b1000 != 0 {
                or_bits(&mut allow_bits, &soft_rig.face_head_bits);
                or_bits(&mut allow_bits, &soft_rig.face_nose_bits);
            }
            if self.face_valid_mask & 0b01_0000 != 0 {
                or_bits(&mut allow_bits, &soft_rig.face_ear_l_bits);
            }
            if self.face_valid_mask & 0b10_0000 != 0 {
                or_bits(&mut allow_bits, &soft_rig.face_ear_r_bits);
            }

            out[20] = pack_288_bits(&soft_rig.face_lock_bits);
            out[21] = pack_288_bits(&allow_bits);

            let j_or_none = |opt: Option<usize>| opt.unwrap_or(65535) as f32;
            let sh = self.face_shields;
            out[22] = [
                [sh.eye_l.x, sh.eye_l.y, sh.eye_l.z, sh.eye_rad],
                [sh.eye_r.x, sh.eye_r.y, sh.eye_r.z, self.face_valid_mask as f32],
                [sh.skull_c.x, sh.skull_c.y, sh.skull_c.z, sh.skull_r],
                [
                    j_or_none(soft_rig.ear1_left),
                    j_or_none(soft_rig.ear2_left),
                    j_or_none(soft_rig.ear1_right),
                    j_or_none(soft_rig.ear2_right),
                ],
            ];
            out[23] = [
                [sh.head_fwd.x, sh.head_fwd.y, sh.head_fwd.z, j_or_none(soft_rig.head)],
                [sh.head_up.x, sh.head_up.y, sh.head_up.z, sh.lip_press],
                [sh.lip_mid.x, sh.lip_mid.y, sh.lip_mid.z, sh.lip_puff],
                [sh.lip_up.x, sh.lip_up.y, sh.lip_up.z, sh.lip_half_w],
            ];

            for fz in 0..FACE_ZONES {
                if self.face_valid_mask & (1u32 << fz) == 0 {
                    continue;
                }
                let fg = self.face_gpu[fz];
                let drive = (settings.intensity * face_zone_tuning(fz, settings).strength).max(0.0);
                let contact_headroom = if drive <= 1.0 {
                    drive.clamp(0.35, 1.0)
                } else {
                    (1.0 + (drive - 1.0).powf(0.85) * 0.45).min(2.6)
                };
                let fit_contact_r =
                    (fg.contact_r * settings.collision_clearance * face_zone_tuning(fz, settings).contact_radius_scale).clamp(0.008, 0.085);
                out[24 + fz] = [
                    [fg.pa_skel.x, fg.pa_skel.y, fg.pa_skel.z, fg.radius],
                    [fg.pb_skel.x, fg.pb_skel.y, fg.pb_skel.z, fit_contact_r],
                    [fg.disp_skel.x, fg.disp_skel.y, fg.disp_skel.z, fg.squish],
                    [fg.out_dir_skel.x, fg.out_dir_skel.y, fg.out_dir_skel.z, contact_headroom],
                ];
            }
        }

        // Self-only male mGroin GPU payload (slots +30..+32).
        if groin_active {
            let g = self.groin_gpu;
            let p_fwd = (g.pelvis_rot * Vec3::X).normalize_or(Vec3::X);
            let p_side = (g.pelvis_rot * Vec3::Y).normalize_or(Vec3::Y);
            let p_up = (g.pelvis_rot * Vec3::Z).normalize_or(Vec3::Z);
            let drive = (settings.intensity * settings.groin.strength).max(0.0);
            let headroom = if drive <= 1.0 {
                drive.clamp(0.35, 1.0)
            } else {
                (1.0 + (drive - 1.0).powf(0.85) * 0.45).min(2.4)
            };
            out[30] = [
                [g.base_skel.x, g.base_skel.y, g.base_skel.z, g.radius],
                [g.tip_skel.x, g.tip_skel.y, g.tip_skel.z, g.length],
                [g.axis_skel.x, g.axis_skel.y, g.axis_skel.z, g.elevation],
                [g.joint_idx as f32, g.attach_idx as f32, 1.0, g.squish],
            ];
            out[31] = [
                [
                    g.primary_disp_skel.x,
                    g.primary_disp_skel.y,
                    g.primary_disp_skel.z,
                    settings.groin_base_pendulum,
                ],
                [
                    g.secondary_disp_skel.x,
                    g.secondary_disp_skel.y,
                    g.secondary_disp_skel.z,
                    indent_strength,
                ],
                [p_fwd.x, p_fwd.y, p_fwd.z, settings.gpu_rim_bulge],
                [p_up.x, p_up.y, p_up.z, settings.modal_strength],
            ];
            out[32] = [
                [
                    headroom,
                    settings.groin_pose_stiffness,
                    settings.collision_softness,
                    settings.poisson_ratio,
                ],
                [p_side.x, p_side.y, p_side.z, settings.ripple_strength],
                [0.0; 4],
                [0.0; 4],
            ];
        }

        // Unconditional contact-model tuning parameters (col3.w = 1.0 sentinel).
        out[32][2] = [
            settings.contact_flatness,
            settings.contact_compliance,
            settings.contact_bone_depth,
            settings.contact_lateral_spread,
        ];
        let pack_cstr = |v: f32| -> u32 { (v.clamp(0.0, 2.0) * 100.0).round() as u32 };
        let classic_cstr_packed = pack_cstr(settings.chest.contact_strength)
            | (pack_cstr(settings.butt.contact_strength) << 8)
            | (pack_cstr(settings.belly.contact_strength) << 16);
        out[32][3] = [
            settings.contact_joint_reach,
            settings.contact_collar_suppress,
            classic_cstr_packed as f32,
            1.0,
        ];

        out
        })();
        (out, extra_out)
    }
}

/// Compact Tier 2 modal coordinates (4 zones × 4 modes: droop, apex lag, bulge, ripple).
/// Ready to pack into `palettes[base + AVATAR_SOFT_TISSUE]` when Tier 2 WGSL is wired.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModalFrame {
    pub active: bool,
    pub modes: [[f32; 4]; 4],
}

pub(super) fn pack_288_bits(bits: &[u32; 9]) -> [[f32; 4]; 4] {
    let mut out = [[0.0_f32; 4]; 4];
    for chunk in 0..16usize {
        let mut word = 0u32;
        for b in 0..18usize {
            let idx = chunk * 18 + b;
            if (bits[idx / 32] & (1u32 << (idx % 32))) != 0 {
                word |= 1u32 << b;
            }
        }
        out[chunk / 4][chunk % 4] = word as f32;
    }
    out
}
