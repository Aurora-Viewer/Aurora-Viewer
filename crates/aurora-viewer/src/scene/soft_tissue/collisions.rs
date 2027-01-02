// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! External world/avatar collider gathering and CPU body/extra-zone collision response.

use super::*;

impl SoftTissueState {
    /// Gather other nearby avatars' capsules and solid world-object / furniture / wall
    /// contact planes in this avatar's skeleton space.
    #[allow(clippy::too_many_arguments)]
    /// Collect nearby avatars' world-space limb capsules into skeleton space and reset `world_planes`.
    pub fn collect_external_avatars(
        &mut self,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        root: (Vec3, Quat),
        owner: uuid::Uuid,
        world_avatars: &[(uuid::Uuid, Vec3, Vec<LimbCapsule>)],
        palette: &[[[f32; 4]; 4]],
    ) {
        self.external_capsules.clear();
        self.world_planes.clear();
        if !settings.collisions_enabled || !settings.other_avatar_collisions {
            return;
        }

        let inv_root = root.1.inverse();
        const MAX_AVATAR_DIST2: f32 = 2.6 * 2.6;
        let chest_skel = palette
            .get(soft_rig.parents[0])
            .map(|m| Vec3::from_slice(&m[3][..3]))
            .filter(|v| v.is_finite())
            .unwrap_or(Vec3::new(0.0, 0.0, 1.35));
        let pelvis_skel = palette
            .get(soft_rig.parents[1])
            .map(|m| Vec3::from_slice(&m[3][..3]))
            .filter(|v| v.is_finite())
            .unwrap_or(Vec3::new(0.0, 0.0, 1.05));
        let torso_center_skel = 0.5 * (chest_skel + pelvis_skel);

        for (other_id, other_pos, caps) in world_avatars {
            if *other_id == owner || other_pos.distance_squared(root.0) > MAX_AVATAR_DIST2 {
                continue;
            }
            for cap in caps {
                if self.external_capsules.len() >= 24 {
                    break;
                }
                let a = inv_root * (cap.a - root.0);
                let b = inv_root * (cap.b - root.0);
                let (closest, _) = closest_point_on_segment_t(torso_center_skel, a, b);
                if closest.distance_squared(torso_center_skel) < 1.15 * 1.15 {
                    self.external_capsules.push(LimbCapsule {
                        a,
                        b,
                        radius_a: cap.radius_a,
                        radius_b: cap.radius_b,
                        vel_a: inv_root * cap.vel_a,
                        vel_b: inv_root * cap.vel_b,
                        soft_limb: cap.soft_limb,
                    });
                }
            }
        }
    }

