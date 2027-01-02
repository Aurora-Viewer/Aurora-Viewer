// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Bento tail collision and target-tracking bone constraint solver (`mTail1`–`mTail6`).
//!
//! Runs in the skeleton pose worker right before palette upload:
//! - Preserves animated tail motion via a damped root-to-tip target-tracking spring.
//! - Prevents clipping against own legs/torso/pelvis, seats/floors/walls, and nearby avatars
//!   via [`AvatarColliderBank`].
//! - Preserves exact per-segment animated bone lengths and smooth angular limits so meshes
//!   never stretch, flatten, or kink.
//! - Writes minimal-twist swing rotations directly into the skeleton palette so Raster,
//!   RT shadows, RT reflections, motion vectors, and tail attachments stay 100% synchronized.

use super::anim::Rig;
use super::collider_bank::AvatarColliderBank;
use super::soft_tissue::ContactPlane;
use glam::{Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::time::Instant;

const TAIL_JOINT_NAMES: [&str; 6] = ["mTail1", "mTail2", "mTail3", "mTail4", "mTail5", "mTail6"];
const MAX_TAIL_NODES: usize = 7; // 6 joints + 1 virtual tip node
const SUBSTEP_DT: f32 = 1.0 / 120.0;
const MAX_SUBSTEPS: usize = 4;
const CONSTRAINT_ITERS: usize = 3;

fn default_true() -> bool {
    true
}
fn default_stiffness() -> f32 {
    0.55
}
fn default_damping() -> f32 {
    0.78
}
fn default_radius_scale() -> f32 {
    1.0
}
fn default_gravity_drape() -> f32 {
    0.16
}
fn default_max_bend_deg() -> f32 {
    52.0
}

/// User-tunable Bento tail collision and dynamics settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TailCollisionSettings {
    /// Master enable for Bento `mTail1`–`mTail6` collision and target-tracking constraints.
    pub enabled: bool,
    /// Apply tail collision to other nearby avatars (when false, self-only).
    pub all_avatars: bool,
    /// Collide tail against the avatar's own pelvis, torso, thighs, calves, and arms.
    #[serde(default = "default_true")]
    pub self_body_collision: bool,
    /// Collide tail against world floors, seats, couches, walls, and terrain.
    #[serde(default = "default_true")]
    pub world_collision: bool,
    /// Keep solid world-object collisions active for the tail while sitting (terrain drape stays active when false).
    #[serde(default = "default_true", alias = "tail_objects_while_sitting")]
    pub collide_objects_while_sitting: bool,
    /// Mesh-length driven Bento ear chain physics (`mFaceEar1`..`mFaceEar2` Left/Right).
    #[serde(default)]
    pub ears: super::ear_physics::EarChainSettings,
    /// Collide tail against nearby avatars' limbs and torsos.
    #[serde(default = "default_true")]
    pub other_avatar_collision: bool,
    /// Keep tail collision active while editing in the Poser (defaults off so manual poses stay exact).
    pub active_in_poser: bool,
    /// How strongly the tail tracks its animated pose (`0.10..=1.00`; lower = softer deflection/inertia).
    #[serde(default = "default_stiffness")]
    pub stiffness: f32,
    /// Velocity damping (`0.20..=0.98`; higher = calmer settling, lower = whippy bounce).
    #[serde(default = "default_damping")]
    pub damping: f32,
    /// Scales tapered tail thickness (`0.40..=2.20`; <1.0 slender demon/cat tail, >1.0 fluffy tail).
    #[serde(default = "default_radius_scale")]
    pub radius_scale: f32,
    /// Subtle gravity drape on free distal tail joints (`0.0..=1.0`).
    #[serde(default = "default_gravity_drape")]
    pub gravity_drape: f32,
    /// Maximum bend angle per tail segment in degrees (`20..=85`) to prevent kinking.
    #[serde(default = "default_max_bend_deg")]
    pub max_bend_deg: f32,
}

impl Default for TailCollisionSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            all_avatars: false,
            self_body_collision: true,
            world_collision: true,
            collide_objects_while_sitting: true,
            ears: super::ear_physics::EarChainSettings::default(),
            other_avatar_collision: true,
            active_in_poser: false,
            stiffness: default_stiffness(),
            damping: default_damping(),
            radius_scale: default_radius_scale(),
            gravity_drape: default_gravity_drape(),
            max_bend_deg: default_max_bend_deg(),
        }
    }
}

impl TailCollisionSettings {
    pub fn sanitize(&mut self) {
        self.ears.sanitize();
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| if v.is_finite() { v.clamp(lo, hi) } else { fb };
        self.stiffness = clamp_f(self.stiffness, 0.10, 1.0, default_stiffness());
        self.damping = clamp_f(self.damping, 0.20, 0.98, default_damping());
        self.radius_scale = clamp_f(self.radius_scale, 0.40, 2.20, default_radius_scale());
        self.gravity_drape = clamp_f(self.gravity_drape, 0.0, 1.0, default_gravity_drape());
        self.max_bend_deg = clamp_f(self.max_bend_deg, 20.0, 85.0, default_max_bend_deg());
    }

