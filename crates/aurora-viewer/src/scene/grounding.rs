// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llworld.cpp, newview/llworld.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Render-space collision queries for pose-space foot placement.
//! Exact solid geometry and terrain, with streamed contact as a fallback.

use super::anim::grounding::{Frame, Surface};
use super::*;

impl Scene {
    pub fn set_foot_scope_limit(&mut self, maximum: u32) {
        self.foot_scope.configure(maximum);
    }

    pub fn update_foot_scope(&mut self, world: &World, view: CullView, now: Instant) {
        // (the budget serves Dynamic ground sit too, foot placement off)
        let feet = self.ground_avatar_feet && crate::settings::foot_height_limit(self.ground_feet_max_height) != 0.0;
        if !feet && !self.ground_sit_height {
            self.foot_scope.clear_selection();
            return;
        }
        let origin = world
            .objects
            .index_of_uuid(&world.agent_id)
            .and_then(|index| Self::object_transform(world, index, now, 0))
            .map_or(world.agent.position, |transform| transform.0);
        let hidden = &self.too_complex;
        let loading = &self.loading;
        let candidates = world.objects.avatars().filter_map(|(index, avatar)| {
            if avatar.full_id == world.agent_id
                || avatar.parent_id != 0
                || hidden.contains(&index)
                || loading.skips_pose(&avatar.full_id, index)
            {
                return None;
            }
            let position = Self::object_transform(world, index, now, 0)?.0;
            Some((avatar.full_id, position, (avatar.scale.z.abs() * 0.5).clamp(0.25, 3.0)))
        });
        self.foot_scope.select(candidates, origin, view);
    }

    pub(super) fn grounding_frame(&self, world: &World, idx: usize, now: Instant) -> Option<Frame> {
        let object = world.objects.get(idx)?;
        let own = object.full_id == world.agent_id;
        let standing_anchor = own && self.ground_feet_native_stand && world.agent.ground_sit && !world.agent.seated;
        // Our ground sit keeps its frame for the ground-sit height correction;
        // the Controller still keeps terrain foot placement out of it.
        let ground_sit = own && self.ground_sit_height && world.agent.ground_sit && !world.agent.seated;
        if !self.ground_avatar_feet
            || crate::settings::foot_height_limit(self.ground_feet_max_height) == 0.0
            || !object.is_avatar()
            || object.parent_id != 0
            || (own
                && (world.agent.flying
                    || (world.agent.is_sitting() && !standing_anchor && !ground_sit)
                    || world.animation_preview_clock.is_some()))
            || (!own && self.grounding_sole_height(world, object.full_id).is_none())
            || (!own && !self.foot_scope.allows(object.full_id))
        {
            return None;
        }
        if !self.ground_feet_while_moving {
            let moving_clip = |id| {
                matches!(
                    crate::ao::State::from_motion(id),
                    Some(crate::ao::State::Walking | crate::ao::State::Running | crate::ao::State::CrouchWalk)
                )
            };
            // Stock clips cover walking in place; velocity also covers custom
            // AOs and pushes. Include the drawn stop glide, with a small noise
            // tolerance. An owned standing anchor ignores stale raw locomotion.
            let signals = if own {
                world.own_signals()
            } else {
                world.animations_of(&object.full_id)
            };
            let velocity = if own { world.agent.velocity } else { object.velocity };
            let moving = (own && self.ground_feet_own_moving)
                || (!standing_anchor
                    && (signals.iter().any(|a| moving_clip(a.id))
                        || velocity.truncate().length_squared() > 0.05f32.powi(2)
                        || (own && world.agent.settling_velocity().truncate().length_squared() > 0.05f32.powi(2))));
            if moving {
                return None;
            }
        }
        self.support_frame(world, idx, now, standing_anchor)
    }

    /// A ground sit's support frame when Aurora foot placement (and so
    /// `grounding_frame`) is off: ours for the automatic ground hover or
    /// Dynamic ground sit, another avatar's for Dynamic ground sit within
    /// the other-avatar budget while it plays the ground sit.
    pub(super) fn ground_sit_frame(&self, world: &World, idx: usize, now: Instant) -> Option<Frame> {
        let object = world.objects.get(idx)?;
        if !object.is_avatar() || object.parent_id != 0 {
            return None;
        }
        let own = object.full_id == world.agent_id;
        if own && (!world.agent.ground_sit || world.agent.seated || world.agent.flying || world.animation_preview_clock.is_some()) {
            return None;
        }
        // another avatar only while it plays the ground sit: no support
        // geometry kept under the ones standing about
        if !own
            && (!self.ground_sit_height
                || !self.foot_scope.allows(object.full_id)
                || !world
                    .animations_of(&object.full_id)
                    .iter()
                    .any(|playing| playing.id == crate::ao::State::GroundSit.motion()))
        {
            return None;
        }
        self.support_frame(world, idx, now, false)
    }

    /// Our ground sit's last completed solve (count, height change), for
    /// the automatic ground hover.
    pub fn own_ground_sit_solution(&self, world: &World) -> Option<(u64, f32)> {
        self.motions.get(&world.agent_id)?.ground_sit_solution()
    }

    pub(super) fn legacy_grounding_frame(&self, world: &World, idx: usize, now: Instant) -> Option<Frame> {
        let object = world.objects.get(idx)?;
        let own = object.full_id == world.agent_id;
        let standing_anchor = own && self.ground_feet_native_stand && world.agent.ground_sit && !world.agent.seated;
        if !object.is_avatar()
            || object.parent_id != 0
            || (own && (world.agent.flying || (world.agent.is_sitting() && !standing_anchor) || world.animation_preview_clock.is_some()))
        {
            return None;
        }
        self.support_frame(world, idx, now, standing_anchor)
    }

