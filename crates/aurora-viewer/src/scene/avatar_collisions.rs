//! World-space solid object, terrain, and inter-avatar limb contact queries
//! for Enhanced soft-tissue avatar physics (#1786).
//!
//! Runs read-only on pose workers alongside `Scene::ground_surface`:
//! - **Solid world objects**: non-`Phantom` (`FLAGS_PHANTOM == 0`), unworn,
//!   non-HUD `LL_PCODE_VOLUME` prims, sculpts and static meshes, tested in
//!   true Euclidean world metres against exact CPU surface triangles
//!   (`GpuGeom::pick_faces` + `PickAccel` BVH when large, analytical OBB/sphere
//!   fallback while streaming) using skin-flush sub-surface depths from
//!   `pose.levers` so objects deflect soft tissue only upon touching the skin.
//! - **Terrain**: heightfield elevation and surface normal when an avatar sits,
//!   crawls or lies on the ground.
//! - **Nearby avatars**: world-space head, torso, upper-arm, forearm, hand,
//!   thigh, calf and foot capsules (with finite-difference velocities) of other
//!   avatars within [`AVATAR_REACH`].

use super::anim::{self, Rig, SkeletonBase};
use super::appendage_physics::{
    AppendageCapsule, AppendageContacts, AppendageGeometry, AppendageSimProbes, AppendageSurface, CAP_FLAG_SELF_BODY, CAP_FLAG_SELF_HEAD,
    CAP_FLAG_SKIP_LINK0, MAX_APPENDAGE_CAPSULES, MAX_APPENDAGE_SURFACES,
};
use super::enhanced_physics::{
    ContactSource, EnhancedRig, ExternalContacts, LocalContact, MAX_TARGET_CONTACTS, directional_skin_radius, shaped_targets,
    world_skin_depths,
};
use super::hair_physics::{HAIR_LINKS, HAIR_STRANDS, HairContacts, HairGeometry, HairSimProbes, MAX_HAIR_CAPSULES, MAX_HAIR_SURFACES};
use super::*;

const AVATAR_REACH: f32 = 2.4;
const SURFACE_MARGIN: f32 = 0.062;
const CAPSULE_LIFETIME: f32 = 0.25;
const MAX_IMPACT_VEL: f32 = 12.0;
const CAPSULE_SLOTS: usize = 38;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct WorldCapsule {
    pub a: Vec3,
    pub b: Vec3,
    pub vel_a: Vec3,
    pub vel_b: Vec3,
    pub radius: f32,
    pub active: bool,
}

#[derive(Clone, Debug)]
pub(super) struct AvatarCollider {
    pub root: Vec3,
    pub at: Instant,
    pub capsules: [WorldCapsule; CAPSULE_SLOTS],
}

#[derive(Clone, Copy)]
struct RankedContact {
    score: f32,
    contact: LocalContact,
}

/// Distance to the skin along a world contact's approach in parent-bone space.
fn world_contact_radius(target: usize, toward: Vec3, depths: [f32; 4], radii: [f32; 4]) -> f32 {
    let front = depths[target];
    if target >= 2 {
        return front;
    }
    let outer = if target == 0 { toward.y } else { -toward.y };
    let down = (-toward.z).max(0.0);
    let edge_weight = (outer.max(0.0).powi(2) + down * down).min(1.0);
    let edge = (0.86 * radii[target]).max(front);
    front / (1.0 - edge_weight * (1.0 - (front / edge).powi(2))).sqrt()
}

impl Scene {
    /// Exact skeleton-space (`feet ≈ 0`, `mPelvis = avatar_lib.pelvis`) to
    /// rendered world-space matrix for `owner`, matching GPU skinning (`anchors::skeleton_model`).
    pub(super) fn avatar_skeleton_to_world(&self, world: &World, owner: Uuid, root: (Vec3, Quat)) -> Mat4 {
        let base = world
            .avatar_models
            .get(&owner)
            .copied()
            .unwrap_or_else(|| Mat4::from_rotation_translation(root.1, root.0) * Mat4::from_translation(-self.avatar_lib.pelvis));
        if world.couple_partner == Some(owner)
            && let Some(shift) = world.couple_shift(owner, base)
        {
            shift * base
        } else {
            base
        }
    }

