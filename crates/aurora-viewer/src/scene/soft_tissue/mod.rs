// Original copyright notices of the data this file derives values from, from
// the Second Life viewer and Firestorm sources (indra/):
//   newview/character/avatar_skeleton.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Client-side soft-tissue physics written by Polyhistor Serpente
// (Copyright (C) 2026 Polyhistor Serpente). LGPL 2.1 code is distributed here
// under GPL-3.0-or-later.
// SPDX-License-Identifier: GPL-3.0-or-later
// See NOTICE.md.

//! Enhanced client-side soft-tissue physics (Tier 1.5 coupled multi-DOF solver
//! with 3D directional contact deformation and Tier 2 canonical modal ROM output).
//!
//! Augments Second Life's worn Physics wearable parameters with rotational and
//! torsional inertia, independent left/right chest dynamics, nonlinear
//! soft-wall stiffening, pendulum tilt, volume-preserving squash-and-stretch,
//! world-space gravity alignment, full-limb analytical capsule collisions
//! (upper arms, forearms, hands, ribcage, bilateral cleavage, and thighs) with
//! directional contact flattening/bulging, underwater damping, and gender-aware
//! anatomical scaling.

use super::anim::Rig;
use super::body_physics::{Behavior, Params, PhysicsRig, STEP};
use glam::{EulerRot, Mat3, Mat4, Quat, Vec3};
use std::time::Instant;

/// Maximum gap (s) before joint tracking restarts cleanly.
const MAX_GAP: f64 = 1.0;
/// Maximum natural frequency squared (rad^2/s^2) for unconditional stability at 120 Hz.
const MAX_OMEGA2: f32 = 3600.0;
/// Minimum natural frequency squared so zero-spring wearables still return smoothly.
const MIN_OMEGA2: f32 = 8.0;
/// Maximum oscillator speed in local meters/sec.
const MAX_LOCAL_VEL: f32 = 10.0;
/// Gravity constant (m/s^2).
const GRAVITY_ACCEL: f32 = 9.81;

mod anticlip;
mod collisions;
mod face;
mod gpu;
mod groin;
mod interact;
pub(crate) mod rig;
mod settings;
mod solver;

pub use interact::{RingPreviewTarget, WorldRing};
pub use rig::{BodyColliders, ContactPlane, LimbCapsule, SoftTissueRig, Zone, extract_world_colliders};

use anticlip::rotate_subtree_in_palette;
use collisions::{resolve_extra_zone_collisions, resolve_zone_collisions};
#[cfg(test)]
use face::build_face_materials;
use face::{face_zone_tuning, sample_face_geometry};
#[cfg(test)]
use groin::{build_groin_materials, groin_pose_elevation, resolve_groin_collisions, step_groin_oscillator};
use rig::{capsule_segment, closest_point_on_segment_t, extract_colliders, groin_segment_closest, joint_world};
use solver::{
    build_extra_materials, build_local_deform_matrix, build_materials, compute_extra_anchors, compute_glute_anchors,
    effective_anchors, effective_gravity_local, extra_zone_geometry, extra_zone_tuning, glute_cheek_offset,
    outer_product, smooth_contact_mat3, smooth_contact_scalar, smooth_contact_vec, soft_bound_vec, static_equilibrium,
    step_zone,
};
pub use settings::*;

/// Active traveling surface wave (from a slap, fast impact, or mouse tap).
#[derive(Clone, Copy, Debug, Default)]
struct ImpactWave {
    hit_skel: Vec3,
    inward_skel: Vec3,
    radius: f32,
    initial_amp: f32,
    age: f32,
    active: bool,
}

#[derive(Clone, Copy, Debug)]
struct ImpactEvent {
    hit_skel: Vec3,
    inward_skel: Vec3,
    rel_vel_skel: Vec3,
    closing_speed: f32,
    radius: f32,
    backing: f32,
}

/// Per-zone solved material properties derived from SL worn parameters + client settings.
#[derive(Clone, Copy, Debug)]
struct ZoneMaterial {
    enabled: bool,
    omega2: Vec3,
    damping_rate: Vec3,
    gain: Vec3,
    drag: f32,
    gravity: f32,
    max_amp: Vec3,
    ref_radius: f32,
    contact_radius: f32,
}

