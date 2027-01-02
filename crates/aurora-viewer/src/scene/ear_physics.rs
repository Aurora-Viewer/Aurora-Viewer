// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Mesh-length driven Bento ear chain physics (`mFaceEar1Left/Right` -> `mFaceEar2Left/Right`)
//! and worn appendage geometry measurement (`GpuGeom::joint_bounds` + `SkinInfo` + `SkeletonBase`).
//!
//! Human ears (`<= 6.2 cm`) stay 100% rigid automatically, while extended elf, tiefling,
//! kemono, and animal ears ramp smoothly to full 120 Hz coupled 2-bone chain dynamics by
//! `9.5 cm`, sharing [`AvatarColliderBank`] for cranial, hand/arm, peer-avatar, and world contacts.

use super::anim::{Rig, SkeletonBase};
use super::animesh::JointBounds;
use super::collider_bank::{AvatarColliderBank, TAIL_LOCAL_SURFACE_ZONE, WorldSurfaceProbe};
use aurora_assets::SkinInfo;
use glam::{Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Human ear length gate (m): ears at or below 6.2 cm stay completely rigid.
pub const HUMAN_EAR_MIN_M: f32 = 0.062;
/// Extended elf/animal ear length (m) where full Bento chain physics reaches 100% activation.
pub const ANIMAL_EAR_FULL_M: f32 = 0.095;

const DEFAULT_EAR_TIP: Vec3 = Vec3::new(0.0, 0.0, 0.033);
const DEFAULT_TAIL_TIP: Vec3 = Vec3::new(-0.089, 0.0, 0.0);
const SUBSTEP_DT: f32 = 1.0 / 120.0;
const MAX_SUBSTEPS: usize = 8;

fn default_true() -> bool {
    true
}
fn default_strength() -> f32 {
    1.0
}
fn default_stiffness() -> f32 {
    0.58
}
fn default_damping() -> f32 {
    0.62
}
fn default_radius_scale() -> f32 {
    1.0
}

/// Smoothly maps total ear mesh length (m) into `[0, 1]` activation so human ears stay still
/// while elf, tiefling, and animal ears bounce and deflect naturally.
#[inline]
pub fn ear_length_activation(total_length_m: f32) -> f32 {
    if !total_length_m.is_finite() {
        return 0.0;
    }
    let t = ((total_length_m - HUMAN_EAR_MIN_M) / (ANIMAL_EAR_FULL_M - HUMAN_EAR_MIN_M)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// User-tunable Bento ear chain settings (persisted under `soft_tissue.tail.ears`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EarChainSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub self_body_collision: bool,
    #[serde(default = "default_true")]
    pub world_collision: bool,
    #[serde(default = "default_true")]
    pub other_avatar_collision: bool,
    #[serde(default = "default_true")]
    pub all_avatars: bool,
    #[serde(default)]
    pub active_in_poser: bool,
    #[serde(default = "default_strength")]
    pub strength: f32,
    #[serde(default = "default_stiffness")]
    pub stiffness: f32,
    #[serde(default = "default_damping")]
    pub damping: f32,
    #[serde(default = "default_radius_scale")]
    pub radius_scale: f32,
}

impl Default for EarChainSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            self_body_collision: true,
            world_collision: true,
            other_avatar_collision: true,
            all_avatars: true,
            active_in_poser: false,
            strength: default_strength(),
            stiffness: default_stiffness(),
            damping: default_damping(),
            radius_scale: default_radius_scale(),
        }
    }
}

impl EarChainSettings {
    pub fn sanitize(&mut self) {
        self.strength = if self.strength.is_finite() { self.strength.clamp(0.0, 2.0) } else { 1.0 };
        self.stiffness = if self.stiffness.is_finite() { self.stiffness.clamp(0.10, 1.0) } else { 0.58 };
        self.damping = if self.damping.is_finite() { self.damping.clamp(0.20, 0.98) } else { 0.62 };
        self.radius_scale = if self.radius_scale.is_finite() {
            self.radius_scale.clamp(0.40, 2.20)
        } else {
            1.0
        };
    }

    pub fn active_for_with_override(&self, is_own: bool, exception: u8) -> bool {
        if !self.enabled || self.strength <= 0.0 {
            return false;
        }
        match exception {
            3 | 2 => false,
            1 => true,
            _ => is_own || self.all_avatars,
        }
    }
}

/// Measured rest geometry of one rigged Bento chain (`N = 2` ears, `N = 6` tail).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainMetrics<const N: usize> {
    pub active_links: usize,
    pub total_length: f32,
    pub tip_local_vec: Vec3,
    pub from_mesh_bounds: bool,
}