    #[allow(dead_code)]
    pub fn active_for(&self, is_own: bool) -> bool {
        self.active_for_with_override(is_own, 0)
    }

    /// Respects per-avatar physics override (`3` = Off, `2` = Always Legacy disables tail solver,
    /// `1` = Always Enhanced enables tail solver when master `tail.enabled` is on).
    pub fn active_for_with_override(&self, is_own: bool, exception: u8) -> bool {
        if !self.enabled {
            return false;
        }
        match exception {
            3 | 2 => false,
            1 => true,
            _ => is_own || self.all_avatars,
        }
    }
}

/// Pre-resolved Bento tail chain metadata built once from `anim::Rig`.
#[derive(Clone, Debug)]
pub struct TailRig {
    /// Ordered joint indices (`mTail1` .. `mTail6`).
    pub joints: Vec<usize>,
    /// Local bone axis for the distal tip of the final tail bone.
    pub tip_local_axis: Vec3,
    /// Rest length of the virtual tip segment beyond the final tail bone.
    pub tip_rest_len: f32,
    /// Base-to-tip tapered collision radii (metres, before `radius_scale`).
    pub base_radii: [f32; MAX_TAIL_NODES],
    /// Precomputed descendant joint indices (including the joint itself and any tail attachments)
    /// for each joint in `joints`, enabling O(descendants) palette writeback.
    pub descendants_by_joint: Vec<Vec<usize>>,
    /// Pre-resolved Bento ear chains (`mFaceEar1`..`mFaceEar2` Left/Right).
    pub ears: Option<super::ear_physics::EarRig>,
}

impl TailRig {
    /// Resolve `mTail1`..`mTail6` and precompute descendant tables from `rig`.
    pub fn new(rig: &Rig) -> Option<Self> {
        let mut joints = Vec::with_capacity(TAIL_JOINT_NAMES.len());
        for name in TAIL_JOINT_NAMES {
            let Some(&idx) = rig.names.get(name) else {
                break;
            };
            joints.push(idx);
        }
        if joints.len() < 2 {
            return None;
        }

        let last = *joints.last()?;
        let last_local = rig.local_pos.get(last).copied().unwrap_or(Vec3::new(-0.12, 0.0, 0.0));
        let tip_rest_len = last_local.length().clamp(0.06, 0.24);
        let tip_local_axis = if last_local.length_squared() > 1e-8 {
            last_local.normalize()
        } else {
            Vec3::NEG_X
        };

        let mut descendants_by_joint = Vec::with_capacity(joints.len());
        for &root_j in &joints {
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
            descendants_by_joint.push(desc);
        }

        let base_radii = [0.038, 0.034, 0.030, 0.026, 0.022, 0.018, 0.015];

        let ears = super::ear_physics::EarRig::new(rig);
        Some(Self {
            joints,
            tip_local_axis,
            tip_rest_len,
            base_radii,
            descendants_by_joint,
            ears,
        })
    }

    pub fn node_count(&self) -> usize {
        (self.joints.len() + 1).min(MAX_TAIL_NODES)
    }

    /// Emit world-space 3D preview rings along `mTail1`..`mTail6` and the virtual tip
    /// from the live posed/solved skeleton palette.
    pub fn preview_rings(
        &self,
        palette: &[[[f32; 4]; 4]],
        root: (Vec3, Quat),
        radius_scale: f32,
    ) -> Vec<super::soft_tissue::WorldRing> {
        let Some((nodes_skel, _, _)) = sample_animated_chain(self, palette) else {
            return Vec::new();
        };
        let n_nodes = self.node_count();
        let scale = radius_scale.clamp(0.40, 2.20);
        let mut out = Vec::with_capacity(n_nodes);
        for i in 0..n_nodes {
            let c_skel = nodes_skel[i];
            let r = self.base_radii[i] * scale;
            if c_skel.is_finite() && r.is_finite() && r > 0.004 {
                out.push(super::soft_tissue::WorldRing {
                    center: root.0 + root.1 * c_skel,
                    end: None,
                    radius: r,
                    is_core: false,
                });
            }
        }
        out
    }
}

/// Per-avatar persistent Bento tail physics state.
#[derive(Clone, Debug)]
pub struct TailState {
    nodes: [Vec3; MAX_TAIL_NODES],
    vels: [Vec3; MAX_TAIL_NODES],
    prev_root: Option<(Vec3, Quat)>,
    last_t: Option<Instant>,
    initialized: bool,
    ears: super::ear_physics::EarState,
    metrics: super::ear_physics::AppendageMeshMetrics,
    run_tail_chain: bool,
    run_ear_chains: bool,
}