    /// Whether `idx` is a solid, non-phantom, unworn world volume that can
    /// physically deflect avatar soft tissue.
    fn solid_physics_collider<'a>(&'a self, world: &'a World, idx: usize) -> Option<(&'a ObjGpu, &'a Object)> {
        let g = self.gpu.get(idx)?;
        let o = world.objects.get(idx)?;
        if !Self::foot_support_candidate(g, o) {
            return None;
        }
        // Guard against freshly arrived attachments before `owner_avatar` syncs:
        // walk up parent links (at most 8) to confirm no ancestor is an avatar.
        let mut cur = o;
        for _ in 0..8 {
            if cur.is_avatar() {
                return None;
            }
            if cur.parent_id == 0 {
                break;
            }
            let Some(parent) = world.objects.parent_of(cur).and_then(|p| world.objects.get(p)) else {
                break;
            };
            cur = parent;
        }
        Some((g, o))
    }

    /// Gather up to [`MAX_TARGET_CONTACTS`] external contacts in parent-bone
    /// local space for `[pec_l, pec_r, belly, butt]`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gather_soft_tissue_contacts(
        &self,
        world: &World,
        owner: Uuid,
        root: (Vec3, Quat),
        erig: &EnhancedRig,
        rig: &Rig,
        base: &SkeletonBase,
        palette: &[[[f32; 4]; 4]],
        now: Instant,
    ) -> ExternalContacts {
        let mut out: ExternalContacts = Default::default();
        let (levers, radii) = shaped_targets(erig, rig, base);
        let world_radii = world_skin_depths(erig, rig, base);

        let skel_to_world = self.avatar_skeleton_to_world(world, owner, root);
        let bone_world = |j: usize| -> Option<(Vec3, Quat)> {
            let m = skel_to_world * Mat4::from_cols_array_2d(palette.get(j)?);
            let (_, r, t) = m.to_scale_rotation_translation();
            (t.is_finite() && r.is_finite()).then_some((t, r.normalize()))
        };
        let (Some(chest_w), Some(torso_w), Some(pelvis_w)) =
            (bone_world(erig.bones[0]), bone_world(erig.bones[1]), bone_world(erig.bones[2]))
        else {
            return out;
        };
        let parents = [chest_w, chest_w, torso_w, pelvis_w];
        let centers_w: [Vec3; 4] = std::array::from_fn(|k| parents[k].0 + parents[k].1 * levers[k]);
        // Bound the search by the widest approach, then narrow it to the actual
        // surface normal for both the spring and the soft contact pressure.
        let max_skin: [f32; 4] = std::array::from_fn(|i| world_contact_radius(i, Vec3::NEG_Z, world_radii, radii));
        let surface_radius =
            |target: usize, normal: Vec3| world_contact_radius(target, parents[target].1.inverse() * -normal, world_radii, radii);
        // Keep the central seat sample and cover both cheeks up to the upper
        // edge and down to the gluteal fold. Rank once per physical collider.
        let probes: [(usize, Vec3, Vec3); 8] = std::array::from_fn(|i| {
            let target = i.min(3);
            let offset = if i < 4 {
                Vec3::ZERO
            } else {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let height = if i < 6 { -0.60 } else { 0.28 };
                Vec3::new(0.12, side * 0.82, height) * radii[3]
            };
            (target, centers_w[target] + parents[target].1 * offset, offset)
        });
        if centers_w.iter().any(|c| !c.is_finite()) {
            return out;
        }

        let mut ranked: [[Option<RankedContact>; MAX_TARGET_CONTACTS]; 4] = [[None; MAX_TARGET_CONTACTS]; 4];
        let mut push_candidate = |target: usize, score: f32, contact: LocalContact| {
            let slots = &mut ranked[target];
            for slot in slots.iter_mut().flatten() {
                if slot.contact.source == contact.source {
                    if score > slot.score {
                        *slot = RankedContact { score, contact };
                    }
                    return;
                }
            }
            if let Some(empty) = slots.iter_mut().find(|s| s.is_none()) {
                *empty = Some(RankedContact { score, contact });
                return;
            }
            if let Some(worst) = slots.iter_mut().min_by(|a, b| a.unwrap().score.total_cmp(&b.unwrap().score))
                && score > worst.unwrap().score
            {
                *worst = Some(RankedContact { score, contact });
            }
        };

        let to_local_contact = |target: usize,
                                tissue_offset: Vec3,
                                source: ContactSource,
                                pt_w: Vec3,
                                n_w: Vec3,
                                vel_w: Vec3,
                                radius: f32,
                                planar: bool,
                                shape_radius: f32,
                                patch_extent: f32|
         -> LocalContact {
            let (p_pos, p_rot) = parents[target];
            let inv_rot = p_rot.inverse();
            let v_clamped = vel_w.clamp_length_max(MAX_IMPACT_VEL);
            LocalContact {
                source,
                segment: None,
                tissue_offset,
                point: inv_rot * (pt_w - p_pos),
                normal: (inv_rot * n_w).normalize_or(Vec3::Z),
                velocity: inv_rot * v_clamped,
                radius,
                shape_radius,
                patch_extent,
                planar,
                active: true,
            }
        };

        // 1. Terrain heightfield contact (sitting/lying/tumbling on land).
        for (target, c_w, offset) in probes {
            if let Some(gz) = world.ground_height(c_w).filter(|z| z.is_finite()) {
                let reach = max_skin[target] + SURFACE_MARGIN;
                if c_w.z - gz <= reach && c_w.z - gz >= -0.15 {
                    let n_w = sample_terrain_normal(world, c_w, gz);
                    let ground_pt = Vec3::new(c_w.x, c_w.y, gz);
                    let signed_d = (c_w - ground_pt).dot(n_w);
                    let skin_r = surface_radius(target, n_w);
                    if signed_d <= skin_r + SURFACE_MARGIN {
                        let closest_w = c_w - n_w * signed_d;
                        let lc = to_local_contact(
                            target,
                            offset,
                            ContactSource::Terrain,
                            closest_w,
                            n_w,
                            Vec3::ZERO,
                            skin_r,
                            true,
                            0.0,
                            0.45,
                        );
                        push_candidate(target, skin_r - signed_d, lc);
                    }
                }
            }
        }

        // 2. Solid world objects (`LL_PCODE_VOLUME`, non-Phantom, unworn, non-HUD).
        let max_r = max_skin.into_iter().fold(0.0f32, f32::max) + SURFACE_MARGIN + 0.12;
        let box_min = probes.iter().map(|p| p.1).fold(Vec3::splat(f32::INFINITY), Vec3::min) - Vec3::splat(max_r);
        let box_max = probes.iter().map(|p| p.1).fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max) + Vec3::splat(max_r);

        let mut candidates = Vec::new();
        self.pick.box_candidates(box_min, box_max, &mut candidates);
        for idx in candidates {
            let Some((g, o)) = self.solid_physics_collider(world, idx) else {
                continue;
            };
            let Some((obj_pos, obj_rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let scale = world.visual_scale_at(idx, now);
            if !scale.is_finite() || scale.abs().min_element() < 1e-4 {
                continue;
            }
            if g.radius > 0.0 {
                let r_pad = g.radius * 1.08 + 0.25;
                let sphere_center = g.center;
                if sphere_center.clamp(box_min, box_max).distance_squared(sphere_center) > r_pad * r_pad
                    && obj_pos.clamp(box_min, box_max).distance_squared(obj_pos) > r_pad * r_pad
                {
                    continue;
                }
            }
            let obj_vel_at = |p_w: Vec3| -> Vec3 {
                let v = o.velocity + o.angular_velocity.cross(p_w - obj_pos);
                if v.is_finite() { v } else { Vec3::ZERO }
            };
            let half_w = scale.abs() * 0.5;
            let prof_curve = o.volume.profile.curve_type & 0x0f;
            let path_curve = o.volume.path.curve_type & 0xf0;
            let prim_shape_params = |n_out: Vec3| -> (f32, f32) {
                let n_obj = (obj_rot.inverse() * n_out).abs();
                let wx = (1.0 - n_obj.x * n_obj.x).max(0.0);
                let wy = (1.0 - n_obj.y * n_obj.y).max(0.0);
                let wz = (1.0 - n_obj.z * n_obj.z).max(0.0);
                let w_sum = (wx + wy + wz).max(1e-4);
                let trans_half = ((wx * half_w.x * half_w.x + wy * half_w.y * half_w.y + wz * half_w.z * half_w.z) / w_sum).sqrt();
                let curved = (prof_curve == 0x05 || (prof_curve == 0x00 && path_curve == 0x10 && n_obj.z < 0.70)) && trans_half <= 1.5;
                let shape_r = if curved { trans_half.clamp(0.015, 1.5) } else { 0.0 };
                (shape_r, trans_half.clamp(0.025, 0.45))
            };

            let held = self.foot_support.key(idx, o.full_id).filter(|k| self.geom_ready(k).is_some());
            let ready = held.or(g.geom).and_then(|k| self.geom_ready(&k).map(|geom| (k, geom)));

            // A pristine sphere has the same contact surface at every render LOD.
            // Its exact normal also reconstructs the same shader center for both breasts.
            let sphere = aurora_prim::VolumeParams {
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
            let exact_ellipsoid = o.volume == sphere && o.extra.sculpt.is_none();
            if let Some((key, geom)) = ready.filter(|_| !exact_ellipsoid) {
                let model = self.drawn_model(g, o, scale, Some(key), obj_pos, obj_rot);
                let determinant = model.determinant();
                if determinant.abs() <= 1e-10 {
                    continue;
                }
                let inv = model.inverse();

                for (target, c_w, offset) in probes {
                    let reach = max_skin[target] + SURFACE_MARGIN;
                    let c_loc = inv.transform_point3(c_w);
                    let half_loc = local_search_extents(inv, reach);
                    if (c_loc + half_loc).cmplt(geom.min).any() || (c_loc - half_loc).cmpgt(geom.max).any() {
                        continue;
                    }
                    let q_min = c_loc - half_loc;
                    let q_max = c_loc + half_loc;

                    let mut best: Option<(f32, Vec3, Vec3)> = None; // (dist_sq_w, closest_w, tri_normal_w)
                    for face in geom.pick_faces.iter().flatten() {
                        if (c_loc - face.bounds.center).abs().cmpgt(face.bounds.half + half_loc).any() {
                            continue;
                        }
                        // Evaluate closest point in true Euclidean world metres so non-uniformly
                        // scaled walls/floors/meshes (`(0.2, 20.0, 5.0)`) have zero metric skew!
                        let mut test_tri = |p0: Vec3, p1: Vec3, p2: Vec3| {
                            let w0 = model.transform_point3(p0);
                            let w1 = model.transform_point3(p1);
                            let w2 = model.transform_point3(p2);
                            let Some(n_w) = ((w1 - w0).cross(w2 - w0) * determinant.signum()).try_normalize() else {
                                return;
                            };
                            let cp_w = closest_point_on_triangle(c_w, w0, w1, w2);
                            let d2 = c_w.distance_squared(cp_w);
                            if d2 <= reach * reach && best.is_none_or(|b| d2 < b.0) {
                                best = Some((d2, cp_w, n_w));
                            }
                        };
                        if face.indices.len() / 3 >= pick_accel::MIN_TRIANGLES {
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
                        let delta = c_w - cp_w;
                        // Outside an edge, move away from the closest point. Inside a
                        // solid, its outward winding defines the direction of escape.
                        let n_out = if delta.dot(tri_n_w) > 0.0 {
                            delta.normalize_or(tri_n_w)
                        } else {
                            tri_n_w
                        };
                        let signed_d = delta.dot(n_out);
                        let eff_r = surface_radius(target, n_out);
                        if signed_d <= eff_r + SURFACE_MARGIN && signed_d > -0.18 {
                            let (shape_r, patch_ext) = prim_shape_params(n_out);
                            let lc = to_local_contact(
                                target,
                                offset,
                                ContactSource::Object(o.full_id),
                                cp_w,
                                n_out,
                                obj_vel_at(cp_w),
                                eff_r,
                                true,
                                shape_r,
                                patch_ext,
                            );
                            push_candidate(target, eff_r - signed_d, lc);
                        }
                    }
                }
            } else {
                // Analytical oriented-ellipsoid / oriented-box fallback while geometry is still streaming.
                let half = half_w;
                let is_round = prof_curve == 0x05;
                let inv_rot = obj_rot.inverse();
                for (target, c_w, offset) in probes {
                    let reach = max_skin[target] + SURFACE_MARGIN;
                    let local_p = inv_rot * (c_w - obj_pos);
                    if local_p.abs().cmpgt(half + Vec3::splat(reach)).any() {
                        continue;
                    }
                    let (point, normal) = primitive_surface(local_p, half, is_round);
                    let cp_w = obj_pos + obj_rot * point;
                    let n_out = (obj_rot * normal).normalize_or(Vec3::Z);
                    let signed_d = (c_w - cp_w).dot(n_out);
                    let eff_r = surface_radius(target, n_out);
                    if signed_d <= eff_r + SURFACE_MARGIN && signed_d > -0.18 {
                        let (shape_r, patch_ext) = prim_shape_params(n_out);
                        let lc = to_local_contact(
                            target,
                            offset,
                            ContactSource::Object(o.full_id),
                            cp_w,
                            n_out,
                            obj_vel_at(cp_w),
                            eff_r,
                            true,
                            shape_r,
                            patch_ext,
                        );
                        push_candidate(target, eff_r - signed_d, lc);
                    }
                }
            }
        }

        // 3. Nearby other avatars' posed head/face, torso, tapered arms, Bento fingers, and legs/feet capsules.
        for (other_id, col) in &self.avatar_colliders {
            if *other_id == owner
                || col.root.distance_squared(root.0) > AVATAR_REACH * AVATAR_REACH
                || now.saturating_duration_since(col.at).as_secs_f32() > CAPSULE_LIFETIME
            {
                continue;
            }
            let hand_near = |wrist_slot: usize| -> bool {
                let wc = col.capsules[wrist_slot];
                if !wc.active {
                    return true;
                }
                probes.iter().any(|(_, c_w, _)| c_w.distance_squared(wc.b) <= 0.30 * 0.30)
            };
            let hand_l_near = hand_near(6);
            let hand_r_near = hand_near(20);
            for (slot, cap) in col.capsules.iter().enumerate() {
                if !cap.active {
                    continue;
                }
                if (7..18).contains(&slot) && !hand_l_near {
                    continue;
                }
                if (21..32).contains(&slot) && !hand_r_near {
                    continue;
                }
                let ab = cap.b - cap.a;
                let len_sq = ab.length_squared();
                for (target, c_w, offset) in probes {
                    let t = if len_sq > 1e-8 {
                        ((c_w - cap.a).dot(ab) / len_sq).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let closest_w = cap.a + ab * t;
                    let diff = c_w - closest_w;
                    let d2 = diff.length_squared();
                    if d2 > 0.28 * 0.28 {
                        continue;
                    }
                    let dist = d2.sqrt();
                    let dir_to_col_local = if dist > 1e-5 {
                        parents[target].1.inverse() * ((-diff) / dist)
                    } else {
                        Vec3::X
                    };
                    let r_tissue = directional_skin_radius(target, dir_to_col_local, world_radii, radii);
                    let r_sum = r_tissue + cap.radius;
                    let margin = (0.65 * cap.radius + 0.010).clamp(0.014, 0.036);
                    let reach = r_sum + margin;
                    if dist <= reach {
                        let n_w = if dist > 1e-5 {
                            diff / dist
                        } else {
                            (c_w - col.root).normalize_or(Vec3::Z)
                        };
                        let vel_w = cap.vel_a.lerp(cap.vel_b, t);
                        let mut lc = to_local_contact(
                            target,
                            offset,
                            ContactSource::Limb(*other_id, slot as u8),
                            closest_w,
                            n_w,
                            vel_w,
                            r_sum,
                            false,
                            cap.radius,
                            0.0,
                        );
                        let (pos, rot) = parents[target];
                        lc.segment = Some([cap.a, cap.b].map(|p| rot.inverse() * (p - pos)));
                        push_candidate(target, r_sum - dist, lc);
                    }
                }
            }
        }

        for target in 0..4 {
            let mut list: Vec<RankedContact> = ranked[target].into_iter().flatten().collect();
            list.sort_by(|a, b| b.score.total_cmp(&a.score));
            for (slot, item) in out[target].iter_mut().zip(list) {
                *slot = item.contact;
            }
        }
        out
    }

    /// Gather solid world objects, terrain, self limbs/10 Bento fingers, and nearby
    /// peer-avatar capsules for an avatar's (or worn animesh's) active ear & tail chains.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gather_appendage_contacts(
        &self,
        world: &World,
        owner: Uuid,
        wearer_id: Uuid,
        root: (Vec3, Quat),
        erig: &EnhancedRig,
        palette: &[[[f32; 4]; 4]],
        geom: &AppendageGeometry,
        sim_probes: AppendageSimProbes,
        now: Instant,
    ) -> AppendageContacts {
        let mut out = AppendageContacts::default();
        let Some(arig) = erig.appendages else {
            return out;
        };
        if !geom.has_any() {
            return out;
        }
        let skel_to_world = self.avatar_skeleton_to_world(world, owner, root);
        let pelvis_z = palette
            .get(arig.pelvis)
            .map(|m| skel_to_world.transform_point3(Vec3::new(m[3][0], m[3][1], m[3][2])).z)
            .filter(|z| z.is_finite())
            .unwrap_or(root.0.z);

        let mut ear_probes: Vec<Vec3> = Vec::with_capacity(8);
        let mut tail_probes: Vec<Vec3> = Vec::with_capacity(14);
        let push_chain_probes = |joints: &[usize], active: usize, vecs: &[Vec3], sim: &[Option<Vec3>], dst: &mut Vec<Vec3>| {
            for i in 0..active.min(joints.len()) {
                if let Some(m_raw) = palette.get(joints[i]) {
                    let m = Mat4::from_cols_array_2d(m_raw);
                    let tip_s = m.transform_point3(vecs[i]);
                    let tip_w = skel_to_world.transform_point3(tip_s);
                    if tip_w.is_finite() {
                        dst.push(tip_w);
                        if let Some(sp) = sim.get(i).copied().flatten()
                            && sp.is_finite()
                            && sp.distance_squared(tip_w) > 0.03 * 0.03
                            && sp.distance_squared(tip_w) < 1.2 * 1.2
                        {
                            dst.push(sp);
                        }
                    }
                }
            }
        };

        if let Some(js) = arig.ear_l
            && geom.ear_l.active_links > 0
            && super::appendage_physics::ear_length_activation(geom.ear_l.total_length) > 1e-3
        {
            push_chain_probes(
                &js,
                geom.ear_l.active_links,
                &geom.ear_l.link_vecs,
                &sim_probes.ear_l,
                &mut ear_probes,
            );
        }
        if let Some(js) = arig.ear_r
            && geom.ear_r.active_links > 0
            && super::appendage_physics::ear_length_activation(geom.ear_r.total_length) > 1e-3
        {
            push_chain_probes(
                &js,
                geom.ear_r.active_links,
                &geom.ear_r.link_vecs,
                &sim_probes.ear_r,
                &mut ear_probes,
            );
        }
        if let Some(js) = arig.tail
            && geom.tail.active_links > 0
            && geom.tail.total_length >= 0.04
        {
            push_chain_probes(
                &js,
                geom.tail.active_links,
                &geom.tail.link_vecs,
                &sim_probes.tail,
                &mut tail_probes,
            );
        }
        if ear_probes.is_empty() && tail_probes.is_empty() {
            return out;
        }

        const EAR_SEARCH_R: f32 = 0.22;
        const TAIL_SEARCH_R: f32 = 0.26;

        let bounds_of = |pts: &[Vec3], pad: f32| -> Option<(Vec3, Vec3)> {
            if pts.is_empty() {
                return None;
            }
            let mn = pts.iter().copied().fold(Vec3::splat(f32::INFINITY), Vec3::min) - Vec3::splat(pad);
            let mx = pts.iter().copied().fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max) + Vec3::splat(pad);
            (mn.is_finite() && mx.is_finite()).then_some((mn, mx))
        };
        let ear_box = bounds_of(&ear_probes, EAR_SEARCH_R);
        let tail_box = bounds_of(&tail_probes, TAIL_SEARCH_R);

        #[derive(Clone, Copy)]
        struct RankedSurface {
            score: f32,
            surface: AppendageSurface,
        }
        let mut ear_surfs: [Option<RankedSurface>; MAX_APPENDAGE_SURFACES] = [None; MAX_APPENDAGE_SURFACES];
        let mut tail_surfs: [Option<RankedSurface>; MAX_APPENDAGE_SURFACES] = [None; MAX_APPENDAGE_SURFACES];

        let push_surface = |slots: &mut [Option<RankedSurface>; MAX_APPENDAGE_SURFACES], score: f32, surf: AppendageSurface| {
            // Merge near-coplanar contacts so one floor/wall uses a single slot while a chair
            // seat + backrest keep two distinct slots.
            for slot in slots.iter_mut().flatten() {
                if slot.surface.normal.dot(surf.normal) > 0.90
                    && (slot.surface.shape_radius > 0.0) == (surf.shape_radius > 0.0)
                    && slot.surface.point.distance_squared(surf.point) < 0.16 * 0.16
                {
                    if score > slot.score {
                        *slot = RankedSurface { score, surface: surf };
                    }
                    return;
                }
            }
            if let Some(empty) = slots.iter_mut().find(|s| s.is_none()) {
                *empty = Some(RankedSurface { score, surface: surf });
                return;
            }
            if let Some(worst) = slots.iter_mut().min_by(|a, b| a.unwrap().score.total_cmp(&b.unwrap().score))
                && score > worst.unwrap().score
            {
                *worst = Some(RankedSurface { score, surface: surf });
            }
        };

        // 1. Terrain heightfield contacts for ears (lying down) and tail (standing/sitting/lying).
        for (probes, slots, reach) in [
            (&ear_probes, &mut ear_surfs, EAR_SEARCH_R),
            (&tail_probes, &mut tail_surfs, TAIL_SEARCH_R),
        ] {
            for &p_w in probes {
                if let Some(gz) = world.ground_height(p_w).filter(|z| z.is_finite()) {
                    let dz = p_w.z - gz;
                    if dz <= reach && dz >= -0.25 {
                        let n_w = sample_terrain_normal(world, p_w, gz);
                        let ground_pt = Vec3::new(p_w.x, p_w.y, gz);
                        let signed_d = (p_w - ground_pt).dot(n_w);
                        if signed_d <= reach {
                            let closest_w = p_w - n_w * signed_d;
                            push_surface(
                                slots,
                                reach - signed_d,
                                AppendageSurface {
                                    point: closest_w,
                                    normal: n_w,
                                    velocity: Vec3::ZERO,
                                    shape_radius: 0.0,
                                    patch_extent: f32::INFINITY,
                                    active: true,
                                },
                            );
                        }
                    }
                }
            }
        }

        // 2. Solid world objects (exact same non-Phantom, unworn, non-HUD volume colliders as breasts/belly/butt).
        // Worn animesh has its own skeleton. Use the wearer's sit state for both.
        // Keep the original tail probes and bounds for terrain and avatar contacts.
        out.skip_tail_objects = tail_box.is_some()
            && !self.body_physics.tail_objects_while_sitting
            && if wearer_id == world.agent_id {
                world.agent.is_sitting()
            } else {
                world
                    .objects
                    .index_of_uuid(&wearer_id)
                    .and_then(|idx| world.objects.get(idx))
                    .is_some_and(|avatar| crate::world::radar::remote_avatar_sitting(world, avatar))
            };
        let tail_object_box = tail_box.filter(|_| !out.skip_tail_objects);
        let mut candidates = Vec::new();
        match (ear_box, tail_object_box) {
            (Some((a0, a1)), Some((b0, b1))) => self.pick.box_candidates(a0.min(b0), a1.max(b1), &mut candidates),
            (Some((lo, hi)), None) | (None, Some((lo, hi))) => self.pick.box_candidates(lo, hi, &mut candidates),
            (None, None) => {}
        }
        for idx in candidates {
            let Some((g, o)) = self.solid_physics_collider(world, idx) else {
                continue;
            };
            let Some((obj_pos, obj_rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let scale = world.visual_scale_at(idx, now);
            if !scale.is_finite() || scale.abs().min_element() < 1e-4 {
                continue;
            }
            let obj_near = |b: (Vec3, Vec3)| -> bool {
                if g.radius <= 0.0 {
                    return true;
                }
                let r_pad = g.radius * 1.08 + 0.28;
                g.center.clamp(b.0, b.1).distance_squared(g.center) <= r_pad * r_pad
                    || obj_pos.clamp(b.0, b.1).distance_squared(obj_pos) <= r_pad * r_pad
            };
            let hit_ear = ear_box.is_some_and(obj_near);
            let hit_tail = tail_object_box.is_some_and(obj_near);
            if !hit_ear && !hit_tail {
                continue;
            }

            let obj_vel_at = |p_w: Vec3| -> Vec3 {
                let v = o.velocity + o.angular_velocity.cross(p_w - obj_pos);
                if v.is_finite() {
                    v.clamp_length_max(MAX_IMPACT_VEL)
                } else {
                    Vec3::ZERO
                }
            };
            let half_w = scale.abs() * 0.5;
            let prof_curve = o.volume.profile.curve_type & 0x0f;
            let path_curve = o.volume.path.curve_type & 0xf0;
            let prim_shape_params = |n_out: Vec3| -> (f32, f32) {
                let n_obj = (obj_rot.inverse() * n_out).abs();
                let wx = (1.0 - n_obj.x * n_obj.x).max(0.0);
                let wy = (1.0 - n_obj.y * n_obj.y).max(0.0);
                let wz = (1.0 - n_obj.z * n_obj.z).max(0.0);
                let w_sum = (wx + wy + wz).max(1e-4);
                let trans_half = ((wx * half_w.x * half_w.x + wy * half_w.y * half_w.y + wz * half_w.z * half_w.z) / w_sum).sqrt();
                let curved = (prof_curve == 0x05 || (prof_curve == 0x00 && path_curve == 0x10 && n_obj.z < 0.70)) && trans_half <= 1.5;
                let shape_r = if curved { trans_half.clamp(0.015, 1.5) } else { 0.0 };
                (shape_r, trans_half.clamp(0.04, 1.8))
            };

            let held = self.foot_support.key(idx, o.full_id).filter(|k| self.geom_ready(k).is_some());
            let ready = held.or(g.geom).and_then(|k| self.geom_ready(&k).map(|geom| (k, geom)));
            let sphere = aurora_prim::VolumeParams {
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
            let exact_ellipsoid = o.volume == sphere && o.extra.sculpt.is_none();

            if let Some((key, geom_obj)) = ready.filter(|_| !exact_ellipsoid) {
                let model = self.drawn_model(g, o, scale, Some(key), obj_pos, obj_rot);
                let determinant = model.determinant();
                if determinant.abs() <= 1e-10 {
                    continue;
                }
                let inv = model.inverse();

                for (active_set, is_tail, probes, slots, reach) in [
                    (hit_ear, false, &ear_probes, &mut ear_surfs, EAR_SEARCH_R),
                    (hit_tail, true, &tail_probes, &mut tail_surfs, TAIL_SEARCH_R),
                ] {
                    if !active_set {
                        continue;
                    }
                    let half_loc = local_search_extents(inv, reach);
                    for &c_w in probes {
                        let c_loc = inv.transform_point3(c_w);
                        if (c_loc + half_loc).cmplt(geom_obj.min).any() || (c_loc - half_loc).cmpgt(geom_obj.max).any() {
                            continue;
                        }
                        let q_min = c_loc - half_loc;
                        let q_max = c_loc + half_loc;
                        let skip_seat_underside = is_tail && c_w.z < pelvis_z + 0.12 && obj_pos.z <= pelvis_z + 0.25;
                        let mut best: Option<(f32, Vec3, Vec3)> = None;
                        for face in geom_obj.pick_faces.iter().flatten() {
                            if (c_loc - face.bounds.center).abs().cmpgt(face.bounds.half + half_loc).any() {
                                continue;
                            }
                            let mut test_tri = |p0: Vec3, p1: Vec3, p2: Vec3| {
                                let w0 = model.transform_point3(p0);
                                let w1 = model.transform_point3(p1);
                                let w2 = model.transform_point3(p2);
                                let Some(n_w) = ((w1 - w0).cross(w2 - w0) * determinant.signum()).try_normalize() else {
                                    return;
                                };
                                // Prevent sitting tails from grabbing the downward-facing underside
                                // of a thin chair seat, couch cushion, or floor slab!
                                if skip_seat_underside && n_w.z < -0.45 {
                                    return;
                                }
                                let cp_w = closest_point_on_triangle(c_w, w0, w1, w2);
                                let d2 = c_w.distance_squared(cp_w);
                                if d2 <= reach * reach && best.is_none_or(|b| d2 < b.0) {
                                    best = Some((d2, cp_w, n_w));
                                }
                            };
                            if face.indices.len() / 3 >= pick_accel::MIN_TRIANGLES {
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
                            let delta = c_w - cp_w;
                            let n_out = if delta.dot(tri_n_w) > 0.0 {
                                delta.normalize_or(tri_n_w)
                            } else {
                                tri_n_w
                            };
                            if skip_seat_underside && n_out.z < -0.45 {
                                continue;
                            }
                            let signed_d = delta.dot(n_out);
                            if signed_d <= reach && signed_d > -0.24 {
                                let (shape_r, patch_ext) = prim_shape_params(n_out);
                                push_surface(
                                    slots,
                                    reach - signed_d,
                                    AppendageSurface {
                                        point: cp_w,
                                        normal: n_out,
                                        velocity: obj_vel_at(cp_w),
                                        shape_radius: shape_r,
                                        patch_extent: patch_ext,
                                        active: true,
                                    },
                                );
                            }
                        }
                    }
                }
            } else {
                let half = half_w;
                let is_round = prof_curve == 0x05;
                let inv_rot = obj_rot.inverse();
                for (active_set, is_tail, probes, slots, reach) in [
                    (hit_ear, false, &ear_probes, &mut ear_surfs, EAR_SEARCH_R),
                    (hit_tail, true, &tail_probes, &mut tail_surfs, TAIL_SEARCH_R),
                ] {
                    if !active_set {
                        continue;
                    }
                    for &c_w in probes {
                        let local_p = inv_rot * (c_w - obj_pos);
                        if local_p.abs().cmpgt(half + Vec3::splat(reach)).any() {
                            continue;
                        }
                        let (point, normal) = primitive_surface(local_p, half, is_round);
                        let cp_w = obj_pos + obj_rot * point;
                        let n_out = (obj_rot * normal).normalize_or(Vec3::Z);
                        // Reject downward underside of a seat/floor slab beneath a sitting tail.
                        if is_tail && c_w.z < pelvis_z + 0.12 && obj_pos.z <= pelvis_z + 0.25 && n_out.z < -0.45 {
                            continue;
                        }
                        let signed_d = (c_w - cp_w).dot(n_out);
                        if signed_d <= reach && signed_d > -0.24 {
                            let (shape_r, patch_ext) = prim_shape_params(n_out);
                            push_surface(
                                slots,
                                reach - signed_d,
                                AppendageSurface {
                                    point: cp_w,
                                    normal: n_out,
                                    velocity: obj_vel_at(cp_w),
                                    shape_radius: shape_r,
                                    patch_extent: patch_ext,
                                    active: true,
                                },
                            );
                        }
                    }
                }
            }
        }

        let finalize_surfaces = |src: [Option<RankedSurface>; MAX_APPENDAGE_SURFACES],
                                 dst: &mut [AppendageSurface; MAX_APPENDAGE_SURFACES]| {
            let mut list: Vec<RankedSurface> = src.into_iter().flatten().collect();
            list.sort_by(|a, b| b.score.total_cmp(&a.score));
            for (slot, item) in dst.iter_mut().zip(list) {
                *slot = item.surface;
            }
        };
        finalize_surfaces(ear_surfs, &mut out.ear_surfaces);
        finalize_surfaces(tail_surfs, &mut out.tail_surfaces);

        // 3. Self & nearby peer avatars' 38 anatomical capsules (head, face, torso, tapered arms,
        //    hands, all 10 Bento fingers, thighs, shins, and feet) with exact velocities!
        let mut ear_cap_n = 0usize;
        let mut tail_cap_n = 0usize;
        let push_caps_from = |caps: &[WorldCapsule; CAPSULE_SLOTS],
                              is_wearer: bool,
                              ear_cap_n: &mut usize,
                              tail_cap_n: &mut usize,
                              out: &mut AppendageContacts| {
            let overlaps = |cap: &WorldCapsule, b: (Vec3, Vec3)| -> bool {
                let cmin = cap.a.min(cap.b) - Vec3::splat(cap.radius);
                let cmax = cap.a.max(cap.b) + Vec3::splat(cap.radius);
                !cmax.cmplt(b.0).any() && !cmin.cmpgt(b.1).any()
            };
            for (slot, cap) in caps.iter().enumerate() {
                if !cap.active {
                    continue;
                }
                if let Some(eb) = ear_box
                    && *ear_cap_n < MAX_APPENDAGE_CAPSULES
                    && overlaps(cap, eb)
                {
                    // Own skull/torso/legs get rest-aware clearance so ears never jitter against
                    // their own head/neck/shoulders, while own arms/hands/10 Bento fingers & other
                    // avatars push ears at full strength.
                    let flags = if is_wearer && slot <= 2 {
                        CAP_FLAG_SELF_HEAD | CAP_FLAG_SELF_BODY
                    } else if is_wearer && (slot == 3 || slot >= 32) {
                        CAP_FLAG_SELF_BODY
                    } else {
                        0
                    };
                    out.ear_capsules[*ear_cap_n] = AppendageCapsule {
                        a: cap.a,
                        b: cap.b,
                        vel_a: cap.vel_a,
                        vel_b: cap.vel_b,
                        radius: cap.radius,
                        flags,
                        active: true,
                    };
                    *ear_cap_n += 1;
                }
                if let Some(tb) = tail_box
                    && *tail_cap_n < MAX_APPENDAGE_CAPSULES
                    && overlaps(cap, tb)
                {
                    // Own torso/pelvis/thighs/legs get rest-aware clearance so tails never chatter
                    // against the avatar's own butt/legs, while own arms/hands/10 Bento fingers &
                    // other avatars push the tail at full strength.
                    let flags = if is_wearer && slot == 3 {
                        CAP_FLAG_SKIP_LINK0 | CAP_FLAG_SELF_BODY
                    } else if is_wearer && (slot <= 2 || slot >= 32) {
                        CAP_FLAG_SELF_BODY
                    } else {
                        0
                    };
                    out.tail_capsules[*tail_cap_n] = AppendageCapsule {
                        a: cap.a,
                        b: cap.b,
                        vel_a: cap.vel_a,
                        vel_b: cap.vel_b,
                        radius: cap.radius,
                        flags,
                        active: true,
                    };
                    *tail_cap_n += 1;
                }
            }
        };

        // Self avatar capsules (computed directly from the live evaluated palette!).
        if owner == wearer_id {
            let self_caps = extract_world_capsules(erig, palette, skel_to_world, self.avatar_colliders.get(&owner), now);
            push_caps_from(&self_caps, true, &mut ear_cap_n, &mut tail_cap_n, &mut out);
        }

        // Nearby peer avatars (and for worn animesh, the wearer's own cached 38-capsule body!).
        for (other_id, col) in &self.avatar_colliders {
            if *other_id == owner
                || col.root.distance_squared(root.0) > AVATAR_REACH * AVATAR_REACH
                || now.saturating_duration_since(col.at).as_secs_f32() > CAPSULE_LIFETIME
            {
                continue;
            }
            let is_wearer = *other_id == wearer_id;
            push_caps_from(&col.capsules, is_wearer, &mut ear_cap_n, &mut tail_cap_n, &mut out);
        }

        out
    }

    /// Gather solid world objects, terrain, self-body/arm/hand/10-Bento-finger capsules, and
    /// nearby peer-avatar capsules for an avatar's GPU weight-transfer multi-strand hair physics.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gather_hair_contacts(
        &self,
        world: &World,
        owner: Uuid,
        wearer_id: Uuid,
        root: (Vec3, Quat),
        erig: &EnhancedRig,
        rig: &Rig,
        base: &SkeletonBase,
        palette: &[[[f32; 4]; 4]],
        geom: &HairGeometry,
        sim_probes: HairSimProbes,
        now: Instant,
    ) -> HairContacts {
        let mut out = HairContacts::default();
        if !geom.has_any() {
            return out;
        }
        let Some(hrig) = erig.hair.as_ref() else {
            return out;
        };
        let skel_to_world = self.avatar_skeleton_to_world(world, owner, root);
        let Some(hm) = palette.get(hrig.head).map(Mat4::from_cols_array_2d) else {
            return out;
        };
        let head_w_m = skel_to_world * hm;
        let head_center_w = head_w_m.transform_point3(geom.skull_center_h);
        if !head_center_w.is_finite() {
            return out;
        }

        const HAIR_SEARCH_R: f32 = 0.28;
        const PROBE_MERGE_SQ: f32 = 0.09 * 0.09;
        let mut probes: Vec<Vec3> = Vec::with_capacity(HAIR_STRANDS * 2 + 2);
        let mut push_probe = |p: Vec3| {
            if p.is_finite() && !probes.iter().any(|q| q.distance_squared(p) < PROBE_MERGE_SQ) {
                probes.push(p);
            }
        };
        push_probe(head_center_w);
        for s in 0..HAIR_STRANDS {
            let sg = &geom.strands[s];
            if !sg.active {
                continue;
            }
            push_probe(head_w_m.transform_point3(sg.root_h + sg.hang_h * (sg.total_length * 0.50)));
            push_probe(head_w_m.transform_point3(sg.root_h + sg.hang_h * sg.total_length));
            for &sim_p in sim_probes.tips[s].iter().flatten() {
                push_probe(sim_p);
            }
            for &p in sim_probes.contact_tips[s].iter().flatten().flatten() {
                push_probe(p);
            }
        }
        let mut hmin = Vec3::splat(f32::INFINITY);
        let mut hmax = Vec3::splat(f32::NEG_INFINITY);
        for &p in &probes {
            hmin = hmin.min(p);
            hmax = hmax.max(p);
        }
        let hair_box = (hmin - Vec3::splat(HAIR_SEARCH_R), hmax + Vec3::splat(HAIR_SEARCH_R));

        #[derive(Clone, Copy)]
        struct RankedSurface {
            score: f32,
            surface: AppendageSurface,
        }
        let mut surfs: [Option<RankedSurface>; MAX_HAIR_SURFACES] = [None; MAX_HAIR_SURFACES];
        let push_surface = |slots: &mut [Option<RankedSurface>; MAX_HAIR_SURFACES], score: f32, surf: AppendageSurface| {
            let mut same = None;
            let mut worst = (0usize, f32::INFINITY);
            for (i, slot) in slots.iter().enumerate() {
                match slot {
                    Some(existing) => {
                        if existing.surface.point.distance_squared(surf.point) < 0.05 * 0.05
                            && existing.surface.normal.dot(surf.normal) > 0.85
                        {
                            same = Some(i);
                            break;
                        }
                        if existing.score < worst.1 {
                            worst = (i, existing.score);
                        }
                    }
                    None => {
                        worst = (i, f32::NEG_INFINITY);
                    }
                }
            }
            if let Some(i) = same {
                if slots[i].is_none_or(|e| score > e.score) {
                    slots[i] = Some(RankedSurface { score, surface: surf });
                }
            } else if score > worst.1 {
                slots[worst.0] = Some(RankedSurface { score, surface: surf });
            }
        };

        // 1. Terrain heightfield (for sitting, lying down, or very long floor-length hair).
        for &c_w in &probes {
            if let Some(gz) = world.ground_height(c_w).filter(|z| z.is_finite()) {
                let dz = c_w.z - gz;
                if (-0.25..=HAIR_SEARCH_R).contains(&dz) {
                    let normal = sample_terrain_normal(world, c_w, gz);
                    let ground_pt = Vec3::new(c_w.x, c_w.y, gz);
                    let signed_d = (c_w - ground_pt).dot(normal);
                    if signed_d <= HAIR_SEARCH_R {
                        push_surface(
                            &mut surfs,
                            HAIR_SEARCH_R - signed_d,
                            AppendageSurface {
                                point: c_w - normal * signed_d,
                                normal,
                                velocity: Vec3::ZERO,
                                shape_radius: 0.0,
                                patch_extent: f32::INFINITY,
                                active: true,
                            },
                        );
                    }
                }
            }
        }

        // 2. Solid world objects (chairs, couches, pillows, walls, furniture, prims, meshes).
        // Skip invisible touch/menu helper prims and hidden multi-state furniture faces so SL
        // pose/menu beds never whack hair with unseen clicker volumes or hidden blanket meshes.
        const MAX_HAIR_COL_VEL: f32 = 2.2;
        let hair_face_solid = |g: &ObjGpu, o: &Object, fi: usize| -> bool {
            let tf = o.visual_texture_face(fi);
            if super::te_invisible(o, fi)
                || ((tf.texture == aurora_prim::te::TRANSPARENT_TEXTURE
                    || tf.texture == aurora_prim::te::WATER_EXCLUSION_TEXTURE
                    || tf.color[3] < 0.15)
                    && o.visual_material(fi).is_none())
            {
                return false;
            }
            if g.built_faces > 0 {
                return g
                    .faces
                    .iter()
                    .any(|f| usize::from(f.te_index) == fi && f.pass != Pass::Hidden && !f.fully_transparent());
            }
            true
        };

        let mut candidates = Vec::new();
        self.pick.box_candidates(hair_box.0, hair_box.1, &mut candidates);
        for idx in candidates {
            let Some((g, o)) = self.solid_physics_collider(world, idx) else {
                continue;
            };
            if g.rlva_hidden || g.parcel_hidden || (g.built_faces > 0 && g.faces.is_empty()) {
                continue;
            }
            let Some((obj_pos, obj_rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let scale = world.visual_scale_at(idx, now);
            if !scale.is_finite() || scale.abs().min_element() < 1e-4 {
                continue;
            }
            let half_w = (scale.abs() * 0.5).max(Vec3::splat(0.005));
            let r_bound = half_w.length().max(g.radius) + HAIR_SEARCH_R;
            let oc = obj_pos;
            if (oc + Vec3::splat(r_bound)).cmplt(hair_box.0).any() || (oc - Vec3::splat(r_bound)).cmpgt(hair_box.1).any() {
                continue;
            }
            let obj_vel = if o.velocity.is_finite() {
                o.velocity.clamp_length_max(MAX_HAIR_COL_VEL)
            } else {
                Vec3::ZERO
            };
            let obj_omega = if o.angular_velocity.is_finite() {
                o.angular_velocity.clamp_length_max(6.0)
            } else {
                Vec3::ZERO
            };
            let obj_vel_at = |pt: Vec3| -> Vec3 { (obj_vel + obj_omega.cross(pt - obj_pos)).clamp_length_max(MAX_HAIR_COL_VEL) };
            let prof_curve = o.volume.profile.curve_type & 0x0F;
            let path_curve = o.volume.path.curve_type & 0xF0;
            let prim_shape_params = |n_w: Vec3| -> (f32, f32) {
                let n_loc = (obj_rot.inverse() * n_w).abs();
                if prof_curve == 0x05 && path_curve == 0x20 {
                    let r = ((half_w.x * n_loc.x + half_w.y * n_loc.y + half_w.z * n_loc.z) / (n_loc.x + n_loc.y + n_loc.z).max(1e-4))
                        .clamp(0.02, 2.0);
                    (r, (r * 2.0).min(0.40))
                } else {
                    let tang_ext = (half_w.x * (1.0 - n_loc.x))
                        .max(half_w.y * (1.0 - n_loc.y))
                        .max(half_w.z * (1.0 - n_loc.z));
                    (0.0, tang_ext.clamp(0.06, 0.35))
                }
            };

            let ready = g.geom.and_then(|k| self.geom_ready(&k).map(|geom_obj| (k, geom_obj)));
            let sphere = aurora_prim::VolumeParams {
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
            let exact_ellipsoid = o.volume == sphere && o.extra.sculpt.is_none();

            if let Some((key, geom_obj)) = ready.filter(|_| !exact_ellipsoid) {
                let model = self.drawn_model(g, o, scale, Some(key), obj_pos, obj_rot);
                let determinant = model.determinant();
                if determinant.abs() <= 1e-10 {
                    continue;
                }
                let inv = model.inverse();
                let half_loc = local_search_extents(inv, HAIR_SEARCH_R);
                for &c_w in &probes {
                    let c_loc = inv.transform_point3(c_w);
                    if (c_loc + half_loc).cmplt(geom_obj.min).any() || (c_loc - half_loc).cmpgt(geom_obj.max).any() {
                        continue;
                    }
                    let q_min = c_loc - half_loc;
                    let q_max = c_loc + half_loc;
                    let mut best: Option<(f32, Vec3, Vec3)> = None;
                    for (fi, face_opt) in geom_obj.pick_faces.iter().enumerate() {
                        let Some(face) = face_opt.as_ref() else {
                            continue;
                        };
                        if !hair_face_solid(g, o, fi) {
                            continue;
                        }
                        if (c_loc - face.bounds.center).abs().cmpgt(face.bounds.half + half_loc).any() {
                            continue;
                        }
                        let mut test_tri = |p0: Vec3, p1: Vec3, p2: Vec3| {
                            let w0 = model.transform_point3(p0);
                            let w1 = model.transform_point3(p1);
                            let w2 = model.transform_point3(p2);
                            let Some(n_w) = ((w1 - w0).cross(w2 - w0) * determinant.signum()).try_normalize() else {
                                return;
                            };
                            let cp_w = closest_point_on_triangle(c_w, w0, w1, w2);
                            // Reject back-facing underside/hollow-interior triangles beyond thin skin catch
                            // so thin pillows or hollow headboards never grab hair from behind and launch it.
                            let front_d = (c_w - cp_w).dot(n_w);
                            if front_d < -0.035 {
                                return;
                            }
                            let d2 = c_w.distance_squared(cp_w);
                            if d2 <= HAIR_SEARCH_R * HAIR_SEARCH_R && best.is_none_or(|b| d2 < b.0) {
                                best = Some((d2, cp_w, n_w));
                            }
                        };
                        if face.indices.len() / 3 >= pick_accel::MIN_TRIANGLES {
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
                        let delta = c_w - cp_w;
                        let d_len = delta.length();
                        let n_out = if delta.dot(tri_n_w) > 0.0 && d_len > 0.008 {
                            delta / d_len
                        } else {
                            tri_n_w
                        };
                        let signed_d = delta.dot(n_out);
                        if signed_d <= HAIR_SEARCH_R && signed_d > -0.045 {
                            // Use a tight local 11 cm contact patch for mesh triangles rather than the
                            // whole furniture AABB so steep pillow wrinkles never project 2.4 m walls!
                            push_surface(
                                &mut surfs,
                                HAIR_SEARCH_R - signed_d,
                                AppendageSurface {
                                    point: cp_w,
                                    normal: n_out,
                                    velocity: obj_vel_at(cp_w),
                                    shape_radius: 0.0,
                                    patch_extent: 0.11,
                                    active: true,
                                },
                            );
                        }
                    }
                }
            } else {
                // Never treat a still-streaming hollow mesh room/bed-frame as a solid OBB brick,
                // and skip invisible touch/pose-helper volume prims.
                if o.visual_volume().is_mesh() || !(0..aurora_prim::te::MAX_TES.min(9)).any(|fi| hair_face_solid(g, o, fi)) {
                    continue;
                }
                let half = half_w;
                let is_round = prof_curve == 0x05;
                let inv_rot = obj_rot.inverse();
                for &c_w in &probes {
                    let local_p = inv_rot * (c_w - obj_pos);
                    if local_p.abs().cmpgt(half + Vec3::splat(HAIR_SEARCH_R)).any() {
                        continue;
                    }
                    let (point, normal) = primitive_surface(local_p, half, is_round);
                    let cp_w = obj_pos + obj_rot * point;
                    let n_out = (obj_rot * normal).normalize_or(Vec3::Z);
                    let signed_d = (c_w - cp_w).dot(n_out);
                    if signed_d <= HAIR_SEARCH_R && signed_d > -0.045 {
                        let (shape_r, patch_ext) = prim_shape_params(n_out);
                        push_surface(
                            &mut surfs,
                            HAIR_SEARCH_R - signed_d,
                            AppendageSurface {
                                point: cp_w,
                                normal: n_out,
                                velocity: obj_vel_at(cp_w),
                                shape_radius: shape_r,
                                patch_extent: patch_ext,
                                active: true,
                            },
                        );
                    }
                }
            }
        }

        let mut list: Vec<RankedSurface> = surfs.into_iter().flatten().collect();
        list.sort_by(|a, b| b.score.total_cmp(&a.score));
        for (slot, item) in out.surfaces.iter_mut().zip(list) {
            *slot = item.surface;
        }

        // 3. Self & nearby peer avatars' 38 anatomical capsules (head, neck, torso, arms,
        //    hands, and all 10 Bento fingers!).
        let mut cap_n = 0usize;
        let push_caps = |caps: &[WorldCapsule; CAPSULE_SLOTS], is_wearer: bool, cap_n: &mut usize, out: &mut HairContacts| {
            for (slot, cap) in caps.iter().enumerate() {
                if !cap.active || *cap_n >= MAX_HAIR_CAPSULES {
                    continue;
                }
                let cmin = cap.a.min(cap.b) - Vec3::splat(cap.radius);
                let cmax = cap.a.max(cap.b) + Vec3::splat(cap.radius);
                if cmax.cmplt(hair_box.0).any() || cmin.cmpgt(hair_box.1).any() {
                    continue;
                }
                // Own cranium/face keep rest-aware clearance so resting scalp/bangs never puff,
                // while torso, shoulders, arms, hands, all 10 Bento fingers, legs, and other
                // avatars block and wrap the hair strands at 100% solid strength!
                let flags = if is_wearer && slot == 0 {
                    CAP_FLAG_SELF_HEAD | CAP_FLAG_SELF_BODY
                } else if is_wearer && slot <= 2 {
                    CAP_FLAG_SELF_BODY
                } else {
                    0
                };
                out.capsules[*cap_n] = AppendageCapsule {
                    a: cap.a,
                    b: cap.b,
                    vel_a: cap.vel_a.clamp_length_max(MAX_HAIR_COL_VEL),
                    vel_b: cap.vel_b.clamp_length_max(MAX_HAIR_COL_VEL),
                    radius: cap.radius,
                    flags,
                    active: true,
                };
                *cap_n += 1;
            }
        };

        if owner == wearer_id {
            let mut self_caps = extract_world_capsules(erig, palette, skel_to_world, self.avatar_colliders.get(&owner), now);
            let (skel_scale, _, _) = skel_to_world.to_scale_rotation_translation();
            let rad_scale = ((skel_scale.x.abs() + skel_scale.y.abs() + skel_scale.z.abs()) / 3.0).clamp(0.4, 2.5);
            out.body_spine = geom
                .body_map
                .as_deref()
                .and_then(|map| super::hair_chest::LiveSpine::from_palette(hrig, map, palette));
            if out.body_spine.is_some() {
                // Exact mesh-fitted BodySurfaceMap replaces the oversized 10.5 cm torso core cylinder.
                self_caps[3].active = false;
            }
            for (side, base_slot) in [(0usize, 4usize), (1usize, 18usize)] {
                if let Some((ra, rb)) = geom.limb_fit.upper_arm[side]
                    && self_caps[base_slot].active
                {
                    self_caps[base_slot].radius = 0.5 * (ra + rb) * rad_scale;
                }
                if let Some((ra, rb)) = geom.limb_fit.forearm[side] {
                    if self_caps[base_slot + 1].active {
                        self_caps[base_slot + 1].radius = (0.75 * ra + 0.25 * rb) * rad_scale;
                    }
                    if self_caps[base_slot + 2].active {
                        self_caps[base_slot + 2].radius = (0.25 * ra + 0.75 * rb) * rad_scale;
                    }
                }
            }
            push_caps(&self_caps, true, &mut cap_n, &mut out);

            // Inject precision shaped body capsules when the fitted body surface map is not yet ready
            // (fallback during initial streaming or partial meshes), keeping CPU strands collision-safe.
            let torso_vel = if self_caps[3].active {
                (0.5 * (self_caps[3].vel_a + self_caps[3].vel_b)).clamp_length_max(MAX_HAIR_COL_VEL)
            } else {
                Vec3::ZERO
            };
            let shaped = super::hair_physics::build_hair_body_capsules(hrig, Some(erig), rig, base, geom, palette);
            out.front = super::hair_physics::chest_surface(hrig, rig, geom, &shaped, palette);
            if out.body_spine.is_none() {
                for &idx in &[0usize, 1, 2, 3, 4, 5, 6, 7, 12] {
                    if cap_n >= MAX_HAIR_CAPSULES {
                        break;
                    }
                    // When the fitted anterior chest/breast surface is active, let it resolve front
                    // breast contacts coherently instead of letting radial breast capsules shove
                    // front strands backward into the ribcage.
                    if out.front.is_some() && (idx == 6 || idx == 7) {
                        continue;
                    }
                    let Some((a_s, ra, b_s, rb)) = shaped[idx] else {
                        continue;
                    };
                    let a_w = skel_to_world.transform_point3(a_s);
                    let b_w = skel_to_world.transform_point3(b_s);
                    let r_w = 0.5 * (ra + rb) * rad_scale;
                    if !(a_w.is_finite() && b_w.is_finite() && r_w > 1e-4) {
                        continue;
                    }
                    let cmin = a_w.min(b_w) - Vec3::splat(r_w);
                    let cmax = a_w.max(b_w) + Vec3::splat(r_w);
                    if cmax.cmplt(hair_box.0).any() || cmin.cmpgt(hair_box.1).any() {
                        continue;
                    }
                    out.capsules[cap_n] = AppendageCapsule {
                        a: a_w,
                        b: b_w,
                        vel_a: torso_vel,
                        vel_b: torso_vel,
                        radius: r_w,
                        flags: 0,
                        active: true,
                    };
                    cap_n += 1;
                }
            }
        }
        for (other_id, col) in &self.avatar_colliders {
            if *other_id == owner
                || col.root.distance_squared(root.0) > AVATAR_REACH * AVATAR_REACH
                || now.saturating_duration_since(col.at).as_secs_f32() > CAPSULE_LIFETIME
            {
                continue;
            }
            push_caps(&col.capsules, *other_id == wearer_id, &mut cap_n, &mut out);
        }

        // Suppress unused-constant warning if HAIR_LINKS is referenced only for probe sizing.
        let _ = HAIR_LINKS;
        out
    }

    /// Refresh world-space body capsules (head, torso, arms/hands, legs/feet)
    /// for posed avatars standing within [`AVATAR_REACH`] of an active Enhanced avatar.
    pub(super) fn update_avatar_colliders(&mut self, world: &World, posed: &[(Uuid, usize)], now: Instant) {
        let Some(erig) = self.physics_rig.as_deref().and_then(|pr| pr.enhanced()) else {
            self.avatar_colliders.clear();
            return;
        };

        let mut enhanced_roots = std::mem::take(&mut self.enhanced_roots_tmp);
        enhanced_roots.clear();
        for (&owner, physics) in &self.physics {
            if physics.is_enhanced()
                && let Some(idx) = world.objects.index_of_uuid(&owner)
                && let Some((pos, _, _)) = Self::object_transform(world, idx, now, 0)
            {
                enhanced_roots.push((owner, pos));
            }
        }
        if enhanced_roots.is_empty() {
            self.avatar_colliders.clear();
            self.enhanced_roots_tmp = enhanced_roots;
            return;
        }

        let reach_sq = (AVATAR_REACH + 0.3).powi(2);
        let joints_per = self.avatar_lib.rig.len().min(anim::PALETTE_JOINTS);
        // Pose LOD can skip the other avatar on alternating frames. Its last
        // capsule set is usable until the same freshness deadline as contact queries.
        self.avatar_colliders.retain(|owner, col| {
            now.saturating_duration_since(col.at).as_secs_f32() <= CAPSULE_LIFETIME && world.objects.index_of_uuid(owner).is_some()
        });

        for &(owner, slot) in posed {
            let Some(idx) = world.objects.index_of_uuid(&owner) else {
                continue;
            };
            if world.objects.get(idx).is_some_and(|o| !o.is_avatar()) {
                continue;
            }
            let Some((root_pos, root_rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let own_appendages = self.physics.get(&owner).is_some_and(|p| p.is_enhanced())
                && self.skeletons.get(&owner).is_some_and(|s| s.appendages.has_any());
            if !own_appendages
                && !enhanced_roots
                    .iter()
                    .any(|&(enh_id, enh_pos)| enh_id != owner && enh_pos.distance_squared(root_pos) <= reach_sq)
            {
                continue;
            }
            let base = slot * anim::PALETTE_JOINTS;
            let Some(pal) = self.palettes.get(base..base + joints_per) else {
                continue;
            };
            let skel_to_world = self.avatar_skeleton_to_world(world, owner, (root_pos, root_rot));
            let capsules = extract_world_capsules(erig, pal, skel_to_world, self.avatar_colliders.get(&owner), now);
            self.avatar_colliders.insert(
                owner,
                AvatarCollider {
                    root: root_pos,
                    at: now,
                    capsules,
                },
            );
        }
        self.enhanced_roots_tmp = enhanced_roots;
    }
}

fn extract_world_capsules(
    erig: &EnhancedRig,
    pal: &[[[f32; 4]; 4]],
    skel_to_world: Mat4,
    prev: Option<&AvatarCollider>,
    now: Instant,
) -> [WorldCapsule; CAPSULE_SLOTS] {
    let mut raw: [Option<(Vec3, Vec3, f32)>; CAPSULE_SLOTS] = [None; CAPSULE_SLOTS];
    let pt_w = |j: usize| -> Option<Vec3> {
        let m = pal.get(j)?;
        let local = Vec3::new(m[3][0], m[3][1], m[3][2]);
        let w = skel_to_world.transform_point3(local);
        w.is_finite().then_some(w)
    };
    let xform_w = |j: usize, offset: Vec3| -> Option<Vec3> {
        let m = Mat4::from_cols_array_2d(pal.get(j)?);
        let local = m.transform_point3(offset);
        let w = skel_to_world.transform_point3(local);
        w.is_finite().then_some(w)
    };

    // 0..3: Head cranium, jaw/chin, and nose/forehead facial profile
    if let Some(h) = erig.head
        && let (Some(head_c), Some(top)) = (
            xform_w(h.head, Vec3::new(0.015, 0.0, 0.025)),
            h.skull.and_then(pt_w).or_else(|| xform_w(h.head, Vec3::new(0.02, 0.0, 0.078))),
        )
    {
        raw[0] = Some((head_c, top, 0.072));
        let neck_pt = h.neck.and_then(pt_w).unwrap_or(head_c);
        let chin = h
            .face_chin
            .and_then(|cj| xform_w(cj, Vec3::new(0.021, 0.0, -0.018)))
            .or_else(|| xform_w(h.head, Vec3::new(0.070, 0.0, -0.045)));
        if let Some(chin_pt) = chin {
            raw[1] = Some((neck_pt.lerp(chin_pt, 0.45), chin_pt, 0.034));
            let nose = h
                .face_nose
                .and_then(|nj| xform_w(nj, Vec3::new(0.025, 0.0, 0.0)))
                .or_else(|| xform_w(h.head, Vec3::new(0.115, 0.0, 0.025)));
            if let Some(nose_pt) = nose {
                raw[2] = Some((chin_pt, nose_pt, 0.026));
            }
        }
    }

    // 3: Torso core
    if let (Some(pelvis), Some(chest)) = (pt_w(erig.bones[2]), pt_w(erig.bones[0])) {
        raw[3] = Some((pelvis, chest, 0.105));
    }

    // 4..18 (Left) & 18..32 (Right): Tapered Upper Arm, Forearm, Wrist, Slim Palm & All 5 Bento Fingers!
    for (base_slot, arm, sign_y) in [(4usize, erig.arm_l, 1.0f32), (18usize, erig.arm_r, -1.0f32)] {
        if let Some(a) = arm
            && let (Some(sh), Some(el)) = (pt_w(a.shoulder), pt_w(a.elbow))
        {
            raw[base_slot] = Some((sh, el, 0.042));
            if let Some(wj) = a.wrist
                && let Some(wr) = pt_w(wj)
            {
                let mid_fore = el.lerp(wr, 0.55);
                raw[base_slot + 1] = Some((el, mid_fore, 0.033));
                raw[base_slot + 2] = Some((mid_fore, wr, 0.025));
                if let Some(fingers) = a.fingers {
                    let palm_end = pt_w(fingers[2].joints[0])
                        .or_else(|| xform_w(wj, Vec3::new(0.012, sign_y * 0.085, 0.0)))
                        .unwrap_or(wr);
                    raw[base_slot + 3] = Some((wr, palm_end, 0.020));
                    for (fi, fb) in fingers.iter().enumerate() {
                        if let (Some(p1), Some(p2), Some(tip)) =
                            (pt_w(fb.joints[0]), pt_w(fb.joints[1]), xform_w(fb.joints[2], fb.tip_offset))
                        {
                            let f_slot = base_slot + 4 + fi * 2;
                            raw[f_slot] = Some((p1, p2, fb.base_radius * 1.08));
                            raw[f_slot + 1] = Some((p2, tip, fb.base_radius));
                        }
                    }
                } else {
                    let tip = a
                        .hand_tip
                        .and_then(pt_w)
                        .or_else(|| xform_w(wj, Vec3::new(0.012, sign_y * 0.135, 0.0)))
                        .unwrap_or(wr);
                    raw[base_slot + 3] = Some((wr, tip, 0.024));
                }
            }
        }
    }

    // 32..38: Left & Right Tapered Thighs/Knees, Shins/Heels & Forefoot/Toes
    for (base_slot, leg) in [(32usize, erig.leg_l), (35usize, erig.leg_r)] {
        if let Some(l) = leg
            && let (Some(hip), Some(knee)) = (pt_w(l.hip), pt_w(l.knee))
        {
            raw[base_slot] = Some((hip.lerp(knee, 0.35), knee, 0.058));
            if let Some(aj) = l.ankle
                && let Some(ankle) = pt_w(aj)
            {
                let heel = xform_w(aj, Vec3::new(-0.028, 0.0, -0.042)).unwrap_or(ankle);
                raw[base_slot + 1] = Some((knee, heel, 0.038));
                let forefoot = l.foot.and_then(pt_w).unwrap_or(ankle);
                let foot_tip = l
                    .toe
                    .and_then(|tj| xform_w(tj, Vec3::new(0.020, 0.0, 0.0)))
                    .or_else(|| l.foot.and_then(pt_w))
                    .or_else(|| xform_w(aj, Vec3::new(0.16, 0.0, -0.05)))
                    .unwrap_or(ankle);
                raw[base_slot + 2] = Some((forefoot, foot_tip, 0.027));
            }
        }
    }

    let inv_dt = prev
        .map(|p| now.saturating_duration_since(p.at).as_secs_f32())
        .filter(|&dt| (1e-4..=CAPSULE_LIFETIME).contains(&dt))
        .map_or(0.0, |dt| 1.0 / dt);

    std::array::from_fn(|i| match raw[i] {
        Some((a, b, radius)) => {
            let (vel_a, vel_b) = match prev.filter(|_| inv_dt > 0.0).map(|p| p.capsules[i]).filter(|c| c.active) {
                Some(old) => (
                    ((a - old.a) * inv_dt).clamp_length_max(MAX_IMPACT_VEL),
                    ((b - old.b) * inv_dt).clamp_length_max(MAX_IMPACT_VEL),
                ),
                None => (Vec3::ZERO, Vec3::ZERO),
            };
            WorldCapsule {
                a,
                b,
                vel_a,
                vel_b,
                radius,
                active: true,
            }
        }
        None => WorldCapsule::default(),
    })
}

#[inline]
fn local_search_extents(inv: Mat4, radius_world: f32) -> Vec3 {
    let r0 = Vec3::new(inv.x_axis.x, inv.y_axis.x, inv.z_axis.x).length();
    let r1 = Vec3::new(inv.x_axis.y, inv.y_axis.y, inv.z_axis.y).length();
    let r2 = Vec3::new(inv.x_axis.z, inv.y_axis.z, inv.z_axis.z).length();
    Vec3::new(r0, r1, r2) * radius_world
}

#[inline]
fn sample_terrain_normal(world: &World, p: Vec3, center_z: f32) -> Vec3 {
    let h = |dx: f32, dy: f32| world.ground_height(p + Vec3::new(dx, dy, 0.0)).unwrap_or(center_z);
    Vec3::new(h(-0.1, 0.0) - h(0.1, 0.0), h(0.0, -0.1) - h(0.0, 0.1), 0.2).normalize_or(Vec3::Z)
}

/// Surface point and outward normal in object space, including for an interior sample.
fn primitive_surface(p: Vec3, half: Vec3, round: bool) -> (Vec3, Vec3) {
    let margin = half - p.abs();
    let axis = if margin.x <= margin.y && margin.x <= margin.z {
        Vec3::X * p.x.signum()
    } else if margin.y <= margin.z {
        Vec3::Y * p.y.signum()
    } else {
        Vec3::Z * p.z.signum()
    };
    if round {
        let point = (p / half).normalize_or(axis) * half;
        return (point, (point / (half * half)).normalize_or(axis));
    }
    if margin.min_element() >= 0.0 {
        return (p + axis * margin.min_element(), axis);
    }
    let point = p.clamp(-half, half);
    (point, (p - point).normalize_or(axis))
}

/// Exact closest point on triangle `(a, b, c)` to `p` (Ericson, *Real-Time Collision Detection* §5.1.5).
#[inline]
pub(super) fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let bc = c - b;
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + bc * w;
    }

    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seated_tail_option_skips_only_objects_and_standing_restores_them() {
        use super::super::appendage_physics::AppendagePose;

        let (mut world, mut scene, idx, _) = super::super::picking::tests::scene_with_two_objects();
        let me = world.agent_id;
        let lib = scene.avatar_lib.clone();
        let prig = body_physics::PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let rig = prig.enhanced().unwrap();
        let arig = rig.appendages.as_ref().unwrap();
        let palette: Vec<_> = lib
            .rig
            .world_with(&lib.rig.local_rot, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let root = (Vec3::new(3.0, 0.0, 50.0), Quat::IDENTITY);
        let skel = scene.avatar_skeleton_to_world(&world, me, root);
        let mut geom = AppendageGeometry::default();
        geom.tail.active_links = 1;
        geom.tail.total_length = 0.12;
        geom.tail.link_vecs[0] = -0.12 * Vec3::X;
        let tail = Mat4::from_cols_array_2d(&palette[arig.tail.unwrap()[0]]);
        let tip = tail.transform_point3(geom.tail.link_vecs[0]);
        // Both probes see the same solid face, even when only the ear queries objects.
        geom.ear_l.active_links = 1;
        geom.ear_l.total_length = 0.12;
        let ear = Mat4::from_cols_array_2d(&palette[arig.ear_l.unwrap()[0]]);
        geom.ear_l.link_vecs[0] = ear.inverse().transform_point3(tip);
        let obj = world.objects.get_mut(idx).unwrap();
        obj.update_flags = 0;
        obj.position = skel.transform_point3(tip) + 0.11 * Vec3::X;
        obj.scale = Vec3::new(0.20, 3.0, 3.0);
        scene.gpu[idx].center = obj.position;
        scene.gpu[idx].radius = 2.5;
        scene.pick.set(idx, hover::PickEntry::of(&scene.gpu[idx]));

        let gather = |scene: &Scene, world: &World, owner, wearer, geom: &AppendageGeometry| {
            scene.gather_appendage_contacts(world, owner, wearer, root, rig, &palette, geom, Default::default(), Instant::now())
        };
        let hits_object = |contacts: &AppendageContacts| contacts.tail_surfaces.iter().any(|s| s.active && s.normal.x.abs() > 0.9);
        let floor =
            |contacts: &AppendageContacts| AppendagePose::from_palette(arig, &geom, skel, &palette, Some(1.0), contacts).floor_z_world;
        world.agent.seated = true;
        let normal = gather(&scene, &world, me, me, &geom);
        assert!(hits_object(&normal));
        assert!(floor(&normal).unwrap() > 1.0);
        scene.body_physics.tail_objects_while_sitting = false;
        let seated = gather(&scene, &world, me, me, &geom);
        assert!(!hits_object(&seated));
        assert!(seated.ear_surfaces.iter().any(|s| s.active));
        assert!(seated.tail_capsules.iter().any(|c| c.active));
        assert_eq!(floor(&seated), Some(1.0), "terrain only, even with raised feet");

        let mut tail_only = geom;
        tail_only.ear_l = Default::default();
        let attachment = Uuid::new_v4();
        assert!(!hits_object(&gather(&scene, &world, attachment, me, &tail_only)));
        world.agent.seated = false;
        assert!(hits_object(&gather(&scene, &world, attachment, me, &tail_only)));
        world.agent.ground_sit = true;
        assert!(!hits_object(&gather(&scene, &world, me, me, &tail_only)));
        world.agent.ground_sit = false;
        assert!(hits_object(&gather(&scene, &world, me, me, &tail_only)));
        assert!(!scene.body_physics.tail_objects_while_sitting);
    }

    #[test]
    fn oblique_world_contacts_repel_on_both_sides_of_the_surface() {
        let (mut world, mut scene, idx, _) = super::super::picking::tests::scene_with_two_objects();
        let lib = scene.avatar_lib.clone();
        let prig = body_physics::PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let rig = prig.enhanced().unwrap();
        let base = SkeletonBase {
            local_pos: lib.rig.local_pos.clone(),
            scale: lib.rig.scale.clone(),
        };
        let palette: Vec<_> = lib
            .rig
            .world_with(&lib.rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let root = (Vec3::new(3.0, 0.0, 50.0), Quat::IDENTITY);
        let skel_to_world = scene.avatar_skeleton_to_world(&world, world.agent_id, root);
        let (_, rot, chest) = (skel_to_world * Mat4::from_cols_array_2d(&palette[rig.bones[0]])).to_scale_rotation_translation();
        let (levers, _) = shaped_targets(rig, &lib.rig, &base);
        let geom = scene.gpu[idx].geom;
        let now = Instant::now();
        for (round, loaded) in [(false, true), (false, false), (true, true), (true, false)] {
            scene.gpu[idx].geom = if loaded { geom } else { None };
            for (target, lever) in levers[..2].iter().enumerate() {
                let tissue = chest + rot * *lever;
                for direction in [Vec3::NEG_X, Vec3::X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::new(0.3, -0.7, 0.6)] {
                    let normal = direction.normalize();
                    for signed_gap in [-0.008, 0.008] {
                        let surface = tissue - normal * signed_gap;
                        let object = world.objects.get_mut(idx).unwrap();
                        object.update_flags = 0;
                        object.volume = Default::default();
                        object.extra.sculpt = None;
                        if round {
                            object.volume.profile.curve_type = aurora_prim::params::LL_PCODE_PROFILE_CIRCLE_HALF;
                            object.volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_CIRCLE;
                        }
                        object.scale = Vec3::splat(0.12);
                        object.position = surface - normal * 0.06;
                        object.rotation = Quat::from_rotation_arc(Vec3::NEG_X, normal);
                        let source = ContactSource::Object(object.full_id);
                        scene.gpu[idx].center = object.position;
                        scene.gpu[idx].radius = 0.12;
                        scene.pick.set(idx, hover::PickEntry::of(&scene.gpu[idx]));
                        let contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, rig, &lib.rig, &base, &palette, now);
                        let contact = contacts[target]
                            .iter()
                            .find(|c| c.active && c.source == source)
                            .expect("object contact");
                        let observed = rot * contact.normal;
                        assert!(
                            observed.dot(normal) > 0.999,
                            "round={round} loaded={loaded} normal={normal} actual={observed}"
                        );
                        let gap = (tissue - (chest + rot * contact.point)).dot(observed);
                        assert!((gap - signed_gap).abs() < 1e-4, "expected {signed_gap}, got {gap}");
                    }
                }
            }
        }
        // A sphere at the outer fold or underside already compresses the fitted
        // skin while it is still outside the anterior contact depth.
        let depths = world_skin_depths(rig, &lib.rig, &base);
        let (_, radii) = shaped_targets(rig, &lib.rig, &base);
        for (target, side) in [(0, 1.0), (1, -1.0)] {
            for approach in [Vec3::Y * side, Vec3::NEG_Z, (Vec3::Y * side - Vec3::Z).normalize()] {
                let tissue = chest + rot * levers[target];
                let gap = 0.5 * (depths[target] + 0.86 * radii[target]);
                let object = world.objects.get_mut(idx).unwrap();
                let source = ContactSource::Object(object.full_id);
                object.scale = Vec3::splat(0.08);
                object.position = tissue + rot * approach * (gap + 0.04);
                scene.gpu[idx].center = object.position;
                scene.pick.set(idx, hover::PickEntry::of(&scene.gpu[idx]));
                let hits = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, rig, &lib.rig, &base, &palette, now);
                let c = hits[target]
                    .iter()
                    .find(|c| c.active && c.source == source)
                    .expect("outer breast contact");
                let distance = (levers[target] - c.point).dot(c.normal);
                assert!(distance > depths[target] && distance < c.radius);
                assert!(c.normal.dot(-approach) > 0.999);
            }
        }
        // A small sphere touching the lateral fold is outside the old central
        // butt sample. Preserve the local contact point and rank it only once.
        let (_, pelvis_rot, pelvis) = (skel_to_world * Mat4::from_cols_array_2d(&palette[rig.bones[2]])).to_scale_rotation_translation();
        for side in [1.0, -1.0] {
            let object = world.objects.get_mut(idx).unwrap();
            let source = ContactSource::Object(object.full_id);
            object.scale = Vec3::splat(0.04);
            object.position = pelvis + pelvis_rot * (levers[3] + Vec3::new(0.01, side * 0.11, -0.065));
            scene.gpu[idx].center = object.position;
            scene.pick.set(idx, hover::PickEntry::of(&scene.gpu[idx]));
            let contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, rig, &lib.rig, &base, &palette, now);
            let mut hits = contacts[3].iter().filter(|c| c.active && c.source == source);
            let c = hits.next().expect("contact near outer gluteal fold");
            assert!(hits.next().is_none());
            assert!(side * c.tissue_offset.y > 0.05 && c.tissue_offset.z < -0.035);
            assert!((levers[3] + c.tissue_offset - c.point).dot(c.normal) < c.radius);
        }
    }

    #[test]
    fn solid_static_wall_at_rendered_chest_height_deflects_while_phantom_and_worn_do_not() {
        let (mut world, mut scene, front, _) = super::super::picking::tests::scene_with_two_objects();
        let lib = &scene.avatar_lib;
        let prig = body_physics::PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let base = SkeletonBase {
            local_pos: lib.rig.local_pos.clone(),
            scale: lib.rig.scale.clone(),
        };
        let palette: Vec<[[f32; 4]; 4]> = lib
            .rig
            .world_with(&lib.rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();

        // Avatar pelvis is at z = 50.0 (so rendered chest is ~50.29, NOT 51.36!).
        let root = (Vec3::new(3.0, 0.0, 50.0), Quat::IDENTITY);
        let chest_z = 50.0 + (palette[erig.bones[0]][3][2] - lib.pelvis.z);
        assert!((chest_z - 50.29).abs() < 0.05, "rendered chest height: {chest_z}");

        // 1. A solid object 12 cm in front of the breast skin (`surface x = 3.29`) must NOT push early!
        let obj = world.objects.get_mut(front).expect("front wall");
        obj.update_flags = 0;
        obj.position = Vec3::new(3.39, 3.5, 50.2);
        obj.scale = Vec3::new(0.20, 12.0, 3.0);
        obj.rotation = Quat::IDENTITY;
        scene.gpu[front].center = obj.position;
        scene.gpu[front].radius = 6.5;
        scene.pick.set(front, hover::PickEntry::of(&scene.gpu[front]));

        let now = Instant::now();
        let air_gap_contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, erig, &lib.rig, &base, &palette, now);
        assert!(
            !air_gap_contacts[0][0].active && !air_gap_contacts[2][0].active,
            "prim 12 cm away in air must not push breasts or tummy early: {:?}",
            air_gap_contacts[0][0]
        );

        // 2. Move the non-uniformly scaled static wall flush against the rendered breast skin (`surface x = 3.155`).
        let obj = world.objects.get_mut(front).expect("front wall");
        obj.position = Vec3::new(3.255, 3.5, 50.2);
        scene.gpu[front].center = obj.position;
        scene.pick.set(front, hover::PickEntry::of(&scene.gpu[front]));

        let solid_contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, erig, &lib.rig, &base, &palette, now);
        assert!(
            solid_contacts[0][0].active && solid_contacts[0][0].normal.x < -0.9 && solid_contacts[0][0].radius < 0.045,
            "skin-flush static wall at rendered chest height pushes LEFT_PEC inward (-X): {:?}",
            solid_contacts[0][0]
        );
        assert!(
            solid_contacts[1][0].active && solid_contacts[1][0].normal.x < -0.9,
            "skin-flush static wall pushes RIGHT_PEC inward (-X): {:?}",
            solid_contacts[1][0]
        );

        // Mark object Phantom -> must produce zero soft-tissue contact!
        world.objects.get_mut(front).unwrap().update_flags = crate::build::edits::FLAGS_PHANTOM;
        let phantom_contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, erig, &lib.rig, &base, &palette, now);
        assert!(!phantom_contacts[0][0].active, "Phantom object must not collide with soft tissue");

        // Restore solid flag, mark as worn attachment -> must produce zero soft-tissue contact!
        world.objects.get_mut(front).unwrap().update_flags = 0;
        scene.gpu[front].owner_avatar = Some(front);
        let worn_contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, erig, &lib.rig, &base, &palette, now);
        assert!(!worn_contacts[0][0].active, "Worn attachment must not collide with soft tissue");

        // Nearby other avatar's foot capsule at rendered BUTT height -> deflects BUTT!
        let skel_to_w = scene.avatar_skeleton_to_world(&world, world.agent_id, root);
        let (_, pelvis_r, pelvis_p) = (skel_to_w * Mat4::from_cols_array_2d(&palette[erig.bones[2]])).to_scale_rotation_translation();
        let (levers, _) = shaped_targets(erig, &lib.rig, &base);
        let butt_w = pelvis_p + pelvis_r * levers[3];
        let other_id = Uuid::new_v4();
        let mut caps = [WorldCapsule::default(); CAPSULE_SLOTS];
        caps[10] = WorldCapsule {
            a: butt_w + Vec3::new(-0.06, 0.0, -0.02),
            b: butt_w + Vec3::new(-0.04, 0.02, 0.04),
            vel_a: Vec3::new(1.5, 0.0, 0.5),
            vel_b: Vec3::new(1.5, 0.0, 0.5),
            radius: 0.050,
            active: true,
        };
        scene.avatar_colliders.insert(
            other_id,
            AvatarCollider {
                root: root.0 + Vec3::new(-0.6, 0.0, 0.0),
                at: now,
                capsules: caps,
            },
        );
        let other_contacts = scene.gather_soft_tissue_contacts(&world, world.agent_id, root, erig, &lib.rig, &base, &palette, now);
        let foot = other_contacts[3][0];
        assert_eq!(foot.source, ContactSource::Limb(other_id, 10));
        let [a, b] = foot.segment.expect("whole capsule axis reaches the mesh deformer");
        assert!((pelvis_p + pelvis_r * a).distance(caps[10].a) < 1e-4);
        assert!((pelvis_p + pelvis_r * b).distance(caps[10].b) < 1e-4);
        assert!(
            other_contacts[3][0].active && !other_contacts[3][0].planar && other_contacts[3][0].velocity.x > 1.0,
            "nearby avatar foot capsule registers radial impact contact on BUTT: {:?}",
            other_contacts[3][0]
        );
    }

    #[test]
    fn hair_contacts_ignore_invisible_clicker_prims_and_bound_pillow_patch_extent() {
        let (mut world, mut scene, front, _) = super::super::picking::tests::scene_with_two_objects();
        let lib = &scene.avatar_lib;
        let prig = body_physics::PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let hrig = erig.hair.as_ref().expect("hair rig");
        let base = SkeletonBase {
            local_pos: lib.rig.local_pos.clone(),
            scale: lib.rig.scale.clone(),
        };
        let palette: Vec<[[f32; 4]; 4]> = lib
            .rig
            .world_with(&lib.rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();

        // Build an active ponytail geometry on the avatar.
        let mut geom = HairGeometry {
            active_mask: 1,
            max_length: 0.50,
            skull_center_h: Vec3::new(-0.01, 0.0, 0.07),
            skull_radii: Vec3::new(0.11, 0.09, 0.11),
            ..Default::default()
        };
        geom.strands[0].active = true;
        geom.strands[0].root_h = Vec3::new(-0.10, 0.0, 0.08);
        geom.strands[0].hang_h = Vec3::NEG_Z;
        geom.strands[0].total_length = 0.50;

        let root = (Vec3::new(3.0, 0.0, 50.0), Quat::IDENTITY);
        let skel_to_w = scene.avatar_skeleton_to_world(&world, world.agent_id, root);
        let head_w = (skel_to_w * Mat4::from_cols_array_2d(&palette[hrig.head])).transform_point3(geom.skull_center_h);

        // 1. `front` in `scene_with_two_objects` has a single quad on local `x = -0.5` facing `-X`.
        //    Rotate 180 deg around Z so that quad sits `12 cm` behind the skull facing `+X` toward the ponytail!
        {
            let obj = world.objects.get_mut(front).expect("front object");
            obj.update_flags = 0;
            obj.position = head_w + Vec3::new(-0.22, 0.0, -0.15);
            obj.scale = Vec3::new(0.20, 2.40, 1.20);
            obj.rotation = Quat::from_rotation_z(std::f32::consts::PI);
            let mut te = obj.te.as_deref().cloned().unwrap_or_default();
            for f in &mut te.faces {
                f.color[3] = 1.0;
                f.texture = aurora_prim::te::DEFAULT_TEXTURE;
            }
            obj.te = Some(Arc::new(te));
            scene.gpu[front].center = obj.position;
            scene.gpu[front].radius = 1.6;
            scene.pick.set(front, hover::PickEntry::of(&scene.gpu[front]));
        }

        let now = Instant::now();
        let vis_contacts = scene.gather_hair_contacts(
            &world,
            world.agent_id,
            world.agent_id,
            root,
            erig,
            &lib.rig,
            &base,
            &palette,
            &geom,
            HairSimProbes::default(),
            now,
        );
        let surf = vis_contacts
            .surfaces
            .iter()
            .find(|s| s.active && s.patch_extent.is_finite())
            .expect("visible headboard/pillow must register hair contact");
        assert!(
            surf.patch_extent <= 0.36,
            "2.4 m furniture prim must clamp hair patch_extent locally instead of projecting a 1.2 m wall: ext={}",
            surf.patch_extent
        );

        // 2. Make the non-phantom prim invisible via alpha = 0 (like SL bed clicker/pose-helper prims):
        //    must produce ZERO hair collision surfaces!
        {
            let obj = world.objects.get_mut(front).unwrap();
            let mut te = obj.te.as_deref().cloned().unwrap_or_default();
            for f in &mut te.faces {
                f.color[3] = 0.0;
            }
            obj.te = Some(Arc::new(te));
        }
        let alpha0_contacts = scene.gather_hair_contacts(
            &world,
            world.agent_id,
            world.agent_id,
            root,
            erig,
            &lib.rig,
            &base,
            &palette,
            &geom,
            HairSimProbes::default(),
            now,
        );
        assert!(
            !alpha0_contacts.surfaces.iter().any(|s| s.active && s.patch_extent.is_finite()),
            "invisible alpha=0 clicker prim must NEVER collide with hair: {:?}",
            alpha0_contacts.surfaces
        );

        // 3. Make the non-phantom prim invisible via `TRANSPARENT_TEXTURE` (alpha = 1.0):
        //    must also produce ZERO hair collision surfaces!
        {
            let obj = world.objects.get_mut(front).unwrap();
            let mut te = obj.te.as_deref().cloned().unwrap_or_default();
            for f in &mut te.faces {
                f.color[3] = 1.0;
                f.texture = aurora_prim::te::TRANSPARENT_TEXTURE;
            }
            obj.te = Some(Arc::new(te));
        }
        let trans_tex_contacts = scene.gather_hair_contacts(
            &world,
            world.agent_id,
            world.agent_id,
            root,
            erig,
            &lib.rig,
            &base,
            &palette,
            &geom,
            HairSimProbes::default(),
            now,
        );
        assert!(
            !trans_tex_contacts.surfaces.iter().any(|s| s.active && s.patch_extent.is_finite()),
            "TRANSPARENT_TEXTURE prim must NEVER collide with hair: {:?}",
            trans_tex_contacts.surfaces
        );
    }
}