impl<const N: usize> Default for ChainMetrics<N> {
    fn default() -> Self {
        Self {
            active_links: 0,
            total_length: 0.0,
            tip_local_vec: Vec3::ZERO,
            from_mesh_bounds: false,
        }
    }
}

/// Cached per-skeleton Bento ear and tail mesh extents measured on skeleton rebuild / LOD stream.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AppendageMeshMetrics {
    pub ear_l: ChainMetrics<2>,
    pub ear_r: ChainMetrics<2>,
    pub tail: ChainMetrics<6>,
    pub pending_mesh: bool,
}

impl AppendageMeshMetrics {
    pub fn has_worn_tail(&self) -> bool {
        self.tail.active_links >= 2 || (self.tail.active_links == 1 && self.tail.total_length >= 0.12)
    }

    pub fn ear_activation(&self, side: usize) -> f32 {
        let m = if side == 0 { &self.ear_l } else { &self.ear_r };
        if m.active_links == 0 || (!m.from_mesh_bounds && m.total_length <= 0.085) {
            0.0
        } else {
            ear_length_activation(m.total_length)
        }
    }

    pub fn has_active_ears(&self) -> bool {
        self.ear_activation(0) > 1e-3 || self.ear_activation(1) > 1e-3
    }

    /// Measure worn Bento ear and tail extents from `SkinInfo` + optional streamed `GpuGeom::joint_bounds`.
    pub fn measure<'a>(
        ear_rig: Option<&EarRig>,
        tail_joints: Option<&[usize]>,
        rig: &Rig,
        base: &SkeletonBase,
        pending_mesh: bool,
        meshes: impl Iterator<Item = (&'a SkinInfo, Option<&'a [JointBounds]>)>,
    ) -> Self {
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);

        struct Accum<const N: usize> {
            joints: [usize; N],
            count: usize,
            has_mesh: [bool; N],
            has_bounds: [bool; N],
            best_tip_local: [Vec3; N],
            best_tip_len2: [f32; N],
            max_root_reach: f32,
            root_pos: Vec3,
        }

        impl<const N: usize> Accum<N> {
            fn from_slice(slice: &[usize], neutral: &[Mat4]) -> Option<Self> {
                if slice.is_empty() {
                    return None;
                }
                let mut joints = [0usize; N];
                let count = slice.len().min(N);
                joints[..count].copy_from_slice(&slice[..count]);
                let root_pos = neutral.get(joints[0]).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                Some(Self {
                    joints,
                    count,
                    has_mesh: [false; N],
                    has_bounds: [false; N],
                    best_tip_local: [Vec3::ZERO; N],
                    best_tip_len2: [0.0; N],
                    max_root_reach: 0.0,
                    root_pos,
                })
            }

            fn index_of(&self, joint: usize) -> Option<usize> {
                self.joints[..self.count].iter().position(|&j| j == joint)
            }

            fn add_bound(&mut self, slot: usize, inv_bind: Mat4, joint_world: Mat4, b: &JointBounds) {
                self.has_mesh[slot] = true;
                self.has_bounds[slot] = true;
                for x in [b.min.x, b.max.x] {
                    for y in [b.min.y, b.max.y] {
                        for z in [b.min.z, b.max.z] {
                            let c_local = inv_bind.transform_point3(Vec3::new(x, y, z));
                            if !c_local.is_finite() {
                                continue;
                            }
                            let len2 = c_local.length_squared();
                            if len2 > self.best_tip_len2[slot] {
                                self.best_tip_len2[slot] = len2;
                                self.best_tip_local[slot] = c_local;
                            }
                            let c_skel = joint_world.transform_point3(c_local);
                            if c_skel.is_finite() {
                                self.max_root_reach = self.max_root_reach.max(c_skel.distance(self.root_pos));
                            }
                        }
                    }
                }
            }

            fn finalize(&self, neutral: &[Mat4], default_tip: Vec3) -> ChainMetrics<N> {
                let active_links = self.has_mesh[..self.count]
                    .iter()
                    .rposition(|&h| h)
                    .map_or(0, |i| i + 1);
                if active_links == 0 {
                    return ChainMetrics::default();
                }
                let any_bounds = self.has_bounds[..self.count].iter().any(|&b| b);
                let mut sum_len = 0.0_f32;
                let mut last_tip = default_tip;
                for i in 0..active_links {
                    let m_i = neutral.get(self.joints[i]).copied().unwrap_or(Mat4::IDENTITY);
                    let (_, r_i, p_i) = m_i.to_scale_rotation_translation();
                    let r_i = if r_i.is_finite() { r_i.normalize() } else { Quat::IDENTITY };
                    let vec_local = if i + 1 < active_links {
                        let p_next = neutral.get(self.joints[i + 1]).map_or(p_i, |m| m.w_axis.truncate());
                        let delta = r_i.inverse() * (p_next - p_i);
                        if delta.is_finite() && delta.length_squared() > 1e-6 {
                            delta
                        } else if self.best_tip_len2[i] > 1e-6 {
                            self.best_tip_local[i]
                        } else {
                            default_tip
                        }
                    } else if self.best_tip_len2[i] > 0.015 * 0.015 {
                        self.best_tip_local[i]
                    } else if i + 1 < self.count {
                        let p_next = neutral.get(self.joints[i + 1]).map_or(p_i, |m| m.w_axis.truncate());
                        let delta = r_i.inverse() * (p_next - p_i);
                        if delta.is_finite() && delta.length_squared() > 1e-6 {
                            delta
                        } else {
                            default_tip
                        }
                    } else {
                        default_tip
                    };
                    let len = vec_local.length().clamp(0.020, 0.85);
                    let dir = vec_local.normalize_or(default_tip.normalize_or(Vec3::Z));
                    sum_len += len;
                    if i + 1 == active_links {
                        last_tip = dir * len;
                    }
                }
                ChainMetrics {
                    active_links,
                    total_length: sum_len.max(self.max_root_reach).clamp(0.02, 3.0),
                    tip_local_vec: last_tip,
                    from_mesh_bounds: any_bounds,
                }
            }
        }

        let mut acc_ear_l = ear_rig.and_then(|er| Accum::<2>::from_slice(&er.chains[0], &neutral));
        let mut acc_ear_r = ear_rig.and_then(|er| Accum::<2>::from_slice(&er.chains[1], &neutral));
        let mut acc_tail = tail_joints.and_then(|tj| Accum::<6>::from_slice(tj, &neutral));

        for (skin, bounds_opt) in meshes {
            if let Some(bounds) = bounds_opt
                && !bounds.is_empty()
            {
                for b in bounds {
                    let bi = b.joint as usize;
                    let (Some(name), Some(&ib_raw)) = (skin.joint_names.get(bi), skin.inverse_bind.get(bi)) else {
                        continue;
                    };
                    let (joint, ib) = rig.skin_bind(name, ib_raw);
                    let jw = neutral.get(joint).copied().unwrap_or(Mat4::IDENTITY);
                    if let Some(acc) = acc_ear_l.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.add_bound(slot, ib, jw, b);
                    }
                    if let Some(acc) = acc_ear_r.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.add_bound(slot, ib, jw, b);
                    }
                    if let Some(acc) = acc_tail.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.add_bound(slot, ib, jw, b);
                    }
                }
            } else {
                for (bi, name) in skin.joint_names.iter().enumerate() {
                    let ib_raw = skin.inverse_bind.get(bi).copied().unwrap_or(Mat4::IDENTITY);
                    let (joint, _) = rig.skin_bind(name, ib_raw);
                    if let Some(acc) = acc_ear_l.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.has_mesh[slot] = true;
                    }
                    if let Some(acc) = acc_ear_r.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.has_mesh[slot] = true;
                    }
                    if let Some(acc) = acc_tail.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.has_mesh[slot] = true;
                    }
                }
            }
        }

        Self {
            ear_l: acc_ear_l.map_or_else(ChainMetrics::default, |a| a.finalize(&neutral, DEFAULT_EAR_TIP)),
            ear_r: acc_ear_r.map_or_else(ChainMetrics::default, |a| a.finalize(&neutral, DEFAULT_EAR_TIP)),
            tail: acc_tail.map_or_else(ChainMetrics::default, |a| a.finalize(&neutral, DEFAULT_TAIL_TIP)),
            pending_mesh,
        }
    }
}