impl TailState {
    pub fn new(now: Instant) -> Self {
        Self {
            nodes: [Vec3::ZERO; MAX_TAIL_NODES],
            vels: [Vec3::ZERO; MAX_TAIL_NODES],
            prev_root: None,
            last_t: Some(now),
            initialized: false,
            ears: super::ear_physics::EarState::new(now),
            metrics: super::ear_physics::AppendageMeshMetrics::default(),
            run_tail_chain: true,
            run_ear_chains: false,
        }
    }

    pub fn set_appendage_metrics(
        &mut self,
        metrics: super::ear_physics::AppendageMeshMetrics,
        run_tail_chain: bool,
        run_ear_chains: bool,
    ) {
        self.metrics = metrics;
        self.run_tail_chain = run_tail_chain;
        self.run_ear_chains = run_ear_chains;
    }

    pub fn wants_tail(&self) -> bool {
        self.run_tail_chain
    }

    pub fn wants_ears(&self) -> bool {
        self.run_ear_chains
    }

    pub fn reset_tail(&mut self, now: Instant) {
        self.vels = [Vec3::ZERO; MAX_TAIL_NODES];
        self.prev_root = None;
        self.last_t = Some(now);
        self.initialized = false;
    }

    pub fn reset_ears(&mut self, now: Instant) {
        self.ears.reset(now);
    }

    /// Reset velocities and snap cleanly to the next animated pose (e.g. teleport or Poser exit).
    #[allow(dead_code)]
    pub fn reset(&mut self, now: Instant) {
        self.reset_tail(now);
        self.reset_ears(now);
    }

    pub fn build_ear_world_surface_probes(
        &self,
        tail_rig: &TailRig,
        settings: &TailCollisionSettings,
        root: (Vec3, Quat),
        palette: &[[[f32; 4]; 4]],
        out: &mut Vec<super::collider_bank::WorldSurfaceProbe>,
    ) {
        out.clear();
        if let Some(ear_rig) = tail_rig.ears.as_ref() {
            self.ears
                .build_world_surface_probes(ear_rig, &settings.ears, &self.metrics, root, palette, out);
        }
    }

    pub fn step_and_apply_ears(
        &mut self,
        tail_rig: &TailRig,
        settings: &TailCollisionSettings,
        now: Instant,
        root: (Vec3, Quat),
        bank: &AvatarColliderBank,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        if let Some(ear_rig) = tail_rig.ears.as_ref() {
            self.ears
                .step_and_apply(ear_rig, &settings.ears, &self.metrics, now, root, bank, palette);
        }
    }