    /// Build 3D Euclidean world-surface probes for all active soft-tissue zones (classic, limbs, face, self-groin).
    pub fn build_world_surface_probes(
        &self,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        root: (Vec3, Quat),
        palette: &[[[f32; 4]; 4]],
        out: &mut Vec<crate::scene::collider_bank::WorldSurfaceProbe>,
    ) {
        out.clear();
        if !settings.collisions_enabled || !settings.world_collisions {
            return;
        }
        let clearance = settings.collision_clearance;
        let push_probe = |dst: &mut Vec<crate::scene::collider_bank::WorldSurfaceProbe>, c_w: Vec3, core_w: Vec3, r: f32, zone: u8| {
            if c_w.is_finite() && core_w.is_finite() && r > 0.005 {
                dst.push(crate::scene::collider_bank::WorldSurfaceProbe {
                    center_w: c_w,
                    core_w,
                    radius: r,
                    zone,
                });
            }
        };

        for (i, zone) in Zone::ALL.iter().copied().enumerate() {
            if !self.zones[i].active {
                continue;
            }
            let vol_j = soft_rig.volumes[i];
            let parent_j = soft_rig.parents[zone.parent_index()];
            let (Some(vol_m), Some(parent_m)) = (palette.get(vol_j), palette.get(parent_j)) else {
                continue;
            };
            let vol_pos_skel = Vec3::from_slice(&vol_m[3][..3]);
            let parent_pos_skel = Vec3::from_slice(&parent_m[3][..3]);
            if !vol_pos_skel.is_finite() || !parent_pos_skel.is_finite() {
                continue;
            }
            let (_, parent_rot_skel, _) = Mat4::from_cols_array_2d(parent_m).to_scale_rotation_translation();
            let p_rot_w = (root.1 * parent_rot_skel.normalize()).normalize();
            let center_w = root.0 + root.1 * vol_pos_skel;
            let core_w = root.0 + root.1 * parent_pos_skel;
            let reach = match zone {
                Zone::LeftPec | Zone::RightPec => 0.092 * clearance * settings.chest.contact_radius_scale,
                Zone::Butt => 0.122 * clearance * settings.butt.contact_radius_scale,
                Zone::Belly => 0.116 * clearance * settings.belly.contact_radius_scale,
            };
            push_probe(out, center_w, core_w, reach, i as u8);
            if zone == Zone::Butt {
                for side in [-1.0_f32, 1.0] {
                    let cheek_w = center_w + p_rot_w * Vec3::new(-0.015, side * 0.075, -0.035);
                    push_probe(out, cheek_w, core_w, reach * 0.92, i as u8);
                }
            }
        }

        let pelvis_pos_skel = palette
            .get(soft_rig.parents[1])
            .map(|m| Vec3::from_slice(&m[3][..3]))
            .filter(|v| v.is_finite());
        let pelvis_rot_skel = palette
            .get(soft_rig.parents[1])
            .map(|m| Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1.normalize())
            .unwrap_or(Quat::IDENTITY);

        for (ez, ja, jb) in [
            (0usize, soft_rig.left_hip, soft_rig.left_knee),
            (1usize, soft_rig.right_hip, soft_rig.right_knee),
        ] {
            if settings.thighs.enabled
                && self.extras[ez].active
                && let Some((pa, pb)) = capsule_segment(palette, ja, jb)
            {
                let reach = 0.132 * clearance * settings.thighs.contact_radius_scale;
                for t in [0.36_f32, 0.68] {
                    let bone_w = root.0 + root.1 * pa.lerp(pb, t);
                    push_probe(out, bone_w, bone_w + Vec3::Z * 0.04, reach, (4 + ez) as u8);
                }
            }
        }

        if settings.hips.enabled
            && let Some(p_skel) = pelvis_pos_skel
        {
            let core_w = root.0 + root.1 * p_skel;
            let reach = 0.118 * clearance * settings.hips.contact_radius_scale;
            for (ez, side) in [(2usize, 1.0_f32), (3usize, -1.0_f32)] {
                if self.extras[ez].active {
                    let flank_w = root.0 + root.1 * (p_skel + pelvis_rot_skel * Vec3::new(0.005, side * 0.125, 0.055));
                    push_probe(out, flank_w, core_w, reach, (4 + ez) as u8);
                }
            }
        }

        for (ez, ja, jb) in [
            (4usize, soft_rig.left_shoulder, soft_rig.left_elbow),
            (5usize, soft_rig.right_shoulder, soft_rig.right_elbow),
        ] {
            if settings.upper_arms.enabled
                && self.extras[ez].active
                && let Some((pa, pb)) = capsule_segment(palette, ja, jb)
            {
                let reach = 0.090 * clearance * settings.upper_arms.contact_radius_scale;
                for t in [0.40_f32, 0.72] {
                    let bone_w = root.0 + root.1 * pa.lerp(pb, t);
                    push_probe(out, bone_w, bone_w, reach, (4 + ez) as u8);
                }
            }
        }

        for (ez, ja, jb) in [
            (6usize, soft_rig.left_knee, soft_rig.left_ankle),
            (7usize, soft_rig.right_knee, soft_rig.right_ankle),
        ] {
            if settings.calves.enabled
                && self.extras[ez].active
                && let Some((pa, pb)) = capsule_segment(palette, ja, jb)
            {
                let reach = 0.094 * clearance * settings.calves.contact_radius_scale;
                for t in [0.36_f32, 0.68] {
                    let bone_w = root.0 + root.1 * pa.lerp(pb, t);
                    push_probe(out, bone_w, bone_w + Vec3::Z * 0.03, reach, (4 + ez) as u8);
                }
            }
        }

        if settings.face_enabled
            && let Some((f_anchors, _, f_geom, _)) = sample_face_geometry(palette, soft_rig)
        {
            let head_core_skel = (f_anchors[0] + f_anchors[1]) * 0.5;
            let head_core_w = root.0 + root.1 * head_core_skel;
            let face_reaches: [(usize, bool, f32); FACE_ZONES] = [
                (0, settings.cheeks.enabled, 0.055 * settings.cheeks.contact_radius_scale),
                (1, settings.cheeks.enabled, 0.055 * settings.cheeks.contact_radius_scale),
                (2, settings.lips.enabled, 0.040 * settings.lips.contact_radius_scale),
                (3, settings.nose.enabled, 0.040 * settings.nose.contact_radius_scale),
                (
                    4,
                    settings.ears.enabled,
                    (f_geom[4].radius * 1.45).clamp(0.044, 0.14) * settings.ears.contact_radius_scale,
                ),
                (
                    5,
                    settings.ears.enabled,
                    (f_geom[5].radius * 1.45).clamp(0.044, 0.14) * settings.ears.contact_radius_scale,
                ),
            ];
            for (fz, enabled, r_base) in face_reaches {
                if enabled && self.face[fz].active {
                    let origin_w = root.0 + root.1 * f_anchors[fz];
                    push_probe(out, origin_w, head_core_w, r_base * clearance, (12 + fz) as u8);
                }
            }
        }

        if self.own
            && settings.groin.enabled
            && self.groin_primary.active
            && let Some(gj) = soft_rig.groin
            && let Some(gm) = palette.get(gj)
        {
            let (_, g_rot_s, g_pos_s) = Mat4::from_cols_array_2d(gm).to_scale_rotation_translation();
            if g_pos_s.is_finite() {
                let g_axis_s = (g_rot_s.normalize() * GROIN_REST_AXIS).normalize_or(GROIN_REST_AXIS);
                let len = 0.115 * settings.groin_length_scale;
                let core_w = root.0 + root.1 * g_pos_s;
                let mid_w = root.0 + root.1 * (g_pos_s + g_axis_s * (len * 0.55));
                let reach = (len * 0.85 + 0.034 * settings.groin.contact_radius_scale) * clearance;
                push_probe(out, mid_w, core_w, reach, 18);
            }
        }
    }