/// Pre-resolved Bento ear rig (`[mFaceEar1Left, mFaceEar2Left]` and `[mFaceEar1Right, mFaceEar2Right]`).
#[derive(Clone, Debug)]
pub struct EarRig {
    pub head: usize,
    pub chains: [[usize; 2]; 2],
    pub default_tip_axes: [Vec3; 2],
    pub default_tip_lens: [f32; 2],
    pub base_radii: [f32; 3],
    pub descendants: [[Vec<usize>; 2]; 2],
}

impl EarRig {
    pub fn new(rig: &Rig) -> Option<Self> {
        let head = *rig.names.get("mHead")?;
        let l1 = *rig.names.get("mFaceEar1Left")?;
        let l2 = *rig.names.get("mFaceEar2Left")?;
        let r1 = *rig.names.get("mFaceEar1Right")?;
        let r2 = *rig.names.get("mFaceEar2Right")?;
        let chains = [[l1, l2], [r1, r2]];

        let mut default_tip_axes = [Vec3::Z; 2];
        let mut default_tip_lens = [0.033_f32; 2];
        for side in 0..2 {
            let local = rig.local_pos.get(chains[side][1]).copied().unwrap_or(DEFAULT_EAR_TIP);
            let len = local.length();
            if len > 1e-4 {
                default_tip_axes[side] = local / len;
                default_tip_lens[side] = len.clamp(0.020, 0.25);
            }
        }

        let collect_desc = |root_j: usize| -> Vec<usize> {
            let mut desc = Vec::new();
            for j in 0..rig.parent.len() {
                let mut cur = Some(j);
                let mut hops = 0usize;
                while let Some(idx) = cur {
                    if idx == root_j {
                        desc.push(j);
                        break;
                    }
                    hops += 1;
                    if hops > 64 {
                        break;
                    }
                    cur = rig.parent.get(idx).copied().flatten();
                }
            }
            desc
        };

        let descendants = [
            [collect_desc(l1), collect_desc(l2)],
            [collect_desc(r1), collect_desc(r2)],
        ];

        Some(Self {
            head,
            chains,
            default_tip_axes,
            default_tip_lens,
            base_radii: [0.020, 0.017, 0.014],
            descendants,
        })
    }
}