    /// Probe world surfaces (floor, seats, furniture, nearby walls) along the animated tail chain
    /// and insert them into `bank` in skeleton space.
    /// Build 360-degree Euclidean world-surface probes along all Bento tail joints and virtual tip
    /// (covering both animated target positions and live deflected positions).
    pub fn build_world_surface_probes(
        &self,
        tail_rig: &TailRig,
        settings: &TailCollisionSettings,
        root: (Vec3, Quat),
        palette: &[[[f32; 4]; 4]],
        out: &mut Vec<super::collider_bank::WorldSurfaceProbe>,
    ) {
        out.clear();
        let Some((anim_nodes, _, _)) = sample_animated_chain(tail_rig, palette) else {
            return;
        };
        let n_nodes = tail_rig.node_count();
        let scale = settings.radius_scale.clamp(0.40, 2.20);
        for i in 0..n_nodes {
            let r = (tail_rig.base_radii[i] * scale).max(0.022) + 0.055;
            let anim_w = root.0 + root.1 * anim_nodes[i];
            let core_anim_w = if i == 0 {
                anim_w + root.1 * Vec3::new(0.06, 0.0, 0.04)
            } else {
                root.0 + root.1 * anim_nodes[i - 1]
            };
            if anim_w.is_finite() && core_anim_w.is_finite() {
                out.push(super::collider_bank::WorldSurfaceProbe {
                    center_w: anim_w,
                    core_w: core_anim_w,
                    radius: r,
                    zone: super::collider_bank::TAIL_LOCAL_SURFACE_ZONE,
                });
            }
            if self.initialized {
                let sim_w = root.0 + root.1 * self.nodes[i];
                let core_sim_w = if i == 0 {
                    core_anim_w
                } else {
                    root.0 + root.1 * self.nodes[i - 1]
                };
                if sim_w.is_finite()
                    && core_sim_w.is_finite()
                    && sim_w.distance_squared(anim_w) > 0.03 * 0.03
                    && sim_w.distance_squared(anim_w) < 1.25 * 1.25
                {
                    out.push(super::collider_bank::WorldSurfaceProbe {
                        center_w: sim_w,
                        core_w: core_sim_w,
                        radius: r,
                        zone: super::collider_bank::TAIL_LOCAL_SURFACE_ZONE,
                    });
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn probe_world_surfaces(
        tail_rig: &TailRig,
        root: (Vec3, Quat),
        palette: &[[[f32; 4]; 4]],
        bank: &mut AvatarColliderBank,
        mut world_probe: impl FnMut(Vec3, Vec3, f32, f32) -> Option<(Vec3, Vec3, Vec3)>,
    ) {
        let Some((anim_nodes, _, _)) = sample_animated_chain(tail_rig, palette) else {
            return;
        };
        let n_nodes = tail_rig.node_count();
        let inv_rot = root.1.inverse();
        let sample_indices = [1usize, (n_nodes / 2).max(1), n_nodes - 1];
        for idx in sample_indices {
            if idx >= n_nodes {
                continue;
            }
            let p_world = root.0 + root.1 * anim_nodes[idx];
            if !p_world.is_finite() {
                continue;
            }
            if let Some((hit_p, hit_n, hit_v)) = world_probe(p_world, Vec3::NEG_Z, 0.24, 0.30) {
                let local_p = inv_rot * (hit_p - root.0);
                let local_n = (inv_rot * hit_n).normalize_or_zero();
                let local_v = inv_rot * hit_v;
                if local_n.length_squared() > 0.5 {
                    bank.push_plane_dedup(ContactPlane {
                        point: local_p,
                        normal: local_n,
                        velocity: local_v,
                        zone: 2,
                    });
                }
            }
        }
        // Probe backward behind mTail1 (-X in skeleton space) for chair backrests and walls.
        let back_world = (root.1 * Vec3::NEG_X).normalize_or_zero();
        let base_world = root.0 + root.1 * anim_nodes[0];
        if back_world.length_squared() > 0.5 && base_world.is_finite() {
            if let Some((hit_p, hit_n, hit_v)) = world_probe(base_world, back_world, 0.10, 0.26) {
                let local_p = inv_rot * (hit_p - root.0);
                let local_n = (inv_rot * hit_n).normalize_or_zero();
                let local_v = inv_rot * hit_v;
                if local_n.length_squared() > 0.5 {
                    bank.push_plane_dedup(ContactPlane {
                        point: local_p,
                        normal: local_n,
                        velocity: local_v,
                        zone: 2,
                    });
                }
            }
        }
        if n_nodes >= 3 {
            let tail_dir_skel = (anim_nodes[n_nodes - 1] - anim_nodes[0]).normalize_or_zero();
            if tail_dir_skel.length_squared() > 0.5 {
                let dir_world = (root.1 * tail_dir_skel).normalize_or_zero();
                for idx in [n_nodes / 2, n_nodes - 1] {
                    let p_world = root.0 + root.1 * anim_nodes[idx];
                    if let Some((hit_p, hit_n, hit_v)) = world_probe(p_world, dir_world, 0.14, 0.18) {
                        let local_p = inv_rot * (hit_p - root.0);
                        let local_n = (inv_rot * hit_n).normalize_or_zero();
                        let local_v = inv_rot * hit_v;
                        if local_n.length_squared() > 0.5 {
                            bank.push_plane_dedup(ContactPlane {
                                point: local_p,
                                normal: local_n,
                                velocity: local_v,
                                zone: 2,
                            });
                        }
                    }
                }
            }
        }
    }

    /// Advance the target-tracking Bento tail constraint solver and write solved rotations
    /// directly back into `palette`.
    pub fn step_and_apply(
        &mut self,
        tail_rig: &TailRig,
        settings: &TailCollisionSettings,
        now: Instant,
        root: (Vec3, Quat),
        bank: &AvatarColliderBank,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        let Some((anim_nodes, seg_lens, anim_dirs)) = sample_animated_chain(tail_rig, palette) else {
            return;
        };
        let n_nodes = tail_rig.node_count();
        let n_segs = n_nodes - 1;

        let raw_dt = self
            .last_t
            .replace(now)
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(SUBSTEP_DT);

        let root_jump = self
            .prev_root
            .map(|(p, _)| p.distance(root.0))
            .unwrap_or(0.0);
        let node_jump = if self.initialized {
            self.nodes[0].distance(anim_nodes[0])
        } else {
            0.0
        };
        if !self.initialized || !raw_dt.is_finite() || raw_dt > 0.25 || root_jump > 0.65 || node_jump > 0.35 {
            self.nodes[..n_nodes].copy_from_slice(&anim_nodes[..n_nodes]);
            self.vels = [Vec3::ZERO; MAX_TAIL_NODES];
            self.prev_root = Some(root);
            self.initialized = true;
            solve_constraints(
                &mut self.nodes,
                &anim_nodes,
                &seg_lens,
                &anim_dirs,
                tail_rig,
                settings,
                bank,
                n_nodes,
            );
            apply_solved_chain_to_palette(tail_rig, &self.nodes[..n_nodes], palette);
            return;
        }

        let dt = raw_dt.clamp(1.0 / 240.0, 0.05);

        let mut root_vel_skel = Vec3::ZERO;
        let mut root_ang_skel = Vec3::ZERO;
        if let Some((prev_p, prev_q)) = self.prev_root {
            let inv_q = root.1.inverse();
            let lin = (root.0 - prev_p) / dt;
            root_vel_skel = (inv_q * lin).clamp_length_max(4.5);
            let dq = (prev_q.inverse() * root.1).normalize();
            let (axis, angle) = dq.to_axis_angle();
            let signed_angle = if angle > std::f32::consts::PI {
                angle - std::f32::consts::TAU
            } else {
                angle
            };
            if axis.is_finite() && signed_angle.is_finite() {
                root_ang_skel = (axis * (signed_angle / dt)).clamp_length_max(6.0);
            }
        }
        self.prev_root = Some(root);

        let steps = ((dt / SUBSTEP_DT).ceil() as usize).clamp(1, MAX_SUBSTEPS);
        let h = dt / steps as f32;

        let grav_skel = (root.1.inverse() * Vec3::NEG_Z).normalize_or_zero();
        let inertia_scale = (1.0 - settings.stiffness * 0.72).clamp(0.15, 0.85);
        let base_omega = 10.0 + settings.stiffness * 24.0;
        let damp_ratio = 0.55 + settings.damping * 0.85;

        for _ in 0..steps {
            self.nodes[0] = anim_nodes[0];
            self.vels[0] = Vec3::ZERO;

            for i in 1..n_nodes {
                let frac = i as f32 / n_segs as f32;
                let omega = base_omega * (1.18 - 0.48 * frac);
                let k_spring = omega * omega;
                let c_damp = 2.0 * damp_ratio * omega;

                let rel_root = self.nodes[i] - self.nodes[0];
                let len_freq = if self.metrics.tail.total_length > 0.05 {
                    (0.55 / self.metrics.tail.total_length).sqrt().clamp(0.62, 1.42)
                } else {
                    1.0
                };
                let inertial_acc = (-root_vel_skel - root_ang_skel.cross(rel_root)) * (inertia_scale * 2.4 * frac);
                let grav_acc = grav_skel * ((settings.gravity_drape / len_freq.sqrt()) * 3.8 * frac * frac);

                let spring_acc = (anim_nodes[i] - self.nodes[i]) * (k_spring * len_freq);
                let acc = spring_acc + inertial_acc + grav_acc - self.vels[i] * c_damp;

                let prev_p = self.nodes[i];
                let v_next = (self.vels[i] + acc * h).clamp_length_max(5.5);
                self.nodes[i] = prev_p + v_next * h;
                self.vels[i] = v_next;
            }

            let mut pre_constraint = [Vec3::ZERO; MAX_TAIL_NODES];
            pre_constraint[..n_nodes].copy_from_slice(&self.nodes[..n_nodes]);

            let (hit_normals, hit_pens) = solve_constraints(
                &mut self.nodes,
                &anim_nodes,
                &seg_lens,
                &anim_dirs,
                tail_rig,
                settings,
                bank,
                n_nodes,
            );

            let inv_h = 1.0 / h;
            for i in 1..n_nodes {
                let corr_v = (self.nodes[i] - pre_constraint[i]) * inv_h;
                let mut v = (self.vels[i] + corr_v * 0.65).clamp_length_max(5.0);
                let n = hit_normals[i];
                if n.length_squared() > 0.25 {
                    let vn = v.dot(n);
                    if vn < 0.0 {
                        v -= n * vn;
                    }
                    let vt = v - n * v.dot(n);
                    let friction_rate = 18.0 + (hit_pens[i] * 240.0).min(24.0);
                    v -= vt * (1.0 - (-friction_rate * h).exp());
                }
                self.vels[i] = v;
            }
        }

        apply_solved_chain_to_palette(tail_rig, &self.nodes[..n_nodes], palette);
    }
}

fn sample_animated_chain(
    tail_rig: &TailRig,
    palette: &[[[f32; 4]; 4]],
) -> Option<([Vec3; MAX_TAIL_NODES], [f32; MAX_TAIL_NODES], [Vec3; MAX_TAIL_NODES])> {
    let n_joints = tail_rig.joints.len();
    let n_nodes = tail_rig.node_count();
    if n_joints < 2 || n_nodes > MAX_TAIL_NODES {
        return None;
    }

    let mut nodes = [Vec3::ZERO; MAX_TAIL_NODES];
    for (i, &j) in tail_rig.joints.iter().enumerate() {
        let m = palette.get(j)?;
        let p = Vec3::from_slice(&m[3][..3]);
        if !p.is_finite() {
            return None;
        }
        nodes[i] = p;
    }

    let last_j = tail_rig.joints[n_joints - 1];
    let last_m = Mat4::from_cols_array_2d(palette.get(last_j)?);
    let last_lin = Mat3::from_mat4(last_m);
    let prev_bone_len = (nodes[n_joints - 1] - nodes[n_joints - 2]).length();
    let live_tip_len = if prev_bone_len.is_finite() && prev_bone_len > 1e-3 {
        prev_bone_len.clamp(0.03, 0.45)
    } else {
        tail_rig.tip_rest_len
    };
    let tip_axis_world = (last_lin * tail_rig.tip_local_axis).normalize_or_zero();
    let tip_dir = if tip_axis_world.length_squared() > 0.5 {
        tip_axis_world * live_tip_len
    } else {
        let fallback = (nodes[n_joints - 1] - nodes[n_joints - 2]).normalize_or_zero();
        if fallback.length_squared() > 0.5 {
            fallback * live_tip_len
        } else {
            Vec3::NEG_X * live_tip_len
        }
    };
    nodes[n_joints] = nodes[n_joints - 1] + tip_dir;

    let mut seg_lens = [0.0f32; MAX_TAIL_NODES];
    let mut anim_dirs = [Vec3::NEG_X; MAX_TAIL_NODES];
    for i in 0..(n_nodes - 1) {
        let d = nodes[i + 1] - nodes[i];
        let l = d.length();
        if !l.is_finite() || l < 1e-5 {
            return None;
        }
        seg_lens[i] = l;
        anim_dirs[i] = d / l;
    }

    Some((nodes, seg_lens, anim_dirs))
}

#[allow(clippy::too_many_arguments)]
fn solve_constraints(
    nodes: &mut [Vec3; MAX_TAIL_NODES],
    anim_nodes: &[Vec3; MAX_TAIL_NODES],
    seg_lens: &[f32; MAX_TAIL_NODES],
    anim_dirs: &[Vec3; MAX_TAIL_NODES],
    tail_rig: &TailRig,
    settings: &TailCollisionSettings,
    bank: &AvatarColliderBank,
    n_nodes: usize,
) -> ([Vec3; MAX_TAIL_NODES], [f32; MAX_TAIL_NODES]) {
    let mut hit_normals = [Vec3::ZERO; MAX_TAIL_NODES];
    let mut hit_pens = [0.0f32; MAX_TAIL_NODES];
    let max_rad = settings.max_bend_deg.to_radians();
    let cos_max = max_rad.cos();
    let rad_scale = settings.radius_scale;
    let inc_self = settings.self_body_collision;
    let inc_ext = settings.other_avatar_collision;
    let inc_planes = settings.world_collision;

    for _ in 0..CONSTRAINT_ITERS {
        nodes[0] = anim_nodes[0];

        for i in 1..n_nodes {
            let parent = nodes[i - 1];
            let seg_len = seg_lens[i - 1];

            let mut dir = (nodes[i] - parent).normalize_or_zero();
            if dir.length_squared() < 0.5 {
                dir = anim_dirs[i - 1];
            }

            let ref_dir = if i == 1 {
                anim_dirs[0]
            } else {
                let pd = (nodes[i - 1] - nodes[i - 2]).normalize_or_zero();
                let solved_pd = if pd.length_squared() > 0.5 { pd } else { anim_dirs[i - 2] };
                let parent_swing = if anim_dirs[i - 2].dot(solved_pd) > -0.9995 {
                    Quat::from_rotation_arc(anim_dirs[i - 2], solved_pd)
                } else {
                    Quat::IDENTITY
                };
                let transported = (parent_swing * anim_dirs[i - 1]).normalize_or_zero();
                if transported.length_squared() > 0.5 { transported } else { anim_dirs[i - 1] }
            };
            let dot = dir.dot(ref_dir).clamp(-1.0, 1.0);
            if dot < cos_max {
                let axis = ref_dir.cross(dir);
                let axis = if axis.length_squared() > 1e-8 {
                    axis.normalize()
                } else {
                    let ortho = if ref_dir.z.abs() < 0.9 { Vec3::Z } else { Vec3::Y };
                    ref_dir.cross(ortho).normalize()
                };
                dir = (Quat::from_axis_angle(axis, max_rad) * ref_dir).normalize();
            }

            let mut p = parent + dir * seg_len;

            let r_node = tail_rig.base_radii[i] * rad_scale;
            let res = bank.resolve_sphere(p, r_node, inc_self, inc_ext, inc_planes, 0.55);
            if res.hit {
                p = res.position;
                hit_normals[i] = res.normal;
                hit_pens[i] = hit_pens[i].max(res.max_penetration);
            }

            let mid = parent.lerp(p, 0.5);
            let r_mid = 0.5 * (tail_rig.base_radii[i - 1] + tail_rig.base_radii[i]) * rad_scale;
            let mid_res = bank.resolve_sphere(mid, r_mid, inc_self, inc_ext, inc_planes, 0.55);
            if mid_res.hit {
                let push = mid_res.position - mid;
                p += push * 1.15;
                if hit_normals[i].length_squared() < 0.25 {
                    hit_normals[i] = mid_res.normal;
                }
                hit_pens[i] = hit_pens[i].max(mid_res.max_penetration);
            }

            let final_dir = (p - parent).normalize_or_zero();
            if final_dir.length_squared() > 0.5 {
                nodes[i] = parent + final_dir * seg_len;
            } else {
                nodes[i] = parent + anim_dirs[i - 1] * seg_len;
            }
        }
    }

    (hit_normals, hit_pens)
}

fn apply_solved_chain_to_palette(
    tail_rig: &TailRig,
    solved_nodes: &[Vec3],
    palette: &mut [[[f32; 4]; 4]],
) {
    let n_joints = tail_rig.joints.len();
    if solved_nodes.len() < n_joints + 1 {
        return;
    }

    for i in 0..n_joints {
        let j = tail_rig.joints[i];
        let Some(pivot_m) = palette.get(j) else {
            return;
        };
        let pivot = Vec3::from_slice(&pivot_m[3][..3]);
        if !pivot.is_finite() {
            return;
        }

        let cur_dir = if i + 1 < n_joints {
            let Some(child_m) = palette.get(tail_rig.joints[i + 1]) else {
                return;
            };
            (Vec3::from_slice(&child_m[3][..3]) - pivot).normalize_or_zero()
        } else {
            let lin = Mat3::from_mat4(Mat4::from_cols_array_2d(pivot_m));
            (lin * tail_rig.tip_local_axis).normalize_or_zero()
        };

        let target_dir = (solved_nodes[i + 1] - solved_nodes[i]).normalize_or_zero();
        if cur_dir.length_squared() < 0.5 || target_dir.length_squared() < 0.5 {
            continue;
        }

        let dot = cur_dir.dot(target_dir).clamp(-1.0, 1.0);
        if dot > 0.999995 {
            continue;
        }

        let dq = Quat::from_rotation_arc(cur_dir, target_dir);
        if !dq.is_finite() {
            continue;
        }

        let delta = Mat4::from_translation(pivot) * Mat4::from_quat(dq) * Mat4::from_translation(-pivot);
        for &desc in &tail_rig.descendants_by_joint[i] {
            if let Some(slot) = palette.get_mut(desc) {
                let m = delta * Mat4::from_cols_array_2d(slot);
                *slot = m.to_cols_array_2d();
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

    fn neutral_palette(rig: &Rig) -> Vec<[[f32; 4]; 4]> {
        rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect()
    }

    #[test]
    fn tail_rig_resolves_all_six_bento_tail_joints() {
        let lib = AvatarLibrary::load();
        let tail_rig = TailRig::new(&lib.rig).expect("SL Bento rig should contain mTail1..mTail6");
        assert_eq!(tail_rig.joints.len(), 6);
        assert_eq!(tail_rig.node_count(), 7);
        for &j in &tail_rig.joints {
            assert!(tail_rig.descendants_by_joint[0].contains(&j));
        }
    }

    #[test]
    fn tail_deflects_above_floor_plane_and_preserves_exact_bone_lengths() {
        let lib = AvatarLibrary::load();
        let tail_rig = TailRig::new(&lib.rig).unwrap();
        let mut palette = neutral_palette(&lib.rig);
        let (orig_nodes, orig_lens, _) = sample_animated_chain(&tail_rig, &palette).unwrap();

        let tip_idx = tail_rig.node_count() - 1;
        let min_z = orig_nodes[..=tip_idx].iter().map(|p| p.z).fold(f32::INFINITY, f32::min);
        let plane_z = min_z + 0.04;

        let mut bank = AvatarColliderBank::default();
        bank.push_plane_dedup(ContactPlane {
            point: Vec3::new(orig_nodes[tip_idx].x, 0.0, plane_z),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 2,
        });

        let settings = TailCollisionSettings {
            enabled: true,
            gravity_drape: 0.0,
            ..Default::default()
        };
        let t0 = Instant::now();
        let mut state = TailState::new(t0);
        for step in 0..10 {
            let mut pal = neutral_palette(&lib.rig);
            state.step_and_apply(
                &tail_rig,
                &settings,
                t0 + Duration::from_millis(step * 16),
                (Vec3::ZERO, Quat::IDENTITY),
                &bank,
                &mut pal,
            );
            palette = pal;
        }

        let (solved_nodes, solved_lens, _) = sample_animated_chain(&tail_rig, &palette).unwrap();
        assert!(
            solved_nodes[tip_idx].z > plane_z,
            "tail tip should clear floor plane: got z={}, plane_z={plane_z}",
            solved_nodes[tip_idx].z
        );
        for i in 0..5 {
            assert!(
                (solved_lens[i] - orig_lens[i]).abs() < 1e-3,
                "segment {i} length drifted: orig={}, solved={}",
                orig_lens[i],
                solved_lens[i]
            );
        }
    }

    #[test]
    fn tail_deflects_around_thigh_capsule_without_clipping() {
        let lib = AvatarLibrary::load();
        let tail_rig = TailRig::new(&lib.rig).unwrap();
        let mut palette = neutral_palette(&lib.rig);
        let mid_pos = Vec3::from_slice(&palette[tail_rig.joints[2]][3][..3]);

        let mut bank = AvatarColliderBank::default();
        bank.own_body.thighs[0] = Some(LimbCapsule {
            a: mid_pos + Vec3::new(0.0, 0.01, -0.25),
            b: mid_pos + Vec3::new(0.0, 0.01, 0.25),
            radius_a: 0.075,
            radius_b: 0.075,
            ..Default::default()
        });

        let settings = TailCollisionSettings {
            enabled: true,
            ..Default::default()
        };
        let t0 = Instant::now();
        let mut state = TailState::new(t0);
        state.step_and_apply(
            &tail_rig,
            &settings,
            t0,
            (Vec3::ZERO, Quat::IDENTITY),
            &bank,
            &mut palette,
        );

        let solved_mid = Vec3::from_slice(&palette[tail_rig.joints[2]][3][..3]);
        let (cp, cap_r) = super::super::collider_bank::closest_point_on_capsule(
            solved_mid,
            bank.own_body.thighs[0].as_ref().unwrap(),
        );
        let dist = solved_mid.distance(cp);
        assert!(
            dist >= cap_r + tail_rig.base_radii[2] - 0.008,
            "mTail3 should clear thigh capsule: dist={dist}, min={}",
            cap_r + tail_rig.base_radii[2]
        );
    }

    #[test]
    fn animated_sharp_curl_preserved_when_uncollided() {
        let lib = AvatarLibrary::load();
        let tail_rig = TailRig::new(&lib.rig).unwrap();
        let mut rots = lib.rig.local_rot.clone();
        // Curl each Bento tail joint by 68 deg (> default 52 deg max_bend_deg).
        let curl = Quat::from_rotation_y(68.0_f32.to_radians());
        for &j in &tail_rig.joints[1..] {
            rots[j] = (rots[j] * curl).normalize();
        }
        let curled_palette: Vec<[[f32; 4]; 4]> = lib
            .rig
            .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let (orig_nodes, _, _) = sample_animated_chain(&tail_rig, &curled_palette).unwrap();

        let mut solved_pal = curled_palette.clone();
        let bank = AvatarColliderBank::default();
        let settings = TailCollisionSettings {
            enabled: true,
            gravity_drape: 0.0,
            max_bend_deg: 45.0,
            ..Default::default()
        };
        let t0 = Instant::now();
        let mut state = TailState::new(t0);
        state.step_and_apply(&tail_rig, &settings, t0, (Vec3::ZERO, Quat::IDENTITY), &bank, &mut solved_pal);
        let (solved_nodes, _, _) = sample_animated_chain(&tail_rig, &solved_pal).unwrap();
        for i in 0..tail_rig.node_count() {
            assert!(
                solved_nodes[i].distance(orig_nodes[i]) < 1e-3,
                "node {i} curl altered without collision: orig={:?}, solved={:?}",
                orig_nodes[i],
                solved_nodes[i]
            );
        }
    }

    #[test]
    fn tail_preview_rings_taper_and_scale_with_radius_setting() {
        let lib = AvatarLibrary::load();
        let tail_rig = TailRig::new(&lib.rig).unwrap();
        let pal: Vec<[[f32; 4]; 4]> = lib
            .rig
            .world_with(&lib.rig.local_rot, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let root = (Vec3::new(10.0, 20.0, 30.0), Quat::IDENTITY);
        let base_rings = tail_rig.preview_rings(&pal, root, 1.0);
        assert_eq!(base_rings.len(), 7);
        assert!(base_rings[0].radius > base_rings[6].radius, "tail rings must taper from base to tip");
        let wide_rings = tail_rig.preview_rings(&pal, root, 1.5);
        assert!((wide_rings[0].radius - base_rings[0].radius * 1.5).abs() < 1e-5);
    }

    #[test]
    fn seated_tail_collision_setting_defaults_on_and_roundtrips_json() {
        let s = TailCollisionSettings::default();
        assert!(s.collide_objects_while_sitting);
        let mut off = s.clone();
        off.collide_objects_while_sitting = false;
        let json = serde_json::to_string(&off).unwrap();
        let loaded: TailCollisionSettings = serde_json::from_str(&json).unwrap();
        assert!(!loaded.collide_objects_while_sitting);
    }

    #[test]
    fn teleport_snap_guard_resets_cleanly_without_nan() {
        let lib = AvatarLibrary::load();
        let tail_rig = TailRig::new(&lib.rig).unwrap();
        let bank = AvatarColliderBank::default();
        let settings = TailCollisionSettings {
            enabled: true,
            ..Default::default()
        };
        let t0 = Instant::now();
        let mut state = TailState::new(t0);

        let mut pal1 = neutral_palette(&lib.rig);
        state.step_and_apply(&tail_rig, &settings, t0, (Vec3::ZERO, Quat::IDENTITY), &bank, &mut pal1);

        let mut pal2 = neutral_palette(&lib.rig);
        state.step_and_apply(
            &tail_rig,
            &settings,
            t0 + Duration::from_millis(16),
            (Vec3::new(200.0, 50.0, 30.0), Quat::IDENTITY),
            &bank,
            &mut pal2,
        );

        for &j in &tail_rig.joints {
            for col in &pal2[j] {
                for &v in col {
                    assert!(v.is_finite(), "non-finite palette value after teleport");
                }
            }
        }
    }
}