    /// Ingest deduplicated skeleton-space world contact planes from Euclidean BVH queries.
    pub fn append_world_planes_dedup(&mut self, planes: &[ContactPlane]) {
        for plane in planes {
            if !plane.point.is_finite() || !plane.normal.is_finite() {
                continue;
            }
            let n = plane.normal.normalize_or_zero();
            if n.length_squared() < 0.5 {
                continue;
            }
            let dup = self.world_planes.iter().any(|e| {
                e.zone == plane.zone
                    && e.normal.dot(n) > 0.965
                    && (e.point - plane.point).dot(n).abs() < 0.015
                    && e.point.distance_squared(plane.point) < 0.35 * 0.35
            });
            if !dup {
                self.world_planes.push(ContactPlane { normal: n, ..*plane });
            }
        }
    }

    #[allow(dead_code)]
    pub fn collect_external_colliders(
        &mut self,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        root: (Vec3, Quat),
        owner: uuid::Uuid,
        world_avatars: &[(uuid::Uuid, Vec3, Vec<LimbCapsule>)],
        mut world_probe: impl FnMut(Vec3, Vec3, f32, f32) -> Option<(Vec3, Vec3, Vec3)>,
        palette: &[[[f32; 4]; 4]],
    ) {
        self.collect_external_avatars(soft_rig, settings, root, owner, world_avatars, palette);
        if !settings.collisions_enabled {
            return;
        }
        let inv_root = root.1.inverse();

        // 2. Solid world objects, walls, beds, chairs, and terrain via directional probes.
        if settings.world_collisions {
            let clearance = settings.collision_clearance;
            let back_offset = 0.055;
            for (i, zone) in Zone::ALL.iter().copied().enumerate() {
                if !self.zones[i].active {
                    continue;
                }
                let vol_j = soft_rig.volumes[i];
                let parent_j = soft_rig.parents[zone.parent_index()];
                let (Some(vol_m), Some(parent_m)) = (palette.get(vol_j), palette.get(parent_j)) else {
                    continue;
                };
                let vol_pos_skel = Vec3::from_slice(&vol_m[3][..3]);
                if !vol_pos_skel.is_finite() {
                    continue;
                }
                let (_, parent_rot_skel, _) = Mat4::from_cols_array_2d(parent_m).to_scale_rotation_translation();
                let center_w = root.0 + root.1 * vol_pos_skel;
                let p_rot_w = (root.1 * parent_rot_skel.normalize()).normalize();

                let (reach, dirs): (f32, [Option<Vec3>; 3]) = match zone {
                    Zone::LeftPec => (
                        0.085 * clearance * settings.chest.contact_radius_scale,
                        [Some(p_rot_w * Vec3::X), Some(p_rot_w * Vec3::Y), Some(-Vec3::Z)],
                    ),
                    Zone::RightPec => (
                        0.085 * clearance * settings.chest.contact_radius_scale,
                        [Some(p_rot_w * Vec3::X), Some(p_rot_w * -Vec3::Y), Some(-Vec3::Z)],
                    ),
                    Zone::Butt => (
                        0.115 * clearance * settings.butt.contact_radius_scale,
                        [Some(p_rot_w * -Vec3::X), Some(p_rot_w * -Vec3::Z), Some(-Vec3::Z)],
                    ),
                    Zone::Belly => (
                        0.110 * clearance * settings.belly.contact_radius_scale,
                        [Some(p_rot_w * Vec3::X), Some(-Vec3::Z), None],
                    ),
                };

                let mut used_dirs: [Vec3; 3] = [Vec3::ZERO; 3];
                let mut used_count = 0usize;
                for dir in dirs.into_iter().flatten() {
                    let d = dir.normalize_or_zero();
                    if d.length_squared() < 0.5 {
                        continue;
                    }
                    // Skip nearly duplicate probe directions (e.g., local -Z == world -Z when upright).
                    if used_dirs[..used_count].iter().any(|prev| prev.dot(d) > 0.92) {
                        continue;
                    }
                    used_dirs[used_count] = d;
                    used_count += 1;

                    if let Some((hit_w, norm_w, vel_w)) = world_probe(center_w, d, back_offset, reach) {
                        let point = inv_root * (hit_w - root.0);
                        let normal = (inv_root * norm_w).normalize_or_zero();
                        let velocity = if vel_w.is_finite() {
                            (inv_root * vel_w).clamp_length_max(8.0)
                        } else {
                            Vec3::ZERO
                        };
                        if point.is_finite() && normal.length_squared() > 0.5 {
                            self.world_planes.push(ContactPlane {
                                point,
                                normal,
                                velocity,
                                zone: i as u8,
                            });
                        }
                    }
                }
            }

            // 2b. World & ground probes for thighs, hips/flanks, upper arms & calves.
            let mut probe_extra = |zone_u8: u8, origin_w: Vec3, reach: f32, dirs: &[Vec3]| {
                let mut used: [Vec3; 4] = [Vec3::ZERO; 4];
                let mut count = 0usize;
                for &raw_d in dirs {
                    let d = raw_d.normalize_or_zero();
                    if d.length_squared() < 0.5 || used[..count].iter().any(|u| u.dot(d) > 0.90) {
                        continue;
                    }
                    if count < used.len() {
                        used[count] = d;
                        count += 1;
                    }
                    if let Some((hit_w, norm_w, vel_w)) = world_probe(origin_w, d, back_offset, reach) {
                        let point = inv_root * (hit_w - root.0);
                        let normal = (inv_root * norm_w).normalize_or_zero();
                        let velocity = if vel_w.is_finite() {
                            (inv_root * vel_w).clamp_length_max(8.0)
                        } else {
                            Vec3::ZERO
                        };
                        if point.is_finite() && normal.length_squared() > 0.5 {
                            self.world_planes.push(ContactPlane {
                                point,
                                normal,
                                velocity,
                                zone: zone_u8,
                            });
                        }
                    }
                }
            };

            let pelvis_rot_w = palette
                .get(soft_rig.parents[1])
                .map(|m| (root.1 * Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1.normalize()).normalize())
                .unwrap_or(root.1);
            let pelvis_pos_skel = palette
                .get(soft_rig.parents[1])
                .map(|m| Vec3::from_slice(&m[3][..3]))
                .filter(|v| v.is_finite());

            // Thighs: ground/seat (-Z), prone (+X), sitting/wall (-X), side-lying (±Y).
            for (ez, side, ja, jb) in [
                (0usize, 1.0_f32, soft_rig.left_hip, soft_rig.left_knee),
                (1usize, -1.0_f32, soft_rig.right_hip, soft_rig.right_knee),
            ] {
                if !settings.thighs.enabled || !self.extras[ez].active {
                    continue;
                }
                if let Some((pa, pb)) = capsule_segment(palette, ja, jb) {
                    let mid_w = root.0 + root.1 * pa.lerp(pb, 0.45);
                    let reach = 0.130 * clearance * settings.thighs.contact_radius_scale;
                    probe_extra(
                        (4 + ez) as u8,
                        mid_w,
                        reach,
                        &[
                            -Vec3::Z,
                            pelvis_rot_w * -Vec3::X,
                            pelvis_rot_w * Vec3::X,
                            pelvis_rot_w * (Vec3::Y * side),
                        ],
                    );
                }
            }

            // Hips / Flanks: side-lying on ground/bed (±Y, -Z) or leaning against walls.
            if settings.hips.enabled
                && let Some(p_skel) = pelvis_pos_skel
            {
                let p_rot_skel = (root.1.inverse() * pelvis_rot_w).normalize();
                let reach = 0.115 * clearance * settings.hips.contact_radius_scale;
                for (ez, side) in [(2usize, 1.0_f32), (3usize, -1.0_f32)] {
                    if !self.extras[ez].active {
                        continue;
                    }
                    let flank_skel = p_skel + p_rot_skel * Vec3::new(0.005, side * 0.125, 0.055);
                    let flank_w = root.0 + root.1 * flank_skel;
                    probe_extra(
                        (4 + ez) as u8,
                        flank_w,
                        reach,
                        &[pelvis_rot_w * (Vec3::Y * side), -Vec3::Z, pelvis_rot_w * -Vec3::X],
                    );
                }
            }

            // Upper Arms: armrests, ground/bed when lying, walls/backrests.
            for (ez, side, ja, jb) in [
                (4usize, 1.0_f32, soft_rig.left_shoulder, soft_rig.left_elbow),
                (5usize, -1.0_f32, soft_rig.right_shoulder, soft_rig.right_elbow),
            ] {
                if !settings.upper_arms.enabled || !self.extras[ez].active {
                    continue;
                }
                if let Some((pa, pb)) = capsule_segment(palette, ja, jb) {
                    let mid_w = root.0 + root.1 * pa.lerp(pb, 0.48);
                    let reach = 0.088 * clearance * settings.upper_arms.contact_radius_scale;
                    probe_extra(
                        (4 + ez) as u8,
                        mid_w,
                        reach,
                        &[-Vec3::Z, pelvis_rot_w * (Vec3::Y * side), pelvis_rot_w * -Vec3::X],
                    );
                }
            }

            // Calves: kneeling/lying on ground/bed (-Z), chair edges (-X), side-lying (±Y).
            for (ez, side, ja, jb) in [
                (6usize, 1.0_f32, soft_rig.left_knee, soft_rig.left_ankle),
                (7usize, -1.0_f32, soft_rig.right_knee, soft_rig.right_ankle),
            ] {
                if !settings.calves.enabled || !self.extras[ez].active {
                    continue;
                }
                if let Some((pa, pb)) = capsule_segment(palette, ja, jb) {
                    let mid_w = root.0 + root.1 * pa.lerp(pb, 0.40);
                    let reach = 0.092 * clearance * settings.calves.contact_radius_scale;
                    probe_extra(
                        (4 + ez) as u8,
                        mid_w,
                        reach,
                        &[-Vec3::Z, pelvis_rot_w * -Vec3::X, pelvis_rot_w * (Vec3::Y * side)],
                    );
                }
            }

            // 2c. World, pillow, bed & ground probes for facial & cartilage zones (zones 12..17).
            if settings.face_enabled
                && let Some((f_anchors, f_rots, f_geom, f_shields)) = sample_face_geometry(palette, soft_rig)
            {
                let h_rot_w = (root.1 * f_rots[0]).normalize();
                let fwd_w = h_rot_w * Vec3::X;
                let side_w = h_rot_w * Vec3::Y;
                let face_specs: [(usize, bool, f32, [Vec3; 3]); FACE_ZONES] = [
                    (
                        0,
                        settings.cheeks.enabled,
                        0.052 * settings.cheeks.contact_radius_scale,
                        [side_w, fwd_w, -Vec3::Z],
                    ),
                    (
                        1,
                        settings.cheeks.enabled,
                        0.052 * settings.cheeks.contact_radius_scale,
                        [-side_w, fwd_w, -Vec3::Z],
                    ),
                    (
                        2,
                        settings.lips.enabled,
                        0.036 * settings.lips.contact_radius_scale,
                        [fwd_w, -Vec3::Z, Vec3::ZERO],
                    ),
                    (
                        3,
                        settings.nose.enabled,
                        0.036 * settings.nose.contact_radius_scale,
                        [fwd_w, side_w, -side_w],
                    ),
                    (
                        4,
                        settings.ears.enabled,
                        (f_geom[4].radius * 1.45).clamp(0.042, 0.14) * settings.ears.contact_radius_scale,
                        [side_w, -Vec3::Z, -fwd_w],
                    ),
                    (
                        5,
                        settings.ears.enabled,
                        (f_geom[5].radius * 1.45).clamp(0.042, 0.14) * settings.ears.contact_radius_scale,
                        [-side_w, -Vec3::Z, -fwd_w],
                    ),
                ];
                let _ = f_shields;
                for (fz, enabled, reach_base, dirs) in face_specs {
                    if !enabled || !self.face[fz].active {
                        continue;
                    }
                    let origin_w = root.0 + root.1 * f_anchors[fz];
                    probe_extra((12 + fz) as u8, origin_w, reach_base * clearance, &dirs);
                }
            }

            // World/bed/chair probes for self-only male mGroin (zone 18).
            if self.own
                && settings.groin.enabled
                && self.groin_primary.active
                && let Some(gj) = soft_rig.groin
                && let Some(gm) = palette.get(gj)
            {
                let (_, g_rot_s, g_pos_s) = Mat4::from_cols_array_2d(gm).to_scale_rotation_translation();
                if g_pos_s.is_finite() {
                    let g_axis_s = (g_rot_s.normalize() * GROIN_REST_AXIS).normalize_or(GROIN_REST_AXIS);
                    let len = 0.115 * settings.groin_length_scale;
                    let mid_w = root.0 + root.1 * (g_pos_s + g_axis_s * (len * 0.55));
                    let reach = (len * 0.85 + 0.032 * settings.groin.contact_radius_scale) * clearance;
                    probe_extra(
                        18,
                        mid_w,
                        reach,
                        &[-Vec3::Z, pelvis_rot_w * Vec3::X, (root.1 * g_axis_s).normalize_or(-Vec3::Z)],
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_extra_zone_collisions(
    ez: usize,
    base_disp: Vec3,
    zone_vel_skel: Vec3,
    rest_center_skel: Vec3,
    parent_rot: Quat,
    colliders: &BodyColliders,
    external_capsules: &[LimbCapsule],
    world_planes: &[ContactPlane],
    contact_radius: f32,
    mat: &ZoneMaterial,
    settings: &SoftTissueSettings,
) -> (Vec3, f32, Option<ImpactEvent>) {
    let inv_rot = parent_rot.inverse();
    let soft = settings.collision_softness;
    let deform = settings.collision_deform;
    let mut disp = base_disp;
    let mut squish = 0.0_f32;
    let mut strongest_impact: Option<ImpactEvent> = None;

    let bone_floor = contact_radius
        * match ez {
            0 | 1 => 0.44, // Thighs (femur core)
            2 | 3 => 0.34, // Hips / Flanks (iliac crest)
            4 | 5 => 0.36, // Upper arms (humerus core)
            _ => 0.34,     // Calves (tibia/fibula core)
        };
    let fat_band = bone_floor * 0.45;
    let compress_cpu = |raw_pen: f32| -> (f32, f32) {
        let s1 = raw_pen.min(fat_band);
        let p1 = s1 * 0.88;
        let rem = (raw_pen - fat_band).max(0.0);
        let room = (bone_floor - p1).max(1e-4);
        let p2 = room * (1.0 - (-0.85 * rem / (room * 1.45)).exp());
        let depth = (p1 + p2).min(bone_floor);
        let overflow = (raw_pen - depth).max(0.0);
        (depth, overflow)
    };

    let mut apply_capsule = |cap: LimbCapsule, weight: f32| {
        let cur_world = rest_center_skel + parent_rot * disp;
        let (closest, t) = closest_point_on_segment_t(cur_world, cap.a, cap.b);
        let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
        let diff = cur_world - closest;
        let dist = diff.length();
        let min_d = contact_radius + cap_r;
        if dist < min_d && dist > 1e-5 {
            let n_skel = diff / dist;
            let n_local = (inv_rot * n_skel).normalize_or_zero();
            let pen = (min_d - dist) * weight;
            let (depth, overflow) = compress_cpu(pen);
            let push = depth * (0.48 + 0.32 * (1.0 - soft));
            disp += n_local * push;
            squish = (squish + ((depth + overflow * 1.35) / contact_radius.max(0.04)) * 0.85 * deform).min(1.0);

            let cap_vel = cap.vel_a.lerp(cap.vel_b, t);
            let rel_vel = cap_vel - zone_vel_skel;
            let closing = rel_vel.dot(n_skel);
            if closing > settings.impact_threshold && strongest_impact.is_none_or(|prev| closing > prev.closing_speed) {
                strongest_impact = Some(ImpactEvent {
                    hit_skel: closest + n_skel * cap_r,
                    inward_skel: n_skel,
                    rel_vel_skel: rel_vel,
                    closing_speed: closing,
                    backing: 0.60,
                    radius: (cap_r * 1.15).clamp(0.04, 0.11),
                });
            }
        }
    };

    // Own-body contacts (strictly skipping the zone's own bone segment).
    match ez {
        0 => {
            if let Some(c) = colliders.thighs[1] {
                apply_capsule(c, 0.70);
            }
            for cap in colliders.calves.iter().flatten() {
                apply_capsule(*cap, 0.72);
            }
            for cap in colliders.upper[2..].iter().flatten() {
                apply_capsule(*cap, 0.85);
            }
        }
        1 => {
            if let Some(c) = colliders.thighs[0] {
                apply_capsule(c, 0.70);
            }
            for cap in colliders.calves.iter().flatten() {
                apply_capsule(*cap, 0.72);
            }
            for cap in colliders.upper[2..].iter().flatten() {
                apply_capsule(*cap, 0.85);
            }
        }
        2 | 3 => {
            for cap in colliders.upper[2..].iter().flatten() {
                apply_capsule(*cap, 0.82);
            }
        }
        4 => {
            if let Some(t_cap) = colliders.torso {
                apply_capsule(t_cap, 0.85);
            }
            for cap in [colliders.upper[3], colliders.upper[5]].into_iter().flatten() {
                apply_capsule(cap, 0.75);
            }
        }
        5 => {
            if let Some(t_cap) = colliders.torso {
                apply_capsule(t_cap, 0.85);
            }
            for cap in [colliders.upper[2], colliders.upper[4]].into_iter().flatten() {
                apply_capsule(cap, 0.75);
            }
        }
        6 => {
            if let Some(c) = colliders.calves[1] {
                apply_capsule(c, 0.70);
            }
            for cap in colliders.thighs.iter().flatten() {
                apply_capsule(*cap, 0.72);
            }
            for cap in colliders.upper[4..].iter().flatten() {
                apply_capsule(*cap, 0.70);
            }
        }
        _ => {
            if let Some(c) = colliders.calves[0] {
                apply_capsule(c, 0.70);
            }
            for cap in colliders.thighs.iter().flatten() {
                apply_capsule(*cap, 0.72);
            }
            for cap in colliders.upper[4..].iter().flatten() {
                apply_capsule(*cap, 0.70);
            }
        }
    }

    for cap in external_capsules {
        apply_capsule(*cap, 0.88);
    }

    let target_zone = (4 + ez) as u8;
    for plane in world_planes {
        if plane.zone != target_zone {
            continue;
        }
        let cur_world = rest_center_skel + parent_rot * disp;
        let sd = (cur_world - plane.point).dot(plane.normal);
        if sd < contact_radius {
            let pen = contact_radius - sd;
            let (depth, overflow) = compress_cpu(pen);
            let n_local = (inv_rot * plane.normal).normalize_or_zero();
            disp += n_local * (depth * (0.58 + 0.28 * (1.0 - soft)));
            squish = (squish + ((depth + overflow * 1.45) / contact_radius.max(0.04)) * 1.10 * deform).min(1.0);
        }
    }

    let limit = (mat.max_amp * 1.5).max(Vec3::splat(bone_floor));
    (soft_bound_vec(disp, limit), squish, strongest_impact)
}

/// Analytical ribcage back-stop, sternum midline guard, and full limb capsule collisions
/// (upper arms, forearms, hands for chest/belly; thighs for belly/butt).
///
/// Returns `(pushed_disp_local, contact_compression_tensor_local)` where the symmetric
/// compression tensor `C = sum(c_k * n_k ⊗ n_k)` drives directional flattening along each
/// contact normal and volume-preserving perpendicular bulge.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_zone_collisions(
    zone: Zone,
    mut disp_local: Vec3,
    zone_vel_skel: Vec3,
    vol_pos_skel: Vec3,
    parent_rot: Quat,
    colliders: &BodyColliders,
    external_capsules: &[LimbCapsule],
    world_planes: &[ContactPlane],
    lobe_radius: f32,
    mat: &ZoneMaterial,
    settings: &SoftTissueSettings,
) -> (Vec3, Mat3, Option<ImpactEvent>) {
    let mut tensor = Mat3::ZERO;
    let mut best_impact: Option<ImpactEvent> = None;
    let soft = settings.collision_softness;
    let deform = settings.collision_deform;
    let inv_parent = parent_rot.inverse();
    let eff_r = lobe_radius.max(0.032);
    let gpu_indent_active = settings.tier == SoftTissueTier::ModalRom && settings.gpu_indentation > 1e-4;
    let midline_limit = (mat.max_amp.y * 1.4).max(eff_r * 0.52).clamp(0.028, 0.065);

    // Anisotropic anatomical backing (0.0 = free/open direction that slides like a cohesive
    // squishy solid; 1.0 = backed against ribcage, pelvis, abdominal core, or closed cleavage).
    let directional_backing = |n_local: Vec3, cur_disp: Vec3| -> f32 {
        match zone {
            Zone::LeftPec | Zone::RightPec => {
                let rib_back = (-n_local.x).clamp(0.0, 1.0);
                let side = zone.side();
                let inward_push = (-n_local.y * side).clamp(0.0, 1.0);
                let already_inward = ((-cur_disp.y * side) / midline_limit.max(0.02)).clamp(0.0, 1.0);
                (rib_back + inward_push * already_inward * 0.65).clamp(0.0, 1.0)
            }
            Zone::Butt => {
                // Pelvis/sacrum forward (+X) and ischial seat support upward (+Z)
                let pelvis_dir = Vec3::new(0.78, 0.0, 0.62).normalize();
                (n_local.dot(pelvis_dir).clamp(0.0, 1.0) * 0.82 + 0.18).clamp(0.0, 1.0)
            }
            Zone::Belly => {
                // Abdominal wall/spine directly behind belly (-X)
                ((-n_local.x).clamp(0.0, 1.0) * 0.90 + 0.10).clamp(0.0, 1.0)
            }
        }
    };

    // 1. Limb capsule contacts (arm/forearm/hand for chest & belly; thighs for belly & butt).
    // Uses exact flush-contact kinematics with directional backing:
    //   - Free side (backing ~ 0): cohesive push (`free_push_ratio`) + subtle firm squish
    //   - Backed wall (backing ~ 1): strong flattening (`backed_squish_ratio`) + perpendicular bulge
    let mut p_skel = vol_pos_skel + parent_rot * disp_local;
    let mut apply_capsule = |cap: LimbCapsule, weight: f32| {
        let (closest, t_seg) = closest_point_on_segment_t(p_skel, cap.a, cap.b);
        let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t_seg;
        let clearance = cap_r + eff_r;
        let diff = p_skel - closest;
        let dist = diff.length();
        if dist < clearance && dist > 1e-5 {
            let raw_pen = (clearance - dist) * weight;
            let n_skel = diff / dist;
            let n_local = (inv_parent * n_skel).normalize_or_zero();
            let backing = directional_backing(n_local, disp_local);

            // Free directions translate firmly; backed directions flatten & bulge against bone/core.
            let free_squish = (1.0 - settings.free_push_ratio) * (0.72 + 0.28 * soft);
            let backed_squish = settings.backed_squish_ratio * (0.78 + 0.22 * soft);
            let base_squish = free_squish + (backed_squish - free_squish) * backing;

            // In Tier 2, keep free-side CPU push very high (~94-97%) so side pushes feel
            // cohesive and pushy, while leaving deeper GPU indentation room on backed contacts.
            let cpu_push_scale = if gpu_indent_active {
                let free_cpu = (0.85 + 0.13 * settings.free_push_ratio).clamp(0.75, 0.97);
                let back_cpu = (1.0 - 0.45 * settings.backed_squish_ratio).clamp(0.55, 0.88);
                free_cpu + (back_cpu - free_cpu) * backing
            } else {
                1.0
            };
            let cpu_squish_scale = if gpu_indent_active { 0.78 - 0.16 * backing } else { 1.0 };

            let squish_share = (base_squish * deform.min(1.5) * cpu_squish_scale).clamp(0.0, 0.56);
            let max_f = 0.22 + 0.16 * backing;
            let squish_depth = (raw_pen * squish_share).min(eff_r * max_f);

            // Solve exact uniaxial tensor weight `c` such that normalized scale
            // s_n = (1 - c)^(2/3) == 1 - squish_depth / eff_r.
            let f = (squish_depth / eff_r).clamp(0.0, max_f);
            let comp = (1.0 - (1.0 - f).powf(1.5)).clamp(0.0, 0.46);
            if comp > 1e-5 {
                tensor += outer_product(n_local) * comp;
            }

            // Record fast closing strikes for kinetic slap/impact impulses & surface ripples.
            if settings.impacts_enabled {
                let cap_vel = cap.vel_a + (cap.vel_b - cap.vel_a) * t_seg;
                let rel_vel = cap_vel - zone_vel_skel;
                let closing = rel_vel.dot(n_skel);
                if closing > settings.impact_threshold && best_impact.is_none_or(|b| closing > b.closing_speed) {
                    best_impact = Some(ImpactEvent {
                        hit_skel: closest + n_skel * cap_r,
                        inward_skel: n_skel,
                        rel_vel_skel: rel_vel,
                        closing_speed: closing,
                        radius: (cap_r + eff_r * 0.45).clamp(0.035, 0.14),
                        backing,
                    });
                }
            }

            // Remaining penetration moves the bone center so the outer surface stays flush on the limb.
            let push_mag = ((raw_pen - squish_depth) * cpu_push_scale).clamp(0.0, 0.068);
            let push_skel = n_skel * push_mag;
            let push_local = inv_parent * push_skel;
            disp_local += push_local;
            p_skel += push_skel;
        }
    };

    match zone {
        Zone::LeftPec | Zone::RightPec => {
            for cap in colliders.upper.iter().flatten() {
                apply_capsule(*cap, 1.0);
            }
        }
        Zone::Belly => {
            // Forearms, hands, thighs, and tucked calves can press into the belly.
            for cap in colliders.upper[2..].iter().flatten() {
                apply_capsule(*cap, 0.75);
            }
            for cap in colliders.thighs.iter().flatten() {
                apply_capsule(*cap, 0.85);
            }
            for cap in colliders.calves.iter().flatten() {
                apply_capsule(*cap, 0.60);
            }
        }
        Zone::Butt => {
            // Own thighs connect directly into the gluteal fold; skip self-push to avoid standing chatter.
            for cap in colliders.upper[2..].iter().flatten() {
                apply_capsule(*cap, 0.85);
            }
            for cap in colliders.calves.iter().flatten() {
                apply_capsule(*cap, 0.75);
            }
        }
    }

    // 1b. Other nearby avatars' limbs & torso capsules (from all 3D angles).
    let ext_weight = match zone {
        Zone::LeftPec | Zone::RightPec => 1.0,
        Zone::Belly => 0.85,
        Zone::Butt => 0.80,
    };
    for cap in external_capsules {
        apply_capsule(*cap, ext_weight);
    }

    // 1c. World objects, walls, beds, chairs & terrain (bounded local contact planes).
    let zone_u8 = zone as u8;
    let plane_disk2 = (eff_r * 2.4) * (eff_r * 2.4);
    for plane in world_planes {
        if plane.zone != zone_u8 {
            continue;
        }
        let rel = p_skel - plane.point;
        let signed_dist = rel.dot(plane.normal);
        let tangent = rel - plane.normal * signed_dist;
        if tangent.length_squared() > plane_disk2 {
            continue;
        }
        if signed_dist < eff_r {
            let raw_pen = (eff_r - signed_dist).clamp(0.0, eff_r * 1.45);
            let n_skel = plane.normal;
            let n_local = (inv_parent * n_skel).normalize_or_zero();

            // Rigid furniture/wall/bed surfaces obey anisotropic backing with a slight rigidity bias.
            let backing = (directional_backing(n_local, disp_local) + 0.15).clamp(0.0, 1.0);
            let free_squish = (1.0 - settings.free_push_ratio) * (0.75 + 0.25 * soft);
            let backed_squish = (settings.backed_squish_ratio + 0.08) * (0.80 + 0.20 * soft);
            let base_squish = free_squish + (backed_squish - free_squish) * backing;
            let squish_share = (base_squish * deform.min(1.5)).clamp(0.0, 0.58);
            let max_f = 0.24 + 0.16 * backing;
            let squish_depth = (raw_pen * squish_share).min(eff_r * max_f);
            let f = (squish_depth / eff_r).clamp(0.0, max_f);
            let comp = (1.0 - (1.0 - f).powf(1.5)).clamp(0.0, 0.48);
            if comp > 1e-5 {
                tensor += outer_product(n_local) * comp;
            }
            let cpu_push_scale = if gpu_indent_active {
                let free_cpu = (0.86 + 0.12 * settings.free_push_ratio).clamp(0.76, 0.97);
                let back_cpu = (1.0 - 0.40 * settings.backed_squish_ratio).clamp(0.58, 0.90);
                free_cpu + (back_cpu - free_cpu) * backing
            } else {
                1.0
            };
            if settings.impacts_enabled {
                let rel_vel = plane.velocity - zone_vel_skel;
                let closing = rel_vel.dot(n_skel);
                if closing > settings.impact_threshold && best_impact.is_none_or(|b| closing > b.closing_speed) {
                    best_impact = Some(ImpactEvent {
                        hit_skel: p_skel - n_skel * signed_dist.max(0.0),
                        inward_skel: n_skel,
                        rel_vel_skel: rel_vel,
                        closing_speed: closing,
                        radius: (eff_r * 1.15).clamp(0.045, 0.15),
                        backing,
                    });
                }
            }

            let push_mag = ((raw_pen - squish_depth) * cpu_push_scale).clamp(0.0, 0.068);
            let push_skel = n_skel * push_mag;
            disp_local += inv_parent * push_skel;
            p_skel += push_skel;
        }
    }

    // 2. Ribcage back-stop & sternum midline guard for chest lobes.
    if matches!(zone, Zone::LeftPec | Zone::RightPec) {
        let back_limit = -(mat.max_amp.x * 0.55).max(0.010);
        if disp_local.x < back_limit {
            let pen = back_limit - disp_local.x;
            disp_local.x = back_limit - pen * (0.22 * soft);
            let comp = ((pen / eff_r) * 0.95 * deform).clamp(0.0, 0.30);
            tensor += outer_product(Vec3::X) * comp;
        }

        let side = zone.side();
        let inward = -disp_local.y * side;
        if inward > midline_limit {
            let pen = inward - midline_limit;
            disp_local.y += side * pen * (1.0 - 0.25 * soft);
            disp_local.z += pen * 0.24;
            disp_local.x += pen * 0.14;
            let comp = ((pen / eff_r) * 0.85 * deform).clamp(0.0, 0.28);
            tensor += outer_product(Vec3::Y) * comp;
        }
    }

    (disp_local, tensor, best_impact)
}