/// Persistent 120 Hz coupled 2-bone Bento ear state for Left and Right ear chains.
#[derive(Clone, Debug)]
pub struct EarState {
    nodes: [[Vec3; 3]; 2],
    vels: [[Vec3; 3]; 2],
    prev_anim_roots: [Vec3; 2],
    prev_root: Option<(Vec3, Quat)>,
    last_t: Option<Instant>,
    initialized: [bool; 2],
}

impl EarState {
    pub fn new(now: Instant) -> Self {
        Self {
            nodes: [[Vec3::ZERO; 3]; 2],
            vels: [[Vec3::ZERO; 3]; 2],
            prev_anim_roots: [Vec3::ZERO; 2],
            prev_root: None,
            last_t: Some(now),
            initialized: [false; 2],
        }
    }

    pub fn reset(&mut self, now: Instant) {
        self.vels = [[Vec3::ZERO; 3]; 2];
        self.prev_root = None;
        self.last_t = Some(now);
        self.initialized = [false; 2];
    }

    /// Build Euclidean world-surface probes for active extended Bento ears.
    pub fn build_world_surface_probes(
        &self,
        ear_rig: &EarRig,
        settings: &EarChainSettings,
        metrics: &AppendageMeshMetrics,
        root: (Vec3, Quat),
        palette: &[[[f32; 4]; 4]],
        out: &mut Vec<WorldSurfaceProbe>,
    ) {
        let head_w = palette
            .get(ear_rig.head)
            .map(|m| root.0 + root.1 * Vec3::from_slice(&m[3][..3]))
            .unwrap_or(root.0);
        let scale = settings.radius_scale.clamp(0.40, 2.20);
        for side in 0..2 {
            let chain_m = if side == 0 { &metrics.ear_l } else { &metrics.ear_r };
            let Some((anim_nodes, _, total_len)) = sample_ear_chain(ear_rig, side, chain_m, palette) else {
                continue;
            };
            if ear_activation_for(chain_m, total_len) <= 1e-3 {
                continue;
            }
            for i in 1..3 {
                let r = (ear_rig.base_radii[i] * scale).max(0.015) + 0.040;
                let anim_w = root.0 + root.1 * anim_nodes[i];
                if anim_w.is_finite() && head_w.is_finite() {
                    out.push(WorldSurfaceProbe {
                        center_w: anim_w,
                        core_w: head_w,
                        radius: r,
                        zone: TAIL_LOCAL_SURFACE_ZONE,
                    });
                }
                if self.initialized[side] {
                    let sim_w = root.0 + root.1 * self.nodes[side][i];
                    if sim_w.is_finite() && sim_w.distance_squared(anim_w) > 0.02 * 0.02 && sim_w.distance_squared(anim_w) < 0.8 * 0.8 {
                        out.push(WorldSurfaceProbe {
                            center_w: sim_w,
                            core_w: head_w,
                            radius: r,
                            zone: TAIL_LOCAL_SURFACE_ZONE,
                        });
                    }
                }
            }
        }
    }