impl Default for ZoneMaterial {
    fn default() -> Self {
        Self {
            enabled: false,
            omega2: Vec3::splat(64.0),
            damping_rate: Vec3::splat(4.0),
            gain: Vec3::ONE,
            drag: 0.15,
            gravity: 0.0,
            max_amp: Vec3::ZERO,
            ref_radius: 0.08,
            contact_radius: 0.054,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ZoneOscillator {
    /// Local displacement (m) in parent bone's orthonormal frame.
    disp: Vec3,
    /// Previous step displacement (for frame-time interpolation).
    prev_disp: Vec3,
    /// Local velocity (m/s) in parent bone's orthonormal frame.
    prev_vel: Vec3,
    vel: Vec3,
    /// Previous tracked anchor velocity (m/s) in world space.
    anchor_vel_world: Vec3,
    /// Smoothed anchor acceleration (m/s^2) in world space.
    anchor_accel_world: Vec3,
    /// Smoothed symmetric directional contact compression tensor `sum(c_k * n_k ⊗ n_k)` in parent frame.
    contact_tensor: Mat3,
    /// Smoothed contact-induced displacement (m) in parent frame (for smooth arm contact entry/exit).
    contact_disp: Vec3,
    /// Per-zone refractory cooldown (s) preventing repeated impact triggers while a limb rests.
    impact_cooldown: f32,
    active: bool,
}

/// Full-body extra soft-tissue zone indices (`0..8`):
/// 0 = LeftThigh, 1 = RightThigh, 2 = LeftFlank, 3 = RightFlank,
/// 4 = LeftUpperArm, 5 = RightUpperArm, 6 = LeftCalf, 7 = RightCalf.
const EXTRA_ZONES: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
struct ExtraZoneGpu {
    pa_skel: Vec3,
    pb_skel: Vec3,
    radius: f32,
    side: f32,
    disp_skel: Vec3,
    squish: f32,
    bias_dir_skel: Vec3,
    parent_rot: Quat,
}

/// Six identity-preserving facial & cartilage zones:
/// `0 = LeftCheek, 1 = RightCheek, 2 = Lips, 3 = Nose, 4 = LeftEar, 5 = RightEar`.
const FACE_ZONES: usize = 6;

#[derive(Clone, Copy, Debug, Default)]
struct FaceGpuZone {
    pa_skel: Vec3,
    pb_skel: Vec3,
    /// Cheek/lip/nose radius or ear segment length (m).
    radius: f32,
    /// Secondary radius (ear cross-section) or lip/cheek contact radius (m).
    contact_r: f32,
    disp_skel: Vec3,
    squish: f32,
    out_dir_skel: Vec3,
    parent_rot: Quat,
}

#[derive(Clone, Copy, Debug)]
struct FaceGpuShields {
    eye_l: Vec3,
    eye_r: Vec3,
    eye_rad: f32,
    skull_c: Vec3,
    skull_r: f32,
    head_fwd: Vec3,
    head_up: Vec3,
    lip_mid: Vec3,
    lip_up: Vec3,
    lip_half_w: f32,
    lip_press: f32,
    lip_puff: f32,
}

impl Default for FaceGpuShields {
    fn default() -> Self {
        Self {
            eye_l: Vec3::ZERO,
            eye_r: Vec3::ZERO,
            eye_rad: 0.025,
            skull_c: Vec3::ZERO,
            skull_r: 0.072,
            head_fwd: Vec3::X,
            head_up: Vec3::Z,
            lip_mid: Vec3::ZERO,
            lip_up: Vec3::Z,
            lip_half_w: 0.024,
            lip_press: 0.0,
            lip_puff: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct FrameSample {
    t: f64,
    parents: [(Vec3, Quat); 2],
    anchors: [Vec3; 4],
    glute_anchors: [Vec3; 2],
    extra_anchors: [Vec3; EXTRA_ZONES],
    extra_rots: [Quat; EXTRA_ZONES],
}

/// Rest mGroin axis from avatar_skeleton.xml (0.004, 0, -0.066).
const GROIN_REST_AXIS: Vec3 = Vec3::new(0.060494, 0.0, -0.998169);

#[derive(Clone, Copy, Debug, Default)]
struct GroinGpuState {
    active: bool,
    base_skel: Vec3,
    tip_skel: Vec3,
    axis_skel: Vec3,
    pelvis_rot: Quat,
    radius: f32,
    length: f32,
    elevation: f32,
    primary_disp_skel: Vec3,
    secondary_disp_skel: Vec3,
    squish: f32,
    joint_idx: u32,
    attach_idx: u32,
}

pub struct SoftTissueState {
    own: bool,
    epoch: Instant,
    zones: [ZoneOscillator; 4],
    /// Independent Left (+Y) and Right (-Y) glute cheek oscillators.
    glutes: [ZoneOscillator; 2],
    /// 8 full-body extra zone oscillators (L/R Thigh, L/R Flank, L/R Upper Arm, L/R Calf).
    extras: [ZoneOscillator; EXTRA_ZONES],
    /// 6 zero-drift facial & cartilage oscillators (L/R Cheek, Lips, Nose, L/R Ear).
    face: [ZoneOscillator; FACE_ZONES],
    face_initialized: bool,
    face_prev_anchors: [Vec3; FACE_ZONES],
    face_step_anchors: [Vec3; FACE_ZONES],
    face_prev_rots: [Quat; FACE_ZONES],
    face_sim_t: f64,
    face_last_t: f64,
    face_alpha: f32,
    face_valid_mask: u32,
    face_gpu: [FaceGpuZone; FACE_ZONES],
    face_preview: [FaceGpuZone; FACE_ZONES],
    face_preview_valid: bool,
    face_prev_squish: [f32; FACE_ZONES],
    face_shields: FaceGpuShields,
    /// Calibrated neutral distance (m) between mFaceLipUpperCenter & mFaceLipLowerCenter for zero-drift lip press.
    lip_neutral_gap: Option<f32>,
    lip_prev_press: f32,
    /// Temporally smoothed skeleton-space anti-clip rotations for [L/R Shoulder, L/R Elbow, L/R Hip, L/R Knee].
    anticlip_rots: [Quat; 8],
    /// Temporally smoothed wrist (0..2) and Bento finger phalanx (2..32) conformity rotations.
    anticlip_hand_rots: [Quat; 32],
    last: Option<FrameSample>,
    step_anchors: [Vec3; 4],
    step_glute_anchors: [Vec3; 2],
    step_extra_anchors: [Vec3; EXTRA_ZONES],
    sim_t: f64,
    alpha: f32,
    /// Most recent skeleton-space limb colliders (also reused by Tier 2 GPU indentation).
    colliders: BodyColliders,
    /// Nearby other avatars' capsules transformed into this avatar's skeleton space.
    external_capsules: Vec<LimbCapsule>,
    /// Nearby world-object / furniture / wall / terrain contact planes in skeleton space.
    world_planes: Vec<ContactPlane>,
    /// Previous own-limb colliders & timestamp for skeleton-space slap/impact velocity.
    prev_own_colliders: Option<BodyColliders>,
    prev_collider_t: Option<f64>,
    /// Post-pose skeleton-space centers, parent orientations, and skin contact radii.
    zone_centers_skel: [Vec3; 4],
    zone_parent_rots: [Quat; 4],
    zone_radii_skel: [f32; 4],
    zone_valid_mask: u32,
    /// Post-pose bilateral cheek centers, radii, and parent-local displacements.
    glute_centers_skel: [Vec3; 2],
    glute_radii_skel: [f32; 2],
    glute_disp_locals: [Vec3; 2],
    glute_valid: bool,
    /// Post-pose full-body extra zone geometry & GPU packing payloads.
    extra_gpu: [ExtraZoneGpu; EXTRA_ZONES],
    extra_valid_mask: u32,
    /// Bitmask (`0..3` classic + `4..11` extra) of zones manually edited in the Poser.
    locked_zones: u32,
    /// True while the Poser owns this avatar's skeleton (disables pose anti-clipping so manual limbs stay untouched).
    in_poser: bool,
    /// Up to 2 simultaneous traveling skin ripples (slaps, hits, or mouse taps).
    waves: [ImpactWave; 2],
    /// 0.0 = dry/in air, 1.0 = fully submerged.
    submersion: f32,
    /// Previous `sim_t` used in `apply_to_palette()` for dt-aware contact micro-jitter smoothing.
    last_apply_sim_t: Option<f64>,
    /// Smoothed extra-zone squish scalars (prevents grazing contact flicker).
    extra_prev_squish: [f32; EXTRA_ZONES],
    groin_primary: ZoneOscillator,
    groin_secondary: ZoneOscillator,
    groin_initialized: bool,
    groin_prev_anchor: Vec3,
    groin_step_anchor: Vec3,
    groin_prev_rot: Quat,
    groin_sim_t: f64,
    groin_last_t: f64,
    groin_alpha: f32,
    groin_prev_squish: f32,
    groin_gpu: GroinGpuState,
    groin_preview: GroinGpuState,
}

impl SoftTissueState {
    pub fn new(now: Instant) -> Self {
        Self {
            own: false,
            epoch: now,
            zones: [ZoneOscillator::default(); 4],
            glutes: [ZoneOscillator::default(); 2],
            extras: [ZoneOscillator::default(); EXTRA_ZONES],
            last: None,
            step_anchors: [Vec3::ZERO; 4],
            step_glute_anchors: [Vec3::ZERO; 2],
            step_extra_anchors: [Vec3::ZERO; EXTRA_ZONES],
            sim_t: 0.0,
            alpha: 1.0,
            colliders: BodyColliders::default(),
            external_capsules: Vec::new(),
            world_planes: Vec::new(),
            prev_own_colliders: None,
            prev_collider_t: None,
            zone_centers_skel: [Vec3::ZERO; 4],
            zone_parent_rots: [Quat::IDENTITY; 4],
            zone_radii_skel: [0.054, 0.054, 0.085, 0.085],
            zone_valid_mask: 0,
            glute_centers_skel: [Vec3::ZERO; 2],
            glute_radii_skel: [0.082, 0.082],
            glute_disp_locals: [Vec3::ZERO; 2],
            glute_valid: false,
            extra_gpu: [ExtraZoneGpu::default(); EXTRA_ZONES],
            extra_valid_mask: 0,
            locked_zones: 0,
            in_poser: false,
            waves: [ImpactWave::default(); 2],
            submersion: 0.0,
            last_apply_sim_t: None,
            extra_prev_squish: [0.0; EXTRA_ZONES],
            face: [ZoneOscillator::default(); FACE_ZONES],
            face_initialized: false,
            face_prev_anchors: [Vec3::ZERO; FACE_ZONES],
            face_step_anchors: [Vec3::ZERO; FACE_ZONES],
            face_prev_rots: [Quat::IDENTITY; FACE_ZONES],
            face_sim_t: 0.0,
            face_last_t: 0.0,
            face_alpha: 1.0,
            face_valid_mask: 0,
            face_gpu: [FaceGpuZone::default(); FACE_ZONES],
            face_preview: [FaceGpuZone::default(); FACE_ZONES],
            face_preview_valid: false,
            face_prev_squish: [0.0; FACE_ZONES],
            face_shields: FaceGpuShields::default(),
            lip_neutral_gap: None,
            lip_prev_press: 0.0,
            anticlip_rots: [Quat::IDENTITY; 8],
            anticlip_hand_rots: [Quat::IDENTITY; 32],
            groin_primary: ZoneOscillator::default(),
            groin_secondary: ZoneOscillator::default(),
            groin_initialized: false,
            groin_prev_anchor: Vec3::ZERO,
            groin_step_anchor: Vec3::ZERO,
            groin_prev_rot: Quat::IDENTITY,
            groin_sim_t: 0.0,
            groin_last_t: 0.0,
            groin_alpha: 1.0,
            groin_prev_squish: 0.0,
            groin_gpu: GroinGpuState::default(),
            groin_preview: GroinGpuState::default(),
        }
    }

    /// Mark zones manually edited by the Poser so physics leaves those bones untouched.
    pub fn set_locked_zones(&mut self, mask: u32) {
        self.locked_zones = mask & 0x7_FFFF;
    }

    pub fn set_in_poser(&mut self, in_poser: bool) {
        self.in_poser = in_poser;
    }

    /// Clear Tier 2 GPU mask and surface ripples when paused (e.g. Poser active without opt-in).
    pub fn clear_gpu_output(&mut self) {
        self.zone_valid_mask = 0;
        self.glute_valid = false;
        self.extra_valid_mask = 0;
        self.face_valid_mask = 0;
        self.groin_gpu.active = false;
        self.waves = [ImpactWave::default(); 2];
    }

    pub fn hold(&mut self) {
        self.last = None;
    }

    pub fn set_own(&mut self, own: bool) {
        self.own = own;
    }

    pub fn is_own(&self) -> bool {
        self.own
    }

    pub fn set_submersion(&mut self, submersion: f32) {
        self.submersion = finite_clamp(submersion, 0.0, 1.0, 0.0);
    }

    #[allow(dead_code)]
    pub fn colliders(&self) -> BodyColliders {
        self.colliders
    }

    #[allow(dead_code)]
    pub fn external_capsules(&self) -> &[LimbCapsule] {
        &self.external_capsules
    }

    #[allow(dead_code)]
    pub fn world_planes(&self) -> &[ContactPlane] {
        &self.world_planes
    }

    /// Advance the 120 Hz soft-tissue solver from the freshly posed skeleton `palette`.
    pub fn update(
        &mut self,
        physics_rig: &PhysicsRig,
        soft_rig: &SoftTissueRig,
        params: &Params,
        settings: &SoftTissueSettings,
        now: Instant,
        root: (Vec3, Quat),
        palette: &[[[f32; 4]; 4]],
    ) {
        let Some(chest) = joint_world(palette, soft_rig.parents[0], root) else {
            return;
        };
        let Some(pelvis) = joint_world(palette, soft_rig.parents[1], root) else {
            return;
        };
        let parents = [chest, pelvis];
        let raw_anchors: [Vec3; 4] = std::array::from_fn(|i| {
            let p_idx = Zone::ALL[i].parent_index();
            joint_world(palette, soft_rig.volumes[i], root)
                .map(|(p, _)| p)
                .unwrap_or(parents[p_idx].0)
        });

        // Extract upper arms, forearms, hands, and thighs in skeleton space + compute velocities.
        let t_now = now.saturating_duration_since(self.epoch).as_secs_f64();
        let mut next_colliders = extract_colliders(
            palette,
            soft_rig,
            settings.collision_clearance,
            settings.arm_collider_scale,
            settings.thigh_collider_scale,
            settings.collider_hinge_trim,
            [
                settings.upper_arms.offset,
                settings.thighs.offset,
                settings.calves.offset,
            ],
        );
        if let (Some(prev_c), Some(prev_t)) = (self.prev_own_colliders, self.prev_collider_t) {
            let dt = (t_now - prev_t) as f32;
            if (0.002..=0.15).contains(&dt) {
                let snap = settings.snap_guard_m;
                let stamp = |cur: &mut [Option<LimbCapsule>], prev: &[Option<LimbCapsule>]| {
                    for (c_opt, p_opt) in cur.iter_mut().zip(prev.iter()) {
                        if let (Some(c), Some(p)) = (c_opt.as_mut(), p_opt.as_ref()) {
                            let da = c.a - p.a;
                            let db = c.b - p.b;
                            if da.length() < snap && db.length() < snap {
                                c.vel_a = (da / dt).clamp_length_max(8.0);
                                c.vel_b = (db / dt).clamp_length_max(8.0);
                            }
                        }
                    }
                };
                stamp(&mut next_colliders.upper, &prev_c.upper);
                stamp(&mut next_colliders.thighs, &prev_c.thighs);
                stamp(&mut next_colliders.calves, &prev_c.calves);
                stamp(std::slice::from_mut(&mut next_colliders.torso), std::slice::from_ref(&prev_c.torso));
                stamp(&mut next_colliders.fingers, &prev_c.fingers);
            }
            if dt > 0.0 {
                let step_dt = dt.clamp(0.0, 0.08);
                for z in &mut self.zones {
                    z.impact_cooldown = (z.impact_cooldown - step_dt).max(0.0);
                }
                for g in &mut self.glutes {
                    g.impact_cooldown = (g.impact_cooldown - step_dt).max(0.0);
                }
                for e in &mut self.extras {
                    e.impact_cooldown = (e.impact_cooldown - step_dt).max(0.0);
                }
                for w in &mut self.waves {
                    if w.active {
                        w.age += step_dt;
                        let cur_amp = w.initial_amp * (-settings.ripple_decay * w.age).exp();
                        if w.age > 1.25 || cur_amp < 0.0002 {
                            w.active = false;
                        }
                    }
                }
            }
        }
        self.prev_own_colliders = Some(next_colliders);
        self.prev_collider_t = Some(t_now);
        self.colliders = if settings.self_collisions {
            next_colliders
        } else {
            BodyColliders::default()
        };

        // Compute effective tracked anchors combining linear parent motion,
        // rotational lever arm, and left/right bilateral independence.
        let anchors = effective_anchors(parents, raw_anchors, settings);
        let glute_anchors = compute_glute_anchors(parents[1], raw_anchors[2], palette, soft_rig, root, settings);
        let (extra_anchors, extra_rots) = compute_extra_anchors(parents[1], palette, soft_rig, root);
        let materials = build_materials(physics_rig, soft_rig, params, settings, self.submersion);
        let extra_materials = build_extra_materials(params.is_male(), settings, self.submersion);

        // Initialize newly activated zones at their static gravity equilibrium
        // so turning physics on never causes a startup jolt.
        for (i, (z, mat)) in self.zones.iter_mut().zip(&materials).enumerate() {
            if !mat.enabled {
                z.active = false;
                z.disp = Vec3::ZERO;
                z.prev_disp = Vec3::ZERO;
                z.vel = Vec3::ZERO;
                z.contact_tensor = Mat3::ZERO;
                z.contact_disp = Vec3::ZERO;
            } else if !z.active {
                let p_rot = parents[Zone::ALL[i].parent_index()].1;
                let g_local = effective_gravity_local(p_rot, mat.gravity, settings, self.submersion);
                let eq = static_equilibrium(g_local, mat.omega2, mat.max_amp, settings.nonlinear_stiffening);
                *z = ZoneOscillator {
                    disp: eq,
                    prev_disp: eq,
                    prev_vel: Vec3::ZERO,
                    vel: Vec3::ZERO,
                    anchor_vel_world: Vec3::ZERO,
                    anchor_accel_world: Vec3::ZERO,
                    contact_tensor: Mat3::ZERO,
                    contact_disp: Vec3::ZERO,
                    impact_cooldown: 0.0,
                    active: true,
                };
            }
        }
        let butt_mat = materials[2];
        for g in &mut self.glutes {
            if !butt_mat.enabled {
                g.active = false;
                g.disp = Vec3::ZERO;
                g.prev_disp = Vec3::ZERO;
                g.vel = Vec3::ZERO;
                g.contact_tensor = Mat3::ZERO;
                g.contact_disp = Vec3::ZERO;
            } else if !g.active {
                let g_local = effective_gravity_local(parents[1].1, butt_mat.gravity, settings, self.submersion);
                let eq = static_equilibrium(g_local, butt_mat.omega2, butt_mat.max_amp, settings.nonlinear_stiffening);
                *g = ZoneOscillator {
                    disp: eq,
                    prev_disp: eq,
                    prev_vel: Vec3::ZERO,
                    vel: Vec3::ZERO,
                    anchor_vel_world: Vec3::ZERO,
                    anchor_accel_world: Vec3::ZERO,
                    contact_tensor: Mat3::ZERO,
                    contact_disp: Vec3::ZERO,
                    impact_cooldown: 0.0,
                    active: true,
                };
            }
        }

        for (ez, (e, mat)) in self.extras.iter_mut().zip(&extra_materials).enumerate() {
            if !mat.enabled {
                e.active = false;
                e.disp = Vec3::ZERO;
                e.prev_disp = Vec3::ZERO;
                e.vel = Vec3::ZERO;
                e.contact_tensor = Mat3::ZERO;
                e.contact_disp = Vec3::ZERO;
            } else if !e.active {
                let g_local = effective_gravity_local(extra_rots[ez], mat.gravity, settings, self.submersion);
                // Hardened static equilibrium for extra zone
                let eq = static_equilibrium(g_local, mat.omega2, mat.max_amp, settings.nonlinear_stiffening);
                *e = ZoneOscillator {
                    disp: eq,
                    prev_disp: eq,
                    prev_vel: Vec3::ZERO,
                    vel: Vec3::ZERO,
                    anchor_vel_world: Vec3::ZERO,
                    anchor_accel_world: Vec3::ZERO,
                    contact_tensor: Mat3::ZERO,
                    contact_disp: Vec3::ZERO,
                    impact_cooldown: 0.0,
                    active: true,
                };
            }
        }

        let t = now.saturating_duration_since(self.epoch).as_secs_f64();
        let sample = FrameSample {
            t,
            parents,
            anchors,
            glute_anchors,
            extra_anchors,
            extra_rots,
        };

        let restart = match &self.last {
            None => true,
            Some(last) => {
                t - last.t > MAX_GAP
                    || last
                        .parents
                        .iter()
                        .zip(&parents)
                        .any(|(a, b)| a.0.distance(b.0) > settings.snap_guard_m || !b.0.is_finite())
                    || last
                        .anchors
                        .iter()
                        .zip(&anchors)
                        .any(|(a, b)| a.distance(*b) > settings.snap_guard_m * 1.5 || !b.is_finite())
                    || last
                        .glute_anchors
                        .iter()
                        .zip(&glute_anchors)
                        .any(|(a, b)| a.distance(*b) > settings.snap_guard_m * 1.5 || !b.is_finite())
            }
        };

        if restart {
            self.restart(sample);
            return;
        }
        let Some(last) = self.last else {
            return;
        };
        if t <= last.t {
            return;
        }

        let h = f64::from(STEP);
        let h_f32 = STEP;
        while self.sim_t + h <= t {
            self.sim_t += h;
            let f = ((self.sim_t - last.t) / (t - last.t)) as f32;
            let step_rot = [last.parents[0].1.slerp(parents[0].1, f), last.parents[1].1.slerp(parents[1].1, f)];
            for i in 0..4 {
                let anchor = last.anchors[i].lerp(anchors[i], f);
                let disp_world = anchor - self.step_anchors[i];
                self.step_anchors[i] = anchor;
                if i == 2 {
                    continue;
                }
                if materials[i].enabled {
                    let zone = Zone::ALL[i];
                    let p_rot = step_rot[zone.parent_index()];
                    step_zone(
                        &mut self.zones[i],
                        zone,
                        &materials[i],
                        settings,
                        self.submersion,
                        p_rot,
                        disp_world,
                        h_f32,
                    );
                }
            }
            for s in 0..2 {
                let g_anchor = last.glute_anchors[s].lerp(glute_anchors[s], f);
                let g_disp = g_anchor - self.step_glute_anchors[s];
                self.step_glute_anchors[s] = g_anchor;
                if butt_mat.enabled {
                    step_zone(
                        &mut self.glutes[s],
                        Zone::Butt,
                        &butt_mat,
                        settings,
                        self.submersion,
                        step_rot[1],
                        g_disp,
                        h_f32,
                    );
                }
            }
            if butt_mat.enabled {
                let b = settings.glute_bridge.clamp(0.0, 1.0);
                let bridge = b * 12.0;
                let damp = b * 1.5;
                let diff_d = self.glutes[1].disp - self.glutes[0].disp;
                let diff_v = self.glutes[1].vel - self.glutes[0].vel;
                let pull = (diff_d * bridge + diff_v * damp) * h_f32;
                self.glutes[0].vel = (self.glutes[0].vel + pull).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
                self.glutes[1].vel = (self.glutes[1].vel - pull).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));

                self.zones[2].prev_disp = 0.5 * (self.glutes[0].prev_disp + self.glutes[1].prev_disp);
                self.zones[2].disp = 0.5 * (self.glutes[0].disp + self.glutes[1].disp);
                self.zones[2].prev_vel = 0.5 * (self.glutes[0].prev_vel + self.glutes[1].prev_vel);
                self.zones[2].vel = 0.5 * (self.glutes[0].vel + self.glutes[1].vel);
                self.zones[2].active = self.glutes[0].active || self.glutes[1].active;
            }
            for ez in 0..EXTRA_ZONES {
                let e_anchor = last.extra_anchors[ez].lerp(extra_anchors[ez], f);
                let e_disp = e_anchor - self.step_extra_anchors[ez];
                self.step_extra_anchors[ez] = e_anchor;
                if extra_materials[ez].enabled {
                    let e_rot = last.extra_rots[ez].slerp(extra_rots[ez], f);
                    step_zone(
                        &mut self.extras[ez],
                        Zone::Belly,
                        &extra_materials[ez],
                        settings,
                        self.submersion,
                        e_rot,
                        e_disp,
                        h_f32,
                    );
                }
            }
        }

        self.step_face_update(soft_rig, settings, &sample, palette, t);
        self.step_groin_update(soft_rig, params.is_male(), settings, &sample, palette, t);
        self.last = Some(sample);
        self.alpha = ((t - self.sim_t) / h).clamp(0.0, 1.0) as f32;
    }

    fn restart(&mut self, sample: FrameSample) {
        self.last = Some(sample);
        self.sim_t = sample.t;
        self.step_anchors = sample.anchors;
        self.step_glute_anchors = sample.glute_anchors;
        self.step_extra_anchors = sample.extra_anchors;
        self.alpha = 1.0;
        self.last_apply_sim_t = None;
        self.extra_prev_squish = [0.0; EXTRA_ZONES];
        self.face_initialized = false;
        self.face_prev_squish = [0.0; FACE_ZONES];
        self.lip_prev_press = 0.0;
        self.anticlip_rots = [Quat::IDENTITY; 8];
        self.anticlip_hand_rots = [Quat::IDENTITY; 32];
        self.groin_initialized = false;
        self.groin_prev_squish = 0.0;
        for g in [&mut self.groin_primary, &mut self.groin_secondary] {
            g.anchor_vel_world = Vec3::ZERO;
            g.anchor_accel_world = Vec3::ZERO;
            g.impact_cooldown = 0.25;
        }
        for fz in &mut self.face {
            fz.anchor_vel_world = Vec3::ZERO;
            fz.anchor_accel_world = Vec3::ZERO;
            fz.impact_cooldown = 0.25;
        }
        for z in &mut self.zones {
            z.anchor_vel_world = Vec3::ZERO;
            z.anchor_accel_world = Vec3::ZERO;
            z.impact_cooldown = 0.25;
        }
        for g in &mut self.glutes {
            g.anchor_vel_world = Vec3::ZERO;
            g.anchor_accel_world = Vec3::ZERO;
            g.impact_cooldown = 0.25;
        }
        for e in &mut self.extras {
            e.anchor_vel_world = Vec3::ZERO;
            e.anchor_accel_world = Vec3::ZERO;
            e.impact_cooldown = 0.25;
        }
    }

    fn interpolated_vel(&self, zone: Zone) -> Vec3 {
        let z = &self.zones[zone as usize];
        if !z.active {
            return Vec3::ZERO;
        }
        z.prev_vel.lerp(z.vel, self.alpha)
    }

    fn interpolated_extra_disp(&self, ez: usize) -> Vec3 {
        let z = &self.extras[ez];
        if !z.active {
            return Vec3::ZERO;
        }
        z.prev_disp.lerp(z.disp, self.alpha)
    }

    fn interpolated_disp(&self, zone: Zone) -> Vec3 {
        let z = &self.zones[zone as usize];
        if !z.active {
            return Vec3::ZERO;
        }
        z.prev_disp.lerp(z.disp, self.alpha)
    }

    fn interpolated_glute_disp(&self, side_idx: usize) -> Vec3 {
        let z = &self.glutes[side_idx];
        if !z.active {
            return Vec3::ZERO;
        }
        z.prev_disp.lerp(z.disp, self.alpha)
    }

    /// Apply Tier 1.5 translation, pendulum tilt, volume-preserving squash-and-stretch,
    /// directional limb-contact flattening/bulging, and bilateral cleavage squish
    /// directly to the posed `palette`.
    pub fn apply_to_palette(
        &mut self,
        rig: &Rig,
        physics_rig: &PhysicsRig,
        soft_rig: &SoftTissueRig,
        params: &Params,
        settings: &SoftTissueSettings,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        let apply_dt = self.last_apply_sim_t.map_or(0.0, |prev| (self.sim_t - prev) as f32);
        if settings.pose_anticlip_enabled && settings.pose_anticlip_strength > 1e-4 && !self.in_poser {
            self.apply_pose_anticlip(rig, soft_rig, settings, palette, apply_dt);
        } else {
            self.anticlip_rots = [Quat::IDENTITY; 8];
            self.anticlip_hand_rots = [Quat::IDENTITY; 32];
        }
        let materials = build_materials(physics_rig, soft_rig, params, settings, self.submersion);

        // Gather rest positions, parent rotations, and shape-scaled radii for all 4 zones.
        let mut parent_rots = [Quat::IDENTITY; 4];
        let mut rest_pos_skel = [Vec3::ZERO; 4];
        let mut zone_radii = [0.08_f32; 4];
        let mut contact_radii = [0.054_f32; 4];
        let mut valid = [false; 4];

        for (i, zone) in Zone::ALL.iter().copied().enumerate() {
            if !self.zones[i].active || !materials[i].enabled || (self.locked_zones & (1u32 << i)) != 0 {
                continue;
            }
            let vol_joint = soft_rig.volumes[i];
            let ref_parent = soft_rig.parents[zone.parent_index()];
            let Some(parent_joint) = rig.parent.get(vol_joint).copied().flatten() else {
                continue;
            };
            if parent_joint >= palette.len() || ref_parent >= palette.len() || vol_joint >= palette.len() {
                continue;
            }
            let (p_scale, _, _) = Mat4::from_cols_array_2d(&palette[parent_joint]).to_scale_rotation_translation();
            let (_, p_rot, _) = Mat4::from_cols_array_2d(&palette[ref_parent]).to_scale_rotation_translation();
            let (v_scale, _, v_pos) = Mat4::from_cols_array_2d(&palette[vol_joint]).to_scale_rotation_translation();
            let rest_s = rig.scale.get(vol_joint).copied().unwrap_or(Vec3::ONE).abs().max(Vec3::splat(1e-3));
            let rel_s = v_scale.abs() / (p_scale.abs().max(Vec3::splat(1e-3)) * rest_s);
            let raw_ratio = (rel_s.x + rel_s.y + rel_s.z) / 3.0;
            let size_ratio = (0.5 + 0.5 * raw_ratio).clamp(0.78, 1.32);
            let zone_crad = match zone {
                Zone::LeftPec | Zone::RightPec => settings.chest.contact_radius_scale,
                Zone::Butt => settings.butt.contact_radius_scale,
                Zone::Belly => settings.belly.contact_radius_scale,
            };

            let p_rot_n = p_rot.normalize();
            let zone_off = match zone {
                Zone::LeftPec => Vec3::new(settings.chest.offset[0], settings.chest.offset[1], settings.chest.offset[2]),
                Zone::RightPec => Vec3::new(settings.chest.offset[0], -settings.chest.offset[1], settings.chest.offset[2]),
                Zone::Butt => Vec3::new(settings.butt.offset[0], 0.0, settings.butt.offset[2]),
                Zone::Belly => Vec3::new(settings.belly.offset[0], settings.belly.offset[1], settings.belly.offset[2]),
            };
            parent_rots[i] = p_rot_n;
            rest_pos_skel[i] = v_pos + p_rot_n * zone_off;
            zone_radii[i] = materials[i].ref_radius * size_ratio;
            contact_radii[i] = materials[i].contact_radius * size_ratio * settings.collision_clearance * zone_crad;
            valid[i] = true;
        }

        // 1. Resolve per-zone limb, ribcage, and midline contacts + detect kinetic impacts/slaps.
        let mut disp_locals = [Vec3::ZERO; 4];
        let mut tensors = [Mat3::ZERO; 4];
        let mut impacts: [Option<ImpactEvent>; 4] = [None; 4];

        for (i, zone) in Zone::ALL.iter().copied().enumerate() {
            if !valid[i] || i == 2 {
                continue;
            }
            let base_disp = self.interpolated_disp(zone);
            let z_cstr = match zone {
                Zone::LeftPec | Zone::RightPec => settings.chest.contact_strength,
                Zone::Butt => settings.butt.contact_strength,
                Zone::Belly => settings.belly.contact_strength,
            };
            if settings.collisions_enabled && z_cstr > 1e-4 {
                let zone_vel_skel = parent_rots[i] * self.zones[i].vel;
                let (pushed, tensor, impact) = resolve_zone_collisions(
                    zone,
                    base_disp,
                    zone_vel_skel,
                    rest_pos_skel[i],
                    parent_rots[i],
                    &self.colliders,
                    &self.external_capsules,
                    &self.world_planes,
                    contact_radii[i],
                    &materials[i],
                    settings,
                );
                let c_scale = z_cstr.min(1.5);
                disp_locals[i] = base_disp + (pushed - base_disp) * c_scale;
                tensors[i] = tensor * c_scale;
                impacts[i] = impact;
            } else {
                disp_locals[i] = base_disp;
                tensors[i] = Mat3::ZERO;
            }
        }

        // 1b. Bilateral Left (+Y) & Right (-Y) glute cheeks: resolve per-cheek collisions
        // and kinetic slaps independently, then drive the shared BUTT bone with their average.
        self.glute_valid = false;
        if valid[2] {
            let p_rot = parent_rots[2];
            let p_rot_m = Mat3::from_quat(p_rot);
            let sr = (zone_radii[2] / materials[2].ref_radius.max(1e-3)).clamp(0.78, 1.32);
            let cheek_r = (contact_radii[2] * 0.94).max(0.072);
            let mut cheek_disp = [Vec3::ZERO; 2];
            let mut cheek_tensor = [Mat3::ZERO; 2];

            for (s, side) in [1.0_f32, -1.0_f32].into_iter().enumerate() {
                let rest_cheek =
                    rest_pos_skel[2] + p_rot * (glute_cheek_offset(side, sr) + Vec3::new(0.0, settings.butt.offset[1] * side, 0.0));
                let base_d = self.interpolated_glute_disp(s);
                let g_cstr = settings.butt.contact_strength;
                let (pushed, tensor, impact) = if settings.collisions_enabled && g_cstr > 1e-4 {
                    let g_vel_skel = p_rot * self.glutes[s].vel;
                    resolve_zone_collisions(
                        Zone::Butt,
                        base_d,
                        g_vel_skel,
                        rest_cheek,
                        p_rot,
                        &self.colliders,
                        &self.external_capsules,
                        &self.world_planes,
                        cheek_r,
                        &materials[2],
                        settings,
                    )
                } else {
                    (base_d, Mat3::ZERO, None)
                };

                let g_scale = g_cstr.min(1.5);
                let raw_c_delta = (pushed - base_d) * g_scale;
                let c_delta = smooth_contact_vec(self.glutes[s].contact_disp, raw_c_delta, apply_dt);
                let tensor = smooth_contact_mat3(self.glutes[s].contact_tensor, tensor * g_scale, apply_dt);
                let pushed = base_d + c_delta;
                if c_delta.length_squared() > 1e-6 {
                    let push_dir = c_delta.normalize();
                    let v_into = self.glutes[s].vel.dot(-push_dir);
                    if v_into > 0.0 {
                        self.glutes[s].vel += push_dir * (v_into * 0.65);
                    }
                }
                if let Some(ev) = impact
                    && settings.impacts_enabled
                    && settings.impact_strength > 1e-4
                    && self.glutes[s].impact_cooldown <= 0.0
                {
                    let excess = (ev.closing_speed - settings.impact_threshold).clamp(0.0, 4.5);
                    if excess > 0.01 {
                        let inv_p = p_rot.inverse();
                        let n_local = (inv_p * ev.inward_skel).normalize_or_zero();
                        let rv_local = inv_p * ev.rel_vel_skel;
                        let tang_local = rv_local - n_local * rv_local.dot(n_local);
                        let kick = (excess * (0.50 + 0.40 * (1.0 - ev.backing)) * settings.impact_strength).min(2.8);
                        let whip = tang_local.clamp_length_max(2.5) * (0.28 * settings.impact_strength);
                        self.glutes[s].vel =
                            (self.glutes[s].vel + n_local * kick + whip).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
                        self.glutes[s].impact_cooldown = 0.14;

                        let wave_amp = (excess * 0.0062 * settings.ripple_strength * (0.75 + 0.50 * ev.backing)).clamp(0.0, 0.024);
                        if wave_amp > 0.0005 {
                            self.push_wave(ev.hit_skel, ev.inward_skel, ev.radius.max(0.055), wave_amp);
                        }
                    }
                }

                self.glutes[s].contact_tensor = tensor;
                self.glutes[s].contact_disp = c_delta;
                cheek_disp[s] = pushed;
                cheek_tensor[s] = tensor;
                self.glute_disp_locals[s] = pushed;
                self.glute_centers_skel[s] = rest_cheek + p_rot_m * pushed;
                self.glute_radii_skel[s] = cheek_r;
            }

            self.glute_valid = true;
            disp_locals[2] = 0.5 * (cheek_disp[0] + cheek_disp[1]);
            tensors[2] = 0.5 * (cheek_tensor[0] + cheek_tensor[1]);
        }

        // 2. Bilateral breast-to-breast soft contact: allow arms to push both breasts
        // genuinely together into cleavage, adding progressive lift + medial squish once
        // they meet (`touch_sep`) and only resisting overlap below `min_sep`.
        if settings.collisions_enabled && valid[0] && valid[1] {
            let p_rot = parent_rots[0];
            let inv_rot = p_rot.inverse();
            let pos_l = rest_pos_skel[0] + p_rot * disp_locals[0];
            let pos_r = rest_pos_skel[1] + p_rot * disp_locals[1];
            let diff = pos_l - pos_r;
            let dist = diff.length();
            let rest_sep = (rest_pos_skel[0] - rest_pos_skel[1]).length();
            let min_sep = (rest_sep * settings.cleavage_closeness).clamp(0.032, 0.140);
            let touch_sep = (rest_sep * (settings.cleavage_closeness + 0.32).min(0.96)).max(min_sep + 0.015);

            if dist < touch_sep && dist > 1e-5 {
                let dir_skel = diff / dist;
                let dir_local = (inv_rot * dir_skel).normalize_or_zero();
                let squeeze = touch_sep - dist;

                // Progressive forward/upward cleavage swell & medial squish as lobes press together.
                let lift_scale = settings.cleavage_lift;
                let lift = Vec3::new(0.22 * squeeze * lift_scale, 0.0, 0.34 * squeeze * lift_scale);
                disp_locals[0] += lift;
                disp_locals[1] += lift;

                let squish_gain = 0.40 + 0.65 * settings.backed_squish_ratio;
                let c = ((squeeze / touch_sep.max(0.05)) * squish_gain * settings.collision_deform).clamp(0.0, 0.32);
                let squish = outer_product(dir_local) * c;
                tensors[0] += squish;
                tensors[1] += squish;

                // Hard overlap guard only once lobes are firmly pressed together.
                if dist < min_sep {
                    let pen = min_sep - dist;
                    let soft = settings.collision_softness;
                    let push_half = 0.5 * pen * (1.0 - 0.30 * soft);
                    disp_locals[0] += dir_local * push_half;
                    disp_locals[1] -= dir_local * push_half;
                }
            }
        }

        // 3. Apply final translation + directional contact squash + inertial tilt/stretch to palette.
        self.zone_valid_mask = 0;
        for (i, zone) in Zone::ALL.iter().copied().enumerate() {
            if !valid[i] {
                continue;
            }
            let vol_joint = soft_rig.volumes[i];
            let parent_rot_m = Mat3::from_quat(parent_rots[i]);
            let base_disp_i = self.interpolated_disp(zone);
            let raw_c_delta = disp_locals[i] - base_disp_i;
            let contact_delta = if i == 2 {
                raw_c_delta
            } else {
                smooth_contact_vec(self.zones[i].contact_disp, raw_c_delta, apply_dt)
            };
            if i != 2 {
                disp_locals[i] = base_disp_i + contact_delta;
                tensors[i] = smooth_contact_mat3(self.zones[i].contact_tensor, tensors[i], apply_dt);
            }

            self.zone_valid_mask |= 1u32 << i;
            self.zone_centers_skel[i] = rest_pos_skel[i] + parent_rot_m * disp_locals[i];
            self.zone_parent_rots[i] = parent_rots[i];
            self.zone_radii_skel[i] = contact_radii[i];

            // Damp inward oscillator velocity when strongly compressed so arms feel solid.
            if contact_delta.length_squared() > 1e-6 {
                let push_dir = contact_delta.normalize();
                let v_into = self.zones[i].vel.dot(-push_dir);
                if v_into > 0.0 {
                    self.zones[i].vel += push_dir * (v_into * 0.65);
                }
            }

            // Kinetic slap / hit impulse & traveling surface ripple transfer.
            if let Some(ev) = impacts[i]
                && settings.impacts_enabled
                && settings.impact_strength > 1e-4
                && self.zones[i].impact_cooldown <= 0.0
            {
                let excess = (ev.closing_speed - settings.impact_threshold).clamp(0.0, 4.5);
                if excess > 0.01 {
                    let inv_p = parent_rots[i].inverse();
                    let n_local = (inv_p * ev.inward_skel).normalize_or_zero();
                    let rv_local = inv_p * ev.rel_vel_skel;
                    let tang_local = rv_local - n_local * rv_local.dot(n_local);
                    let imp_zone_str = match zone {
                        Zone::LeftPec | Zone::RightPec => settings.chest.strength * 0.80,
                        Zone::Butt => settings.butt.strength * 0.60,
                        Zone::Belly => settings.belly.strength,
                    };
                    let imp_drive = (settings.intensity * imp_zone_str).max(0.0);
                    let imp_boost = (0.65 + 0.35 * imp_drive.powf(0.80)).min(2.6);
                    let kick = (excess * (0.45 + 0.40 * (1.0 - ev.backing)) * settings.impact_strength * imp_boost).min(5.5);
                    let whip = tang_local.clamp_length_max(3.5) * (0.28 * settings.impact_strength * imp_boost);
                    self.zones[i].vel =
                        (self.zones[i].vel + n_local * kick + whip).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
                    self.zones[i].impact_cooldown = 0.14;

                    let wave_amp = (excess * 0.0055 * settings.ripple_strength * (0.70 + 0.55 * ev.backing) * (0.75 + 0.25 * imp_boost))
                        .clamp(0.0, 0.038);
                    if wave_amp > 0.0005 {
                        self.push_wave(ev.hit_skel, ev.inward_skel, ev.radius, wave_amp);
                    }
                }
            }

            // Store contact state for smooth follow-through & Tier 2 modal readout.
            self.zones[i].contact_tensor = tensors[i];
            self.zones[i].contact_disp = contact_delta;

            let delta_skel = parent_rot_m * disp_locals[i];
            let deform_parent = build_local_deform_matrix(disp_locals[i], tensors[i], zone, zone_radii[i], settings);
            let deform_skel = parent_rot_m * deform_parent * parent_rot_m.transpose();

            let cur = Mat4::from_cols_array_2d(&palette[vol_joint]);
            let cur_lin = Mat3::from_mat4(cur);
            let new_lin = deform_skel * cur_lin;

            if new_lin.is_finite() && delta_skel.is_finite() {
                palette[vol_joint][0] = [new_lin.x_axis.x, new_lin.x_axis.y, new_lin.x_axis.z, 0.0];
                palette[vol_joint][1] = [new_lin.y_axis.x, new_lin.y_axis.y, new_lin.y_axis.z, 0.0];
                palette[vol_joint][2] = [new_lin.z_axis.x, new_lin.z_axis.y, new_lin.z_axis.z, 0.0];
                palette[vol_joint][3][0] += delta_skel.x;
                palette[vol_joint][3][1] += delta_skel.y;
                palette[vol_joint][3][2] += delta_skel.z;
            }
        }

        // 4. Full-body extra zones (L/R Thigh, L/R Flank, L/R Upper Arm, L/R Calf).
        let extra_materials = build_extra_materials(params.is_male(), settings, self.submersion);
        self.extra_valid_mask = 0;
        let pelvis_rot = palette
            .get(soft_rig.parents[1])
            .map(|m| Mat4::from_cols_array_2d(m).to_scale_rotation_translation().1.normalize())
            .unwrap_or(Quat::IDENTITY);
        let pelvis_pos = palette
            .get(soft_rig.parents[1])
            .map(|m| Vec3::from_slice(&m[3][..3]))
            .unwrap_or(Vec3::ZERO);

        let extra_vols: [Option<usize>; EXTRA_ZONES] = [
            soft_rig.l_upper_leg,
            soft_rig.r_upper_leg,
            soft_rig.left_handle,
            soft_rig.right_handle,
            soft_rig.l_upper_arm,
            soft_rig.r_upper_arm,
            soft_rig.l_lower_leg,
            soft_rig.r_lower_leg,
        ];

        for ez in 0..EXTRA_ZONES {
            if !self.extras[ez].active || !extra_materials[ez].enabled || (self.locked_zones & (1u32 << (4 + ez))) != 0 {
                continue;
            }
            let Some((raw_pa, raw_pb, p_rot, radius, side, bias_dir, _)) =
                extra_zone_geometry(ez, palette, soft_rig, pelvis_pos, pelvis_rot, settings)
            else {
                continue;
            };
            let ex_off = extra_zone_tuning(ez, settings).offset;
            let off_skel = p_rot * Vec3::new(ex_off[0], ex_off[1] * side, ex_off[2]);
            let pa = raw_pa + off_skel;
            let pb = raw_pb + off_skel;
            let rest_center = if ez == 2 || ez == 3 { pa } else { pa.lerp(pb, 0.44) };
            let base_d = self.interpolated_extra_disp(ez);
            let mut pushed = base_d;
            let mut squish = 0.0_f32;
            let mut impact: Option<ImpactEvent> = None;

            let ez_cstr = extra_zone_tuning(ez, settings).contact_strength;
            if settings.collisions_enabled && ez_cstr > 1e-4 {
                let vel_skel = p_rot * self.extras[ez].vel;
                let (p_out, sq_out, imp_out) = resolve_extra_zone_collisions(
                    ez,
                    base_d,
                    vel_skel,
                    rest_center,
                    p_rot,
                    &self.colliders,
                    &self.external_capsules,
                    &self.world_planes,
                    radius,
                    &extra_materials[ez],
                    settings,
                );
                let ez_scale = ez_cstr.min(1.5);
                pushed = base_d + (p_out - base_d) * ez_scale;
                squish = (sq_out * ez_scale).min(1.0);
                impact = imp_out;
            }

            let raw_c_delta = pushed - base_d;
            let c_delta = smooth_contact_vec(self.extras[ez].contact_disp, raw_c_delta, apply_dt);
            let pushed = base_d + c_delta;
            let squish = smooth_contact_scalar(self.extra_prev_squish[ez], squish, apply_dt);
            self.extra_prev_squish[ez] = squish;
            if c_delta.length_squared() > 1e-6 {
                let push_dir = c_delta.normalize();
                let v_into = self.extras[ez].vel.dot(-push_dir);
                if v_into > 0.0 {
                    self.extras[ez].vel += push_dir * (v_into * 0.65);
                }
            }
            if let Some(ev) = impact
                && settings.impacts_enabled
                && settings.impact_strength > 1e-4
                && self.extras[ez].impact_cooldown <= 0.0
            {
                let excess = (ev.closing_speed - settings.impact_threshold).clamp(0.0, 4.5);
                if excess > 0.01 {
                    let inv_p = p_rot.inverse();
                    let n_local = (inv_p * ev.inward_skel).normalize_or_zero();
                    let tuning = extra_zone_tuning(ez, settings);
                    let drive = (settings.intensity * tuning.strength).max(0.0);
                    let boost = (0.65 + 0.35 * drive.powf(0.80)).min(2.6);
                    let kick = (excess * 0.45 * settings.impact_strength * boost).min(4.5);
                    self.extras[ez].vel =
                        (self.extras[ez].vel + n_local * kick).clamp(Vec3::splat(-MAX_LOCAL_VEL), Vec3::splat(MAX_LOCAL_VEL));
                    self.extras[ez].impact_cooldown = 0.14;
                    let wave_amp = (excess * 0.0048 * settings.ripple_strength * (0.75 + 0.25 * boost)).clamp(0.0, 0.032);
                    if wave_amp > 0.0005 {
                        self.push_wave(ev.hit_skel, ev.inward_skel, ev.radius.max(0.05), wave_amp);
                    }
                }
            }

            self.extras[ez].contact_disp = c_delta;
            let disp_skel = p_rot * pushed;
            self.extra_gpu[ez] = ExtraZoneGpu {
                pa_skel: pa,
                pb_skel: pb,
                radius,
                side,
                disp_skel,
                squish,
                bias_dir_skel: bias_dir,
                parent_rot: p_rot,
            };
            self.extra_valid_mask |= 1u32 << ez;

            // In EnhancedBone (Tier 1) mode, gently drive fitted-mesh volume bones at 35%
            // so limb joints never drift; Tier 2 ModalRom drives 100% via joint-locked WGSL.
            if settings.tier == SoftTissueTier::EnhancedBone
                && let Some(vj) = extra_vols[ez]
                && vj < palette.len()
                && disp_skel.is_finite()
            {
                let d_bone = disp_skel.clamp_length_max(radius * 0.30) * 0.18;
                palette[vj][3][0] += d_bone.x;
                palette[vj][3][1] += d_bone.y;
                palette[vj][3][2] += d_bone.z;
            }
        }
        self.apply_face_zones(soft_rig, settings, palette, apply_dt);
        self.apply_groin_zone(rig, soft_rig, params.is_male(), settings, palette, apply_dt);
        self.last_apply_sim_t = Some(self.sim_t);
    }

    /// Diagnostic offsets in parent-local meters (useful for tests and debug logging).
    pub fn zone_displacements(&self) -> [Vec3; 4] {
        std::array::from_fn(|i| self.interpolated_disp(Zone::ALL[i]) + self.zones[i].contact_disp)
    }
}

#[cfg(test)]
mod tests;