    fn support_frame(&self, world: &World, idx: usize, now: Instant, standing_anchor: bool) -> Option<Frame> {
        let object = world.objects.get(idx)?;
        let (position, rotation, _) = Self::object_transform(world, idx, now, 0)?;
        let velocity_z = if object.full_id == world.agent_id {
            world.agent.velocity.z
        } else {
            object.velocity.z
        };
        let contact = object.foot_plane.filter(|p| p.is_finite() && p.z > 0.1).map(|mut plane| {
            // Simulator planes are region-relative; queries use render space.
            plane.w += plane.truncate().dot(world.region_offset(object.key.region).unwrap_or(Vec3::ZERO));
            plane
        });
        let to_world = Mat4::from_rotation_translation(rotation, position) * Mat4::from_translation(-self.avatar_lib.pelvis);
        (to_world.is_finite() && velocity_z.is_finite()).then_some(Frame {
            to_world,
            contact,
            velocity_z,
            sole_height: self.grounding_sole_height(world, object.full_id),
            max_height: crate::settings::foot_height_limit(self.ground_feet_max_height),
            standing_anchor,
        })
    }

    /// LLWorld::resolveStepHeightGlobal: terrain and the simulator's shared
    /// foot plane only. No object candidates, triangle traces, or shoe probes.
    pub(super) fn legacy_ground_surface(&self, world: &World, frame: Frame, point: Vec3) -> Option<Surface> {
        let terrain = world.ground_height(point).filter(|z| z.is_finite()).map(|z| Surface {
            position: point.with_z(z),
            normal: terrain_normal(world, point),
        });
        let contact = frame.contact.and_then(|plane| {
            let z = (plane.w - plane.x * point.x - plane.y * point.y - 0.05) / plane.z;
            z.is_finite().then_some(Surface {
                position: point.with_z(z.clamp(point.z - 1.0, point.z + 1.0)),
                normal: plane.truncate().normalize_or(Vec3::Z),
            })
        });
        match (terrain, contact) {
            (Some(a), Some(b)) => Some(if a.position.z >= b.position.z { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    /// Short proximity raycast for soft-tissue contact; starts `back_offset` m behind `origin` to catch touching surfaces.
    #[allow(dead_code)]
    pub(super) fn soft_tissue_world_hit(
        &self,
        world: &World,
        origin: Vec3,
        dir: Vec3,
        back_offset: f32,
        reach: f32,
        now: Instant,
        rays: &hover::SupportRays<'_>,
    ) -> Option<(Vec3, Vec3, Vec3)> {
        let dir = dir.normalize_or_zero();
        if dir.length_squared() < 0.5 || !origin.is_finite() {
            return None;
        }
        let start = origin - dir * back_offset;
        let max_t = back_offset + reach;
        let ray = (start, dir);
        let mut candidates = Vec::new();
        rays.candidates(ray, &mut candidates);

        let mut best: Option<(f32, Vec3, Vec3, Vec3)> = None;
        for &idx in &candidates {
            let Some(object) = world.objects.get(idx) else {
                continue;
            };
            let Some(gpu) = self.gpu.get(idx) else {
                continue;
            };
            if !Self::foot_support_candidate(gpu, object) {
                continue;
            }
            let cur_max_t = best.map_or(max_t, |(bt, ..)| bt);
            let (obj_c, obj_r) = gpu.sphere();
            if obj_c.is_finite() && obj_r.is_finite() && obj_r > 0.0 {
                let to = obj_c - start;
                let along = to.dot(dir).clamp(0.0, cur_max_t);
                let closest = start + dir * along;
                let pad_r = obj_r * 1.10 + 0.25;
                if closest.distance_squared(obj_c) > pad_r * pad_r {
                    continue;
                }
            }
            let Some(hit) = self.support_hit_bounded(world, idx, ray, cur_max_t, now) else {
                continue;
            };
            if !hit.t.is_finite() || !(0.0..=cur_max_t).contains(&hit.t) || !hit.normal.is_finite() {
                continue;
            }
            let n = hit.normal.normalize_or_zero();
            if n.dot(dir) >= -0.15 {
                continue;
            }
            let vel = if object.velocity.is_finite() {
                object.velocity.clamp_length_max(8.0)
            } else {
                Vec3::ZERO
            };
            if best.is_none_or(|(bt, ..)| hit.t < bt) {
                best = Some((hit.t, start + dir * hit.t, n, vel));
            }
        }

        let terrain_max_t = best.map_or(max_t, |(bt, ..)| bt);
        if let Some((t_terr, hit_p, tn)) = terrain_segment_hit_with(
            |p| world.ground_height(p),
            |p| terrain_normal(world, p),
            start,
            dir,
            terrain_max_t,
            back_offset,
        ) && best.is_none_or(|(bt, ..)| t_terr < bt)
        {
            best = Some((t_terr, hit_p, tn, Vec3::ZERO));
        }

        best.map(|(_, p, n, v)| (p, n, v))
    }

    /// Batched Euclidean world-surface query across solid non-phantom unworn world volumes
    /// (`GpuGeom::pick_faces` + `PickAccel::for_each_in_box`, analytical OBB/ellipsoid fallback)
    /// and terrain heightfields, transforming winning contact planes into `root` skeleton space.
    pub(super) fn gather_world_surface_planes(
        &self,
        world: &World,
        root: (Vec3, glam::Quat),
        probes: &[super::collider_bank::WorldSurfaceProbe],
        include_objects: bool,
        now: Instant,
        out_planes: &mut Vec<super::soft_tissue::ContactPlane>,
    ) {
        if probes.is_empty() || !root.0.is_finite() || !root.1.is_finite() {
            return;
        }
        let inv_root = root.1.inverse();
        let mut push_plane = |pt_w: Vec3, n_w: Vec3, vel_w: Vec3, zone: u8| {
            let point = inv_root * (pt_w - root.0);
            let normal = (inv_root * n_w).normalize_or_zero();
            if !point.is_finite() || normal.length_squared() < 0.5 {
                return;
            }
            let velocity = if vel_w.is_finite() {
                (inv_root * vel_w).clamp_length_max(8.0)
            } else {
                Vec3::ZERO
            };
            for existing in out_planes.iter() {
                if existing.zone == zone
                    && existing.normal.dot(normal) > 0.965
                    && (existing.point - point).dot(normal).abs() < 0.015
                    && existing.point.distance_squared(point) < 0.35 * 0.35
                {
                    return;
                }
            }
            out_planes.push(super::soft_tissue::ContactPlane {
                point,
                normal,
                velocity,
                zone,
            });
        };

        // 1. Terrain heightfield Euclidean signed-distance contacts.
        for probe in probes {
            if !probe.center_w.is_finite() || probe.radius <= 0.0 {
                continue;
            }
            if let Some(gz) = world.ground_height(probe.center_w).filter(|z| z.is_finite()) {
                let dz = probe.center_w.z - gz;
                if dz <= probe.radius && dz >= -0.18 {
                    let n_w = terrain_normal(world, probe.center_w);
                    let ground_pt = Vec3::new(probe.center_w.x, probe.center_w.y, gz);
                    let signed_d = (probe.center_w - ground_pt).dot(n_w);
                    if signed_d <= probe.radius && signed_d >= -0.18 {
                        let closest_w = probe.center_w - n_w * signed_d;
                        push_plane(closest_w, n_w, Vec3::ZERO, probe.zone);
                    }
                }
            }
        }

        if !include_objects {
            return;
        }

        // 2. Solid world objects (non-Phantom, unworn, non-HUD volumes/meshes/sculpts) in one union AABB pass.
        let mut box_min = Vec3::splat(f32::INFINITY);
        let mut box_max = Vec3::splat(f32::NEG_INFINITY);
        let mut any_valid = false;
        for probe in probes {
            if probe.center_w.is_finite() && probe.radius > 0.0 {
                let pad = Vec3::splat(probe.radius + 0.04);
                box_min = box_min.min(probe.center_w - pad);
                box_max = box_max.max(probe.center_w + pad);
                any_valid = true;
            }
        }
        if !any_valid {
            return;
        }

        let sphere_vol = aurora_prim::VolumeParams {
            profile: aurora_prim::ProfileParams {
                curve_type: aurora_prim::params::LL_PCODE_PROFILE_CIRCLE_HALF,
                ..Default::default()
            },
            path: aurora_prim::PathParams {
                curve_type: aurora_prim::params::LL_PCODE_PATH_CIRCLE,
                ..Default::default()
            },
            sculpt: None,
        };

        let mut candidates = Vec::new();
        self.pick.box_candidates(box_min, box_max, &mut candidates);
        for idx in candidates {
            let Some(g) = self.gpu.get(idx) else {
                continue;
            };
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            if !Self::foot_support_candidate(g, o) {
                continue;
            }
            // Walk up parent links (up to 8) to reject freshly arrived avatar attachments before owner_avatar syncs.
            let mut attached_to_avatar = false;
            let mut cur = o;
            for _ in 0..8 {
                if cur.is_avatar() {
                    attached_to_avatar = true;
                    break;
                }
                if cur.parent_id == 0 {
                    break;
                }
                let Some(parent) = world.objects.parent_of(cur).and_then(|p| world.objects.get(p)) else {
                    break;
                };
                cur = parent;
            }
            if attached_to_avatar {
                continue;
            }

            let Some((obj_pos, obj_rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let scale = world.visual_scale_at(idx, now);
            if !scale.is_finite() || scale.abs().min_element() < 1e-4 {
                continue;
            }
            let (obj_c, obj_r) = g.sphere();
            if obj_c.is_finite() && obj_r.is_finite() && obj_r > 0.0 {
                let r_pad = obj_r * 1.08 + 0.25;
                if obj_c.clamp(box_min, box_max).distance_squared(obj_c) > r_pad * r_pad
                    && obj_pos.clamp(box_min, box_max).distance_squared(obj_pos) > r_pad * r_pad
                {
                    continue;
                }
            }
            let obj_vel_at = |p_w: Vec3| -> Vec3 {
                let v = o.velocity + o.angular_velocity.cross(p_w - obj_pos);
                if v.is_finite() { v } else { Vec3::ZERO }
            };

            let held = self.foot_support.key(idx, o.full_id).filter(|k| self.geom_ready(k).is_some());
            let ready = held.or(g.geom).and_then(|k| self.geom_ready(&k).map(|geom| (k, geom)));
            let exact_ellipsoid = o.volume == sphere_vol && o.extra.sculpt.is_none();

            if let Some((key, geom)) = ready.filter(|_| !exact_ellipsoid) {
                let model = self.drawn_model(g, o, scale, Some(key), obj_pos, obj_rot);
                let det = model.determinant();
                if !det.is_finite() || det.abs() <= 1e-10 {
                    continue;
                }
                let inv = model.inverse();
                let det_sign = det.signum();

                for probe in probes {
                    if !probe.center_w.is_finite() || probe.radius <= 0.0 {
                        continue;
                    }
                    let reach = probe.radius;
                    let c_loc = inv.transform_point3(probe.center_w);
                    let half_loc = super::collider_bank::local_search_extents(inv, reach);
                    if (c_loc + half_loc).cmplt(geom.min).any() || (c_loc - half_loc).cmpgt(geom.max).any() {
                        continue;
                    }
                    let q_min = c_loc - half_loc;
                    let q_max = c_loc + half_loc;

                    let mut best: Option<(f32, Vec3, Vec3)> = None;
                    for face in geom.pick_faces.iter().flatten() {
                        if (c_loc - face.bounds.center).abs().cmpgt(face.bounds.half + half_loc).any() {
                            continue;
                        }
                        let mut test_tri = |p0: Vec3, p1: Vec3, p2: Vec3| {
                            let w0 = model.transform_point3(p0);
                            let w1 = model.transform_point3(p1);
                            let w2 = model.transform_point3(p2);
                            let Some(n_w) = ((w1 - w0).cross(w2 - w0) * det_sign).try_normalize() else {
                                return;
                            };
                            let cp_w = super::collider_bank::closest_point_on_triangle(probe.center_w, w0, w1, w2);
                            let d2 = probe.center_w.distance_squared(cp_w);
                            if d2 <= reach * reach && best.is_none_or(|b| d2 < b.0) {
                                best = Some((d2, cp_w, n_w));
                            }
                        };
                        if face.indices.len() / 3 >= super::pick_accel::MIN_TRIANGLES {
                            let accel = face.accel.get_or_build(&face.positions, &face.indices);
                            accel.for_each_in_box(&face.positions, &face.indices, q_min, q_max, test_tri);
                        } else {
                            for tri in face.indices.as_chunks::<3>().0 {
                                let p = |i: u16| face.positions.get(i as usize).map(|v| Vec3::from_array(*v));
                                if let (Some(p0), Some(p1), Some(p2)) = (p(tri[0]), p(tri[1]), p(tri[2])) {
                                    let t_min = p0.min(p1).min(p2);
                                    let t_max = p0.max(p1).max(p2);
                                    if !t_max.cmplt(q_min).any() && !t_min.cmpgt(q_max).any() {
                                        test_tri(p0, p1, p2);
                                    }
                                }
                            }
                        }
                    }

                    if let Some((_, cp_w, tri_n_w)) = best {
                        let n_w = super::collider_bank::resolve_surface_normal(probe.center_w, probe.core_w, cp_w, tri_n_w);
                        push_plane(cp_w, n_w, obj_vel_at(cp_w), probe.zone);
                    }
                }
            } else {
                let half_w = scale.abs() * 0.5;
                let inv_rot = obj_rot.inverse();
                for probe in probes {
                    if !probe.center_w.is_finite() || probe.radius <= 0.0 {
                        continue;
                    }
                    let p_obj = inv_rot * (probe.center_w - obj_pos);
                    if (p_obj.abs() - half_w).max_element() > probe.radius {
                        continue;
                    }
                    let (surf_obj, norm_obj) = super::collider_bank::primitive_surface(p_obj, half_w, exact_ellipsoid);
                    let cp_w = obj_pos + obj_rot * surf_obj;
                    let face_n_w = (obj_rot * norm_obj).normalize_or(Vec3::Z);
                    let inside = if exact_ellipsoid {
                        (p_obj / half_w.max(Vec3::splat(1e-4))).length_squared() <= 1.0
                    } else {
                        (half_w - p_obj.abs()).min_element() >= 0.0
                    };
                    let hit_ok = if inside {
                        cp_w.distance(probe.center_w) <= 0.14
                    } else {
                        cp_w.distance_squared(probe.center_w) <= probe.radius * probe.radius
                    };
                    if hit_ok {
                        let n_w = if inside {
                            face_n_w
                        } else {
                            (probe.center_w - cp_w).try_normalize().unwrap_or(face_n_w)
                        };
                        push_plane(cp_w, n_w, obj_vel_at(cp_w), probe.zone);
                    }
                }
            }
        }
    }

    pub(super) fn ground_surface(
        &self,
        world: &World,
        frame: Frame,
        ankle: Vec3,
        now: Instant,
        rays: &hover::SupportRays<'_>,
    ) -> Option<Surface> {
        let reach = crate::settings::MAX_GROUND_FEET_HEIGHT + 0.002;
        let ray = (ankle + Vec3::Z * reach, -Vec3::Z);
        let mut candidates = Vec::new();
        rays.candidates(ray, &mut candidates);
        let hit = candidates
            .iter()
            .filter_map(|&idx| {
                let object = world.objects.get(idx)?;
                let gpu = self.gpu.get(idx)?;
                if !Self::foot_support_candidate(gpu, object) {
                    return None;
                }
                // (the highest level: the drawn one follows the camera, #1281)
                self.support_hit(world, idx, ray, now)
                    .filter(|hit| hit.t.is_finite() && (0.0..=reach * 2.0).contains(&hit.t) && hit.normal.is_finite() && hit.normal.z > 0.1)
            })
            .min_by(|a, b| a.t.total_cmp(&b.t));
        let terrain = world
            .ground_height(ankle)
            .filter(|z| z.is_finite() && (ankle.z - z).abs() <= reach)
            .map(|z| Surface {
                position: ankle.with_z(z),
                normal: terrain_normal(world, ankle),
            });
        let object = hit.map(|hit| Surface {
            position: ray.0 + ray.1 * hit.t,
            normal: hit.normal.normalize_or(Vec3::Z),
        });
        // Exact steps take precedence over extending one simulator contact
        // plane across both feet. Contact is useful while geometry is loading.
        let support = match (object, terrain) {
            (Some(a), Some(b)) => Some(if a.position.z >= b.position.z { a } else { b }),
            (a, b) => a.or(b),
        };
        if object.is_some() {
            return support;
        }
        let contact = frame.contact.and_then(|p| {
            let z = (p.w - p.x * ankle.x - p.y * ankle.y - 0.05) / p.z;
            (z.is_finite() && (ankle.z - z).abs() <= reach).then_some(Surface {
                position: ankle.with_z(z),
                normal: p.truncate().normalize_or(Vec3::Z),
            })
        });
        match (support, contact) {
            (Some(a), Some(b)) => Some(if a.position.z >= b.position.z { a } else { b }),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
impl Scene {
    /// Exercise both paths on the same geometry, including the full-detail
    /// mesh held by foot_support and the sit frame without foot placement.
    pub(super) fn checked_ground_surface(&self, world: &World, frame: Frame, ankle: Vec3, now: Instant) -> Option<Surface> {
        let trace = |anchored| {
            let rays = hover::SupportRays::new(&self.pick, &self.gpu, anchored);
            self.ground_surface(world, frame, ankle, now, &rays)
        };
        let full = trace(0);
        let compact = trace(usize::MAX);
        let plane = |s: Surface| (s.position, s.normal);
        assert_eq!(compact.map(plane), full.map(plane));
        compact
    }
}

fn terrain_normal(world: &World, p: Vec3) -> Vec3 {
    let height = world.ground_height(p).unwrap_or(p.z);
    let sample = |offset| world.ground_height(p + offset).unwrap_or(height);
    Vec3::new(
        sample(-Vec3::X * 0.1) - sample(Vec3::X * 0.1),
        sample(-Vec3::Y * 0.1) - sample(Vec3::Y * 0.1),
        0.2,
    )
    .normalize_or(Vec3::Z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;

    #[test]
    fn grounding_support_uses_exact_steps_and_excludes_phantom_or_worn_geometry() {
        let (mut world, mut scene, front, _) = super::super::picking::tests::scene_with_two_objects();
        let object = world.objects.get_mut(front).expect("platform");
        object.update_flags = 0;
        object.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        scene.gpu[front].center = Vec3::new(3.0, 0.0, 50.0);
        scene.gpu[front].radius = 1.0;
        scene.pick.set(front, hover::PickEntry::of(&scene.gpu[front]));
        let mut frame = Frame {
            to_world: Mat4::IDENTITY,
            contact: Some(Vec4::new(0.0, 0.0, 1.0, 50.9)),
            velocity_z: 0.0,
            sole_height: None,
            max_height: crate::settings::DEFAULT_GROUND_FEET_HEIGHT,
            standing_anchor: false,
        };
        let ankle = Vec3::new(3.0, 0.0, 50.7);
        let now = Instant::now();
        let support = scene.checked_ground_surface(&world, frame, ankle, now).expect("platform top");
        let native = scene.legacy_ground_surface(&world, frame, ankle).expect("native contact");
        assert!(
            (native.position.z - 50.85).abs() < 0.001,
            "native support must ignore exact object geometry"
        );
        assert!(
            (support.position.z - 50.5).abs() < 0.001,
            "exact step overrides one higher contact plane"
        );
        assert!(support.normal.z > 0.99);
        world.objects.get_mut(front).unwrap().update_flags = crate::build::edits::FLAGS_PHANTOM;
        let contact = scene.checked_ground_surface(&world, frame, ankle, now).expect("contact fallback");
        assert!((contact.position.z - 50.85).abs() < 0.001);
        frame.contact = None;
        assert!(scene.checked_ground_surface(&world, frame, ankle, now).is_none());
        world.objects.get_mut(front).unwrap().update_flags = 0;
        scene.gpu[front].owner_avatar = Some(front);
        assert!(scene.checked_ground_surface(&world, frame, ankle, now).is_none());

        // The pick index can lag a change of attachment or skin by a sync.
        scene.gpu[front].rigged = true;
        scene.pick.set(front, hover::PickEntry::of(&scene.gpu[front]));
        scene.gpu[front].owner_avatar = None;
        assert!(scene.checked_ground_surface(&world, frame, ankle, now).is_none());
        scene.gpu[front].rigged = false;
        let detached = scene.checked_ground_surface(&world, frame, ankle, now).expect("detached platform");
        assert_eq!(detached.position, support.position);
        assert_eq!(detached.normal, support.normal);
    }

    #[test]
    fn grounding_movement_scope_covers_signals_custom_motion_and_immediate_input() {
        let _inline = super::super::jobs::execute_inline_on_this_thread();
        let (mut world, mut scene, _, _) = super::super::picking::tests::scene_with_two_objects();
        scene.foot_scope = super::super::foot_scope::Scope::from_mode("all");
        let now = Instant::now();
        world.agent.flying = false;
        scene.ground_avatar_feet = true;
        let own = world.objects.index_of_uuid(&world.agent_id).expect("own avatar");
        let remote = world
            .objects
            .iter()
            .find(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
            .map(|(i, _)| i)
            .expect("other avatar");
        let remote_id = world.objects.get(remote).expect("remote").full_id;
        for id in [world.agent_id, remote_id] {
            scene.palette_base(id);
        }
        scene.update_poses(&mut world, Vec3::ZERO, now);
        for delay in [0, 250, 500] {
            scene.update_auto_hover(&mut world, false, 0.0, true, now + std::time::Duration::from_millis(delay));
        }
        for (idx, id) in [(own, world.agent_id), (remote, remote_id)] {
            for state in [crate::ao::State::Walking, crate::ao::State::Running, crate::ao::State::CrouchWalk] {
                world
                    .animations
                    .insert(id, vec![crate::world::PlayingAnimation::from_signal(state.motion(), 1, now, None)]);
                assert!(scene.grounding_frame(&world, idx, now).is_none(), "locomotion should be opt-in");
                scene.ground_feet_while_moving = true;
                assert!(scene.grounding_frame(&world, idx, now).is_some());
                scene.ground_feet_while_moving = false;
            }
            world.animations.insert(id, Vec::new());
            if idx == own {
                world.agent.velocity = Vec3::X * 0.2;
            } else {
                world.objects.get_mut(idx).expect("remote").velocity = Vec3::X * 0.2;
            }
            assert!(scene.grounding_frame(&world, idx, now).is_none(), "custom AO or a push still moves");
            if idx == own {
                world.agent.velocity = Vec3::ZERO;
            } else {
                world.objects.get_mut(idx).expect("remote").velocity = Vec3::ZERO;
            }
            world.animations.insert(
                id,
                vec![crate::world::PlayingAnimation::from_signal(
                    crate::ao::State::TurningLeft.motion(),
                    1,
                    now,
                    None,
                )],
            );
            assert!(
                scene.grounding_frame(&world, idx, now).is_some(),
                "turning in place retains support"
            );
        }
        scene.ground_feet_own_moving = true;
        assert!(scene.grounding_frame(&world, own, now).is_none(), "input precedes velocity");
        assert!(
            scene.grounding_frame(&world, remote, now).is_some(),
            "own input does not suppress others"
        );
        scene.ground_feet_own_moving = false;
        assert!(scene.grounding_frame(&world, own, now).is_some(), "support returns at rest");
    }

    #[test]
    fn grounding_native_standing_anchor_is_not_a_manual_or_object_seat() {
        let (mut world, mut scene, _, _) = super::super::picking::tests::scene_with_two_objects();
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("own avatar");
        let now = Instant::now();
        scene.ground_avatar_feet = true;
        world.agent.flying = false;
        world.agent.ground_sit = true;
        assert!(scene.grounding_frame(&world, idx, now).is_none(), "manual ground sit");
        scene.ground_feet_native_stand = true;
        world.agent.velocity = Vec3::new(0.2, 0.0, -2.0);
        assert!(
            scene
                .grounding_frame(&world, idx, now)
                .expect("owned standing anchor")
                .standing_anchor
        );
        scene.ground_feet_own_moving = true;
        assert!(
            scene.grounding_frame(&world, idx, now).is_none(),
            "voluntary departure still releases IK"
        );
        scene.ground_feet_own_moving = false;
        world.agent.seated = true;
        assert!(scene.grounding_frame(&world, idx, now).is_none(), "an actual seat always wins");
        world.agent.seated = false;
        world.objects.get_mut(idx).expect("own").parent_id = 970;
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        world.objects.get_mut(idx).expect("own").parent_id = 0;
        world.agent.flying = true;
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        world.agent.flying = false;
        world.agent.ground_sit = false;
        world.agent.velocity = Vec3::ZERO;
        assert!(
            !scene.grounding_frame(&world, idx, now).expect("standing normally").standing_anchor,
            "stale anchor flag must not escape ground sit"
        );
    }

    #[test]
    fn grounding_ground_sit_height_keeps_a_manual_ground_sit_frame_only() {
        let (mut world, mut scene, _, _) = super::super::picking::tests::scene_with_two_objects();
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("own avatar");
        let now = Instant::now();
        scene.ground_avatar_feet = true;
        world.agent.flying = false;
        world.agent.ground_sit = true;
        assert!(scene.grounding_frame(&world, idx, now).is_none(), "off by default");
        scene.ground_sit_height = true;
        let frame = scene.grounding_frame(&world, idx, now).expect("ground sit frame");
        assert!(!frame.standing_anchor, "a ground sit is not the standing anchor");
        world.agent.seated = true;
        assert!(
            scene.grounding_frame(&world, idx, now).is_none(),
            "an object seat is never corrected"
        );
        world.agent.seated = false;
        scene.ground_avatar_feet = false;
        assert!(
            scene.grounding_frame(&world, idx, now).is_none(),
            "with foot placement off, its frame comes from ground_sit_frame"
        );
    }

    #[test]
    fn grounding_automatic_ground_hover_finds_the_ground_without_foot_placement() {
        // Aurora feet and Dynamic ground sit off, automatic ground hover on:
        // our ground sit's frame reaches the controller and is the one the
        // scene's ground query casts in (it used to cast only in foot
        // placement's, so the solve found no ground and gave nothing).
        let _inline = super::super::jobs::execute_inline_on_this_thread();
        let (mut world, mut scene, floor, _) = super::super::picking::tests::indexed_scene_with_two_objects();
        let now = Instant::now();
        world.agent.flying = false;
        world.agent.seated = false;
        world.agent.ground_sit = true;
        let main = world.main_region.expect("main region");
        world.regions.get_mut(&main).expect("region").avatar_hover_height = true;
        world.hover_height.set_ground_automatic(true);
        world.hover_height.set_posture(crate::world::hover_height::Posture::OnGround);
        scene.ground_avatar_feet = false;
        scene.ground_sit_height = false;
        let me = world.agent_id;
        scene.palette_base(me);
        let idx = world.objects.index_of_uuid(&me).expect("own avatar");
        assert!(scene.grounding_frame(&world, idx, now).is_none(), "no foot placement frame");
        scene.update_poses(&mut world, Vec3::ZERO, now);
        let motions = scene.motions.get(&me).expect("our controller");
        assert_eq!(motions.sit_height, Some(crate::settings::DEFAULT_GROUND_SIT_HEIGHT));
        assert!(motions.sit_server && !motions.sit_limbs);
        let frame = motions.support_frame().expect("the ground query has the sit frame");
        // a floor prim right under the avatar's root answers that query
        let root = frame.to_world.w_axis.truncate();
        // (the fixture's one-quad prim, turned flat: its top 0.5 m over its centre)
        let object = world.objects.get_mut(floor).expect("floor prim");
        object.update_flags = 0;
        object.position = root - Vec3::Z;
        object.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        scene.gpu[floor].center = root - Vec3::Z;
        scene.gpu[floor].radius = 1.0;
        scene.pick.set(floor, hover::PickEntry::of(&scene.gpu[floor]));
        let hit = scene
            .checked_ground_surface(&world, frame, root, now)
            .expect("the floor under the sit");
        assert!((hit.position.z - (root.z - 0.5)).abs() < 0.01, "{:?}", hit.position);
    }

    #[test]
    fn grounding_dynamic_ground_sit_works_without_foot_placement() {
        // Its own group now: with Aurora foot placement off, our ground sit
        // and the other avatars of the budget still get a ground frame.
        let (mut world, mut scene, _, _) = super::super::picking::tests::scene_with_two_objects();
        scene.foot_scope = super::super::foot_scope::Scope::from_mode("all");
        let now = Instant::now();
        world.agent.flying = false;
        world.agent.seated = false;
        scene.ground_avatar_feet = false;
        scene.ground_sit_height = true;
        let own = world.objects.index_of_uuid(&world.agent_id).expect("own avatar");
        let remote = world
            .objects
            .iter()
            .find(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
            .map(|(i, _)| i)
            .expect("other avatar");
        assert!(scene.grounding_frame(&world, remote, now).is_none(), "no foot placement frame");
        assert!(scene.ground_sit_frame(&world, remote, now).is_none(), "standing about: none");
        let remote_id = world.objects.get(remote).expect("remote").full_id;
        world.animations.insert(
            remote_id,
            vec![crate::world::PlayingAnimation::from_signal(
                crate::ao::State::GroundSit.motion(),
                1,
                now,
                None,
            )],
        );
        assert!(
            scene.ground_sit_frame(&world, remote, now).is_some(),
            "the other avatar's sit frame"
        );
        assert!(scene.ground_sit_frame(&world, own, now).is_none(), "standing: none for us");
        world.agent.ground_sit = true;
        assert!(scene.ground_sit_frame(&world, own, now).is_some(), "our ground sit");
        scene.foot_scope = super::super::foot_scope::Scope::default();
        scene.set_foot_scope_limit(0);
        assert!(scene.ground_sit_frame(&world, remote, now).is_none(), "outside the budget");
        scene.ground_sit_height = false;
        assert!(
            scene.ground_sit_frame(&world, own, now).is_some(),
            "the automatic hover still needs ours"
        );
    }

    #[test]
    fn grounding_ground_sit_height_reaches_other_avatars_within_the_foot_budget() {
        // Others' ground sits are recognised by the sit motion they play
        // (the Controller); their frame follows the shared foot budget.
        let _inline = super::super::jobs::execute_inline_on_this_thread();
        let (mut world, mut scene, _, _) = super::super::picking::tests::scene_with_two_objects();
        scene.foot_scope = super::super::foot_scope::Scope::from_mode("all");
        let now = Instant::now();
        world.agent.flying = false;
        scene.ground_avatar_feet = true;
        scene.ground_sit_height = true;
        let remote = world
            .objects
            .iter()
            .find(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
            .map(|(i, _)| i)
            .expect("other avatar");
        let remote_id = world.objects.get(remote).expect("remote").full_id;
        for id in [world.agent_id, remote_id] {
            scene.palette_base(id);
        }
        scene.update_poses(&mut world, Vec3::ZERO, now);
        for delay in [0, 250, 500] {
            scene.update_auto_hover(&mut world, false, 0.0, true, now + std::time::Duration::from_millis(delay));
        }
        world.animations.insert(
            remote_id,
            vec![crate::world::PlayingAnimation::from_signal(
                crate::ao::State::GroundSit.motion(),
                1,
                now,
                None,
            )],
        );
        let frame = scene.grounding_frame(&world, remote, now).expect("an allowed avatar's ground sit");
        assert!(!frame.standing_anchor);
        scene.foot_scope = super::super::foot_scope::Scope::default();
        scene.set_foot_scope_limit(0);
        assert!(
            scene.grounding_frame(&world, remote, now).is_none(),
            "outside the other-avatar budget"
        );
    }

    #[test]
    fn grounding_frame_respects_disable_seating_flight_and_preview() {
        let (mut world, mut scene, _, _) = super::super::picking::tests::scene_with_two_objects();
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("own avatar");
        let now = Instant::now();
        world.agent.flying = false;
        assert!(scene.grounding_frame(&world, idx, now).is_none(), "placement defaults off");
        assert!(
            scene.legacy_grounding_frame(&world, idx, now).is_some(),
            "native placement defaults on"
        );
        scene.ground_avatar_feet = true;
        assert!(scene.grounding_frame(&world, idx, now).is_some());
        scene.ground_feet_max_height = 1.0;
        assert_eq!(scene.grounding_frame(&world, idx, now).expect("enabled").max_height, 1.0);
        scene.ground_feet_max_height = 0.0;
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        assert!(
            scene.legacy_grounding_frame(&world, idx, now).is_some(),
            "the Aurora height limit does not gate native context"
        );
        scene.ground_feet_max_height = 0.4;
        scene.ground_avatar_feet = false;
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        scene.ground_avatar_feet = true;
        world.agent.flying = true;
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        assert!(scene.legacy_grounding_frame(&world, idx, now).is_none());
        world.agent.flying = false;
        world.objects.get_mut(idx).unwrap().parent_id = 970;
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        assert!(scene.legacy_grounding_frame(&world, idx, now).is_none());
        world.objects.get_mut(idx).unwrap().parent_id = 0;
        world.animation_preview_clock = Some((Uuid::nil(), now, now));
        assert!(scene.grounding_frame(&world, idx, now).is_none());
        assert!(scene.legacy_grounding_frame(&world, idx, now).is_none());
    }
}

/// Intersects the finite segment `start + dir * t` (`t` in `0..=max_t`) with a
/// heightfield, returning `(t, hit_point, normal)` for the first downward entry.
fn terrain_segment_hit_with(
    height: impl Fn(Vec3) -> Option<f32>,
    normal: impl Fn(Vec3) -> Vec3,
    start: Vec3,
    dir: Vec3,
    max_t: f32,
    back_offset: f32,
) -> Option<(f32, Vec3, Vec3)> {
    if !max_t.is_finite() || max_t <= 0.0 {
        return None;
    }
    let signed_z = |t: f32| -> Option<f32> {
        let p = start + dir * t;
        height(p).filter(|z| z.is_finite()).map(|gz| p.z - gz)
    };

    const STEPS: usize = 8;
    let mut prev: Option<(f32, f32)> = None;
    if let Some(f0) = signed_z(0.0) {
        if f0 <= 0.0 {
            if f0 >= -(back_offset + 0.05) {
                let p0 = start.with_z(start.z - f0);
                let tn = normal(p0).normalize_or(Vec3::Z);
                if tn.dot(dir) < -0.15 {
                    return Some((0.0, p0, tn));
                }
            }
        }
        prev = Some((0.0, f0));
    }

    for i in 1..=STEPS {
        let t_cur = max_t * (i as f32 / STEPS as f32);
        let Some(f_cur) = signed_z(t_cur) else {
            prev = None;
            continue;
        };
        if let Some((mut lo, f_lo)) = prev
            && f_lo > 0.0
            && f_cur <= 0.0
        {
            let mut hi = t_cur;
            for _ in 0..10 {
                let mid = 0.5 * (lo + hi);
                match signed_z(mid) {
                    Some(fm) if fm > 0.0 => lo = mid,
                    Some(_) => hi = mid,
                    None => break,
                }
            }
            let t_hit = 0.5 * (lo + hi);
            let p_ray = start + dir * t_hit;
            let gz = height(p_ray).filter(|z| z.is_finite()).unwrap_or(p_ray.z);
            let hit_p = p_ray.with_z(gz);
            let tn = normal(hit_p).normalize_or(Vec3::Z);
            if tn.dot(dir) < -0.15 && (0.0..=max_t).contains(&t_hit) {
                return Some((t_hit, hit_p, tn));
            }
        }
        prev = Some((t_cur, f_cur));
    }
    None
}

#[cfg(test)]
mod soft_tissue_terrain_tests {
    use super::*;

    #[test]
    fn terrain_segment_hit_enforces_range_and_slope_ordering() {
        let back_offset = 0.055_f32;
        let reach = 0.085_f32;
        let max_t = back_offset + reach;

        // Angled probe that does not reach flat terrain within 0..=max_t must miss.
        let origin = Vec3::new(0.0, 0.0, 0.07);
        let angled = Vec3::new((1.0_f32 - 0.16).sqrt(), 0.0, -0.4).normalize();
        let start = origin - angled * back_offset;
        assert!(terrain_segment_hit_with(|_| Some(0.0), |_| Vec3::Z, start, angled, max_t, back_offset).is_none());

        // Vertical control hits at t = 0.055 + 0.07 = 0.125.
        let v_dir = -Vec3::Z;
        let v_start = origin - v_dir * back_offset;
        let (tv, pv, _) = terrain_segment_hit_with(|_| Some(0.0), |_| Vec3::Z, v_start, v_dir, max_t, back_offset).expect("vertical hit");
        assert!((tv - 0.125).abs() < 1e-3, "tv={tv}");
        assert!(pv.z.abs() < 1e-3);

        // Sloped terrain z = x with origin (0,0,0.04) and dir (0.8,0,-0.6): exact hit at t = 0.117 / 1.4 = 0.08357.
        let s_origin = Vec3::new(0.0, 0.0, 0.04);
        let s_dir = Vec3::new(0.8, 0.0, -0.6);
        let s_start = s_origin - s_dir * back_offset;
        let slope_n = Vec3::new(-1.0, 0.0, 1.0).normalize();
        let (ts, ps, ns) = terrain_segment_hit_with(|p| Some(p.x), |_| slope_n, s_start, s_dir, max_t, back_offset).expect("slope hit");
        let expected_t = 0.117_f32 / 1.4;
        assert!((ts - expected_t).abs() < 1e-3, "ts={ts}, expected={expected_t}");
        assert!(ts < 0.100, "slope hit should precede an object at t=0.100");
        assert!((ps.z - ps.x).abs() < 1e-3);
        assert!(ns.dot(slope_n) > 0.999);
    }
}