    /// Step coupled 120 Hz Bento ear dynamics and write swing deltas into `palette`.
    #[allow(clippy::too_many_arguments)]
    pub fn step_and_apply(
        &mut self,
        ear_rig: &EarRig,
        settings: &EarChainSettings,
        metrics: &AppendageMeshMetrics,
        now: Instant,
        root: (Vec3, Quat),
        bank: &AvatarColliderBank,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        if !settings.enabled || settings.strength <= 0.0 {
            return;
        }
        let raw_dt = self
            .last_t
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(SUBSTEP_DT);
        let root_jump = self.prev_root.map(|(p, _)| p.distance(root.0)).unwrap_or(0.0);
        let bad_dt = !raw_dt.is_finite() || raw_dt > 0.25 || root_jump > 0.65;

        let dt = if bad_dt { SUBSTEP_DT } else { raw_dt.clamp(1e-4, 0.10) };
        let inv_root = root.1.inverse();
        let (root_vel_skel, root_ang_skel) = match self.prev_root {
            Some((prev_p, prev_q)) if !bad_dt => {
                let lv = (inv_root * ((root.0 - prev_p) / dt)).clamp_length_max(4.5);
                let mut dq = prev_q.inverse() * root.1;
                if dq.w < 0.0 {
                    dq = -dq;
                }
                let (axis, angle) = dq.to_axis_angle();
                let av = if axis.is_finite() && angle.is_finite() {
                    (axis * (angle / dt)).clamp_length_max(10.0)
                } else {
                    Vec3::ZERO
                };
                (lv, av)
            }
            _ => (Vec3::ZERO, Vec3::ZERO),
        };
        self.prev_root = Some(root);

        let grav_skel = inv_root * Vec3::new(0.0, 0.0, -9.81);
        let cranial_sphere = sample_cranial_sphere(ear_rig, palette);
        let substeps = ((dt / SUBSTEP_DT).ceil() as usize).clamp(1, MAX_SUBSTEPS);
        let h = dt / (substeps as f32);

        for side in 0..2 {
            let chain_m = if side == 0 { &metrics.ear_l } else { &metrics.ear_r };
            let Some((anim_nodes, seg_lens, total_len)) = sample_ear_chain(ear_rig, side, chain_m, palette) else {
                self.initialized[side] = false;
                continue;
            };
            let activation = ear_activation_for(chain_m, total_len);
            if activation <= 1e-3 {
                self.initialized[side] = false;
                continue;
            }

            let root_snap = self.initialized[side] && self.nodes[side][0].distance(anim_nodes[0]) > 0.28;
            if !self.initialized[side] || bad_dt || root_snap {
                self.nodes[side] = anim_nodes;
                self.vels[side] = [Vec3::ZERO; 3];
                self.prev_anim_roots[side] = anim_nodes[0];
                self.initialized[side] = true;
                solve_ear_constraints(
                    &mut self.nodes[side],
                    &anim_nodes,
                    &seg_lens,
                    ear_rig,
                    settings,
                    cranial_sphere,
                    bank,
                );
                let blend = (activation * settings.strength.min(1.0)).clamp(0.0, 1.0);
                apply_ear_chain_to_palette(ear_rig, side, &self.nodes[side], &anim_nodes, blend, palette);
                continue;
            }

            // Partial base carry lets ~70% of head turns/nods excite genuine tip lag & bounce.
            let base_step = (anim_nodes[0] - self.prev_anim_roots[side]) / (substeps as f32);
            self.prev_anim_roots[side] = anim_nodes[0];

            let len_ratio = (total_len / ANIMAL_EAR_FULL_M).clamp(0.75, 2.60);
            let freq_scale = (1.0 / len_ratio.sqrt()).clamp(0.55, 1.25);
            let drive_boost = settings.strength.clamp(0.25, 2.0);
            let stf = settings.stiffness.clamp(0.10, 1.0);
            let k_base = (95.0 + 340.0 * stf * stf) * freq_scale * freq_scale;
            let c_base = (9.0 + 22.0 * settings.damping.clamp(0.20, 0.98)) * freq_scale;

            for _ in 0..substeps {
                self.nodes[side][0] = anim_nodes[0];
                self.vels[side][0] = Vec3::ZERO;

                for i in 1..3 {
                    let frac = (i as f32) * 0.5;
                    self.nodes[side][i] += base_step * (1.0 - 0.68 * frac);

                    let k_i = k_base * (1.12 - 0.28 * frac);
                    let c_i = c_base * (1.05 - 0.15 * frac);
                    let rel_root = anim_nodes[i];
                    let inertial_acc = (-root_vel_skel - root_ang_skel.cross(rel_root))
                        * (1.85 * drive_boost * len_ratio.sqrt() * frac);
                    let grav_acc = grav_skel * (0.16 * drive_boost * len_ratio * frac * frac);
                    let spring_acc = (anim_nodes[i] - self.nodes[side][i]) * k_i;
                    let acc = spring_acc + inertial_acc + grav_acc - self.vels[side][i] * c_i;

                    let v_next = (self.vels[side][i] + acc * h).clamp_length_max(4.5);
                    self.nodes[side][i] += v_next * h;
                    self.vels[side][i] = v_next;
                }

                let pre = self.nodes[side];
                let hit_normals = solve_ear_constraints(
                    &mut self.nodes[side],
                    &anim_nodes,
                    &seg_lens,
                    ear_rig,
                    settings,
                    cranial_sphere,
                    bank,
                );
                let inv_h = 1.0 / h;
                for i in 1..3 {
                    let corr_v = (self.nodes[side][i] - pre[i]) * inv_h;
                    let mut v = (self.vels[side][i] + corr_v * 0.60).clamp_length_max(4.2);
                    let n = hit_normals[i];
                    if n.length_squared() > 0.25 {
                        let vn = v.dot(n);
                        if vn < 0.0 {
                            v -= n * vn;
                        }
                    }
                    self.vels[side][i] = v;
                }
            }

            let blend = (activation * settings.strength.min(1.0)).clamp(0.0, 1.0);
            apply_ear_chain_to_palette(ear_rig, side, &self.nodes[side], &anim_nodes, blend, palette);
        }
    }
}

#[inline]
fn ear_activation_for(chain_m: &ChainMetrics<2>, live_total_len: f32) -> f32 {
    if chain_m.active_links > 0 {
        if !chain_m.from_mesh_bounds && chain_m.total_length <= 0.085 {
            return 0.0;
        }
        ear_length_activation(chain_m.total_length.max(live_total_len))
    } else if live_total_len > 0.085 {
        ear_length_activation(live_total_len)
    } else {
        0.0
    }
}

fn sample_cranial_sphere(ear_rig: &EarRig, palette: &[[[f32; 4]; 4]]) -> Option<(Vec3, f32)> {
    let hm = Mat4::from_cols_array_2d(palette.get(ear_rig.head)?);
    let (_, h_rot, h_pos) = hm.to_scale_rotation_translation();
    if !h_pos.is_finite() || !h_rot.is_finite() {
        return None;
    }
    let q = h_rot.normalize();
    Some((h_pos + q * Vec3::new(0.012, 0.0, 0.055), 0.076))
}

fn sample_ear_chain(
    ear_rig: &EarRig,
    side: usize,
    chain_m: &ChainMetrics<2>,
    palette: &[[[f32; 4]; 4]],
) -> Option<([Vec3; 3], [f32; 2], f32)> {
    let [j1, j2] = ear_rig.chains[side];
    let p0 = Vec3::from_slice(&palette.get(j1)?[3][..3]);
    let m2 = Mat4::from_cols_array_2d(palette.get(j2)?);
    let p1 = m2.w_axis.truncate();
    if !p0.is_finite() || !p1.is_finite() {
        return None;
    }
    let lin2 = Mat3::from_mat4(m2);
    let tip_local = if chain_m.active_links >= 2 && chain_m.tip_local_vec.length_squared() > 1e-5 {
        chain_m.tip_local_vec
    } else {
        ear_rig.default_tip_axes[side] * ear_rig.default_tip_lens[side]
    };
    let mut tip_offset = lin2 * tip_local;
    if !tip_offset.is_finite() || tip_offset.length_squared() < 1e-6 {
        let dir01 = (p1 - p0).normalize_or(Vec3::Z);
        tip_offset = dir01 * ear_rig.default_tip_lens[side];
    }
    let p2 = p1 + tip_offset;
    let l0 = (p1 - p0).length().max(0.012);
    let l1 = (p2 - p1).length().max(0.012);
    let total = if chain_m.active_links > 0 {
        chain_m.total_length.max(l0 + l1)
    } else {
        l0 + l1
    };
    Some(([p0, p1, p2], [l0, l1], total))
}

fn solve_ear_constraints(
    nodes: &mut [Vec3; 3],
    anim_nodes: &[Vec3; 3],
    seg_lens: &[f32; 2],
    ear_rig: &EarRig,
    settings: &EarChainSettings,
    cranial_sphere: Option<(Vec3, f32)>,
    bank: &AvatarColliderBank,
) -> [Vec3; 3] {
    let mut hit_normals = [Vec3::ZERO; 3];
    let scale = settings.radius_scale.clamp(0.40, 2.20);
    // Max 62 deg cone relative to animated segment direction prevents inside-out folding.
    const MIN_COS: f32 = 0.469;

    for _ in 0..2 {
        nodes[0] = anim_nodes[0];
        for i in 1..3 {
            let r = (ear_rig.base_radii[i] * scale).max(0.010);
            if settings.self_body_collision
                && let Some((hc, hr)) = cranial_sphere
            {
                let min_d = hr + r;
                let diff = nodes[i] - hc;
                let d2 = diff.length_squared();
                if d2 < min_d * min_d && d2 > 1e-10 {
                    let d = d2.sqrt();
                    let n = diff / d;
                    nodes[i] += n * (min_d - d);
                    hit_normals[i] = n;
                }
            }
            let res = bank.resolve_sphere(
                nodes[i],
                r,
                settings.self_body_collision,
                settings.other_avatar_collision,
                settings.world_collision,
                0.32,
            );
            if res.hit {
                nodes[i] = res.position;
                hit_normals[i] = res.normal;
            }

            let parent = nodes[i - 1];
            let anim_dir = (anim_nodes[i] - anim_nodes[i - 1]).normalize_or(Vec3::Z);
            let mut dir = (nodes[i] - parent).normalize_or(anim_dir);
            let c = dir.dot(anim_dir);
            if c < MIN_COS {
                let perp = (dir - anim_dir * c).normalize_or_zero();
                let sin_max = (1.0 - MIN_COS * MIN_COS).sqrt();
                dir = (anim_dir * MIN_COS + perp * sin_max).normalize_or(anim_dir);
            }
            nodes[i] = parent + dir * seg_lens[i - 1];
        }
    }
    hit_normals
}

fn apply_ear_chain_to_palette(
    ear_rig: &EarRig,
    side: usize,
    solved_nodes: &[Vec3; 3],
    anim_nodes: &[Vec3; 3],
    blend: f32,
    palette: &mut [[[f32; 4]; 4]],
) {
    if blend <= 1e-4 {
        return;
    }
    let mut parent_dq = Quat::IDENTITY;
    for link in 0..2 {
        let j = ear_rig.chains[side][link];
        let pivot = Vec3::from_slice(&palette[j][3][..3]);
        let cur_dir = if link == 0 {
            let cur_end = Vec3::from_slice(&palette[ear_rig.chains[side][1]][3][..3]);
            (cur_end - pivot).normalize_or_zero()
        } else {
            let anim_tip_dir = (anim_nodes[2] - anim_nodes[1]).normalize_or(Vec3::Z);
            (parent_dq * anim_tip_dir).normalize_or_zero()
        };
        let solved_dir = (solved_nodes[link + 1] - solved_nodes[link]).normalize_or_zero();
        if cur_dir.length_squared() < 0.5 || solved_dir.length_squared() < 0.5 {
            continue;
        }
        let full_dq = Quat::from_rotation_arc(cur_dir, solved_dir);
        let dq = Quat::IDENTITY.slerp(full_dq, blend);
        if link == 0 {
            parent_dq = dq;
        }
        let rot_m = Mat4::from_quat(dq);
        let step = Mat4::from_translation(pivot) * rot_m * Mat4::from_translation(-pivot);
        for &desc_j in &ear_rig.descendants[side][link] {
            if let Some(slot) = palette.get_mut(desc_j) {
                let updated = step * Mat4::from_cols_array_2d(slot);
                if updated.is_finite() {
                    *slot = updated.to_cols_array_2d();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::scene::soft_tissue::LimbCapsule;
    use std::time::Duration;

    fn base_palette(lib: &AvatarLibrary) -> Vec<[[f32; 4]; 4]> {
        lib.rig
            .world_with(&lib.rig.local_rot, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect()
    }

    #[test]
    fn human_ears_stay_rigid_while_elf_and_bunny_ears_activate_smoothly() {
        assert_eq!(ear_length_activation(0.035), 0.0);
        assert_eq!(ear_length_activation(HUMAN_EAR_MIN_M), 0.0);
        let mid = ear_length_activation(0.0785);
        assert!(mid > 0.35 && mid < 0.65, "mid activation={mid}");
        assert_eq!(ear_length_activation(ANIMAL_EAR_FULL_M), 1.0);
        assert_eq!(ear_length_activation(0.22), 1.0);
    }

    #[test]
    fn ear_rig_resolves_bento_ear_chains_and_descendants() {
        let lib = AvatarLibrary::load();
        let er = EarRig::new(&lib.rig).expect("Bento ear joints must exist");
        assert!(er.descendants[0][0].contains(&er.chains[0][1]));
        assert!(er.descendants[1][0].contains(&er.chains[1][1]));
    }

    #[test]
    fn short_human_ear_chain_and_unstreamed_human_lod_leave_palette_untouched() {
        let lib = AvatarLibrary::load();
        let er = EarRig::new(&lib.rig).unwrap();
        let orig = base_palette(&lib);
        let mut pal = orig.clone();
        let mut state = EarState::new(Instant::now());
        let metrics = AppendageMeshMetrics {
            ear_l: ChainMetrics {
                active_links: 2,
                total_length: 0.048,
                tip_local_vec: Vec3::new(0.0, 0.0, 0.024),
                from_mesh_bounds: true,
            },
            ear_r: ChainMetrics {
                active_links: 2,
                total_length: 0.072,
                tip_local_vec: Vec3::new(0.0, 0.0, 0.033),
                from_mesh_bounds: false,
            },
            ..Default::default()
        };
        assert!(!metrics.has_active_ears());
        state.step_and_apply(
            &er,
            &EarChainSettings::default(),
            &metrics,
            Instant::now() + Duration::from_millis(16),
            (Vec3::new(0.5, 0.0, 1.0), Quat::IDENTITY),
            &AvatarColliderBank::default(),
            &mut pal,
        );
        assert_eq!(pal[er.chains[0][0]], orig[er.chains[0][0]]);
        assert_eq!(pal[er.chains[0][1]], orig[er.chains[0][1]]);
        assert_eq!(pal[er.chains[1][0]], orig[er.chains[1][0]]);
        assert_eq!(pal[er.chains[1][1]], orig[er.chains[1][1]]);
    }

    #[test]
    fn extended_ears_lag_on_motion_and_deflect_around_hand_capsule() {
        let lib = AvatarLibrary::load();
        let er = EarRig::new(&lib.rig).unwrap();
        let t0 = Instant::now();
        let mut state = EarState::new(t0);
        let metrics = AppendageMeshMetrics {
            ear_l: ChainMetrics {
                active_links: 2,
                total_length: 0.145,
                tip_local_vec: Vec3::new(0.0, 0.04, 0.09),
                from_mesh_bounds: true,
            },
            ..Default::default()
        };
        let settings = EarChainSettings::default();
        let mut pal0 = base_palette(&lib);
        state.step_and_apply(
            &er,
            &settings,
            &metrics,
            t0,
            (Vec3::ZERO, Quat::IDENTITY),
            &AvatarColliderBank::default(),
            &mut pal0,
        );

        let orig = base_palette(&lib);
        let ear1_p = Vec3::from_slice(&orig[er.chains[0][0]][3][..3]);
        let ear2_p = Vec3::from_slice(&orig[er.chains[0][1]][3][..3]);
        let orig_len = ear1_p.distance(ear2_p);

        let mut bank = AvatarColliderBank::default();
        bank.external_capsules.push(LimbCapsule {
            a: ear2_p + Vec3::new(0.0, 0.01, -0.04),
            b: ear2_p + Vec3::new(0.0, 0.01, 0.06),
            radius_a: 0.035,
            radius_b: 0.035,
            ..Default::default()
        });

        let mut pal1 = orig.clone();
        state.step_and_apply(
            &er,
            &settings,
            &metrics,
            t0 + Duration::from_millis(16),
            (Vec3::new(0.12, 0.0, 0.0), Quat::IDENTITY),
            &bank,
            &mut pal1,
        );
        let moved_ear2 = Vec3::from_slice(&pal1[er.chains[0][1]][3][..3]);
        let solved_len = ear1_p.distance(moved_ear2);
        assert!(moved_ear2.distance(ear2_p) > 0.002, "extended ear should deflect/sway");
        assert!((solved_len - orig_len).abs() < 1e-4, "bone length must stay exact: {solved_len} vs {orig_len}");
    }
}