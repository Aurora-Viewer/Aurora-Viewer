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
use serde::{Deserialize, Serialize};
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

/// Which avatars receive enhanced soft-tissue physics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftTissueScope {
    /// Use Aurora's standard SL-compatible 1D spring solver.
    #[default]
    Off,
    /// Apply enhanced physics only to our own avatar (and preview copies).
    SelfOnly,
    /// Apply enhanced physics to our avatar and nearby non-impostor avatars.
    AllAvatars,
}

#[allow(dead_code)]
impl SoftTissueScope {
    pub fn as_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::SelfOnly => 1,
            Self::AllAvatars => 2,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::SelfOnly,
            2 => Self::AllAvatars,
            _ => Self::Off,
        }
    }
}

/// Deformation fidelity tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftTissueTier {
    /// Tier 1 / 1.5: Coupled 3-DOF translation, pendulum tilt, volume-preserving squash/stretch,
    /// and directional limb-contact deformation.
    #[default]
    EnhancedBone,
    /// Tier 2: Adds canonical WGSL modal ROM + per-vertex GPU capsule indentation.
    ModalRom,
}

#[allow(dead_code)]
impl SoftTissueTier {
    pub fn as_index(self) -> usize {
        match self {
            Self::EnhancedBone => 0,
            Self::ModalRom => 1,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::ModalRom,
            _ => Self::EnhancedBone,
        }
    }
}

/// One-click client-side tuning presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftTissuePreset {
    Custom,
    SlFaithfulPlus,
    #[default]
    Natural,
    Athletic,
    Soft,
    Structured,
}

/// Per-zone client-side multiplier overrides.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneTuning {
    pub enabled: bool,
    pub strength: f32,
    pub stiffness: f32,
    pub damping: f32,
    /// Independent per-zone skin contact radius multiplier (dial per body proportion).
    pub contact_radius_scale: f32,
    /// Parent-bone local [forward, out (auto-mirrored), up] offset in meters (-0.08..=0.08).
    #[serde(default)]
    pub offset: [f32; 3],
}

impl Default for ZoneTuning {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: 1.0,
            stiffness: 1.0,
            damping: 1.0,
            contact_radius_scale: 1.0,
            offset: [0.0; 3],
        }
    }
}

impl ZoneTuning {
    fn sanitize(&mut self) {
        self.strength = finite_clamp(self.strength, 0.0, 4.0, 1.0);
        self.stiffness = finite_clamp(self.stiffness, 0.2, 4.0, 1.0);
        self.damping = finite_clamp(self.damping, 0.2, 4.0, 1.0);
        self.contact_radius_scale = finite_clamp(self.contact_radius_scale, 0.5, 1.6, 1.0);
        self.offset[0] = finite_clamp(self.offset[0], -0.08, 0.08, 0.0);
        self.offset[1] = finite_clamp(self.offset[1], -0.08, 0.08, 0.0);
        self.offset[2] = finite_clamp(self.offset[2], -0.08, 0.08, 0.0);
    }
}

/// Client-side soft-tissue augmentation settings persisted in `settings.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoftTissueSettings {
    pub scope: SoftTissueScope,
    /// Opt-in: keep enhanced soft-tissue physics active while posing in the Poser (off by default).
    pub active_in_poser: bool,
    pub tier: SoftTissueTier,
    pub preset: SoftTissuePreset,
    /// Maximum nearby non-impostor avatars simulated in `AllAvatars` mode.
    pub max_avatars: u32,
    /// Distance cutoff (m) for nearby avatars in `AllAvatars` mode.
    pub max_distance: f32,
    /// Apply subtle gender-aware baseline physics to avatars wearing no SL physics layer.
    /// Self-only unworn fallback (never applies to other avatars).
    pub fallback_unworn: bool,
    /// Opt-in: apply extra body and face zones to nearby avatars wearing a physics layer.
    pub others_extra_zones: bool,

    // Dynamics & Inertia
    pub intensity: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub mass_scale: f32,
    pub rotational_inertia: f32,
    pub bilateral_independence: f32,
    pub cross_axis_coupling: f32,
    pub nonlinear_stiffening: f32,
    pub snap_guard_m: f32,

    // Volume, Gravity & Environment
    pub pendulum_tilt: f32,
    pub squash_stretch: f32,
    pub poisson_ratio: f32,
    pub world_gravity_alignment: bool,
    pub gravity_scale: f32,
    pub rest_sag_compensation: f32,
    pub underwater_damping: f32,

    // Collisions & Garment Support
    pub collisions_enabled: bool,
    /// Collide against your own arms, hands, fingertips, and thighs.
    pub self_collisions: bool,
    /// Opt-in pose-space limb anti-clipping (nudges limbs out of inner bone cores before flesh squish).
    pub pose_anticlip_enabled: bool,
    /// How strongly pose anti-clipping pushes limbs out of inner bone cores (0.0..=1.5).
    pub pose_anticlip_strength: f32,
    /// Fraction of contact radius treated as the rigid inner core (0.40..=0.90; lower leaves more flesh squish).
    pub pose_anticlip_margin: f32,
    /// Collide against other nearby avatars' hands, arms, torso, and head.
    pub other_avatar_collisions: bool,
    /// Collide against solid world objects, furniture, walls, and terrain.
    pub world_collisions: bool,
    pub collision_softness: f32,
    /// Strength of directional flattening + perpendicular bulge under limb/cleavage contact.
    pub collision_deform: f32,
    /// Cohesive push ratio when pressed toward an unconstrained/free direction (e.g. side of breast).
    pub free_push_ratio: f32,
    /// Compression/flattening ratio when pressed against rigid body backing (ribcage, pelvis, spine).
    pub backed_squish_ratio: f32,
    /// Minimum bilateral breast separation as a fraction of rest spacing (lower = closer cleavage).
    pub cleavage_closeness: f32,
    /// Upward/forward cleavage swell multiplier when breasts press together.
    pub cleavage_lift: f32,
    /// Global multiplier on collider clearances (dial for slender vs. fuller mesh bodies).
    pub collision_clearance: f32,
    /// Independent thickness multiplier for upper arms, forearms, and hands.
    pub arm_collider_scale: f32,
    /// Independent thickness multiplier for thighs (seated butt/belly contact).
    pub thigh_collider_scale: f32,
    /// Tier 2 per-vertex GPU local indentation strength (0 = off, 1 = natural).
    pub gpu_indentation: f32,
    /// Tier 2 per-vertex displaced flesh rim bulge around pressing contacts.
    pub gpu_rim_bulge: f32,
    /// Tier 2 canonical FEM modal ROM contour deformation strength (droop, apex lag, bulge, sway).
    pub modal_strength: f32,
    /// 0 = bare/as-worn, 0.4 = light, 0.7 = supportive, 1.0 = structured garment.
    pub support_compression: f32,

    // Kinetic Impacts, Slaps & Interactive Pass-Through Mouse Tap
    /// Left-clicking skin fires a local tap impulse & ripple without blocking normal clicks/scripts.
    pub mouse_tap_enabled: bool,
    pub tap_strength: f32,
    pub tap_radius: f32,
    /// Allow pass-through mouse clicks to tap cheeks, lips, nose, and ears.
    pub face_tap_enabled: bool,
    /// Independent tap kick and ripple strength multiplier for facial zones.
    pub face_tap_strength: f32,
    /// Transfer kinetic velocity & surface ripples when fast hands, limbs, or objects strike skin.
    pub impacts_enabled: bool,
    pub impact_strength: f32,
    /// Minimum closing speed (m/s) required to trigger a kinetic slap/impact impulse.
    pub impact_threshold: f32,
    /// Tier 2 traveling surface wave amplitude multiplier.
    pub ripple_strength: f32,
    /// Tier 2 surface wave exponential decay rate (1/s).
    pub ripple_decay: f32,

    // Gender & Per-Zone Tuning
    pub chest: ZoneTuning,
    pub butt: ZoneTuning,
    pub belly: ZoneTuning,
    pub thighs: ZoneTuning,
    pub hips: ZoneTuning,
    pub upper_arms: ZoneTuning,
    pub calves: ZoneTuning,
    // Identity-preserving facial & cartilage zones (zero rest drift, strict eye/teeth shields)
    pub face_enabled: bool,
    /// Multiplier on the 3D orbital exclusion sphere around both eyes (raise for stylized/large-eyed heads).
    pub face_eye_shield_scale: f32,
    pub cheeks: ZoneTuning,
    pub lips: ZoneTuning,
    /// Allow upper & lower lips (and avatar-to-avatar lips) to press and cushion smoothly against each other.
    pub lip_press_enabled: bool,
    /// Flattening and soft rim spread multiplier when lips press together.
    pub lip_press_strength: f32,
    /// Closure sensitivity for thinner vs. fuller sculpted mesh lips (0 = tighter seal, 1 = fuller cushion).
    pub lip_press_margin: f32,
    pub nose: ZoneTuning,
    /// Cantilevered elastic ear cartilage (off by default; adapts to human & long elven/fantasy ears).
    pub ears: ZoneTuning,
    /// Subtle pectoral muscle inertia for male avatar shapes (0 = off).
    pub male_pec_inertia: f32,
    /// Stiffness multiplier applied on male avatar shapes.
    pub male_stiffness_scale: f32,
    /// Amplitude multiplier applied on male avatar shapes.
    pub male_amplitude_scale: f32,
    /// Opt-in self-only male mGroin physics (off by default, never affects others).
    pub groin: ZoneTuning,
    /// Fit length multiplier for the mGroin capsule.
    pub groin_length_scale: f32,
    /// Pose-driven cantilever stiffening when mGroin is angled forward or upward.
    pub groin_pose_stiffness: f32,
    /// Secondary lower-base pendulum sway and droop multiplier.
    pub groin_base_pendulum: f32,
    /// Inter-cheek coupling across the midline (0 = independent, 1 = move together).
    pub glute_bridge: f32,
}

impl Default for SoftTissueSettings {
    fn default() -> Self {
        Self {
            scope: SoftTissueScope::Off,
            active_in_poser: false,
            tier: SoftTissueTier::EnhancedBone,
            preset: SoftTissuePreset::Natural,
            max_avatars: 16,
            max_distance: 24.0,
            fallback_unworn: false,
            others_extra_zones: false,
            intensity: 1.0,
            stiffness: 1.0,
            damping: 1.0,
            mass_scale: 1.0,
            rotational_inertia: 1.0,
            bilateral_independence: 0.85,
            cross_axis_coupling: 0.35,
            nonlinear_stiffening: 1.5,
            snap_guard_m: 0.45,
            pendulum_tilt: 0.75,
            squash_stretch: 0.65,
            poisson_ratio: 0.42,
            world_gravity_alignment: true,
            gravity_scale: 1.0,
            rest_sag_compensation: 0.55,
            underwater_damping: 1.0,
            collisions_enabled: true,
            other_avatar_collisions: true,
            world_collisions: true,
            collision_softness: 0.45,
            self_collisions: true,
            pose_anticlip_enabled: false,
            pose_anticlip_strength: 1.0,
            pose_anticlip_margin: 0.60,
            collision_deform: 1.0,
            free_push_ratio: 0.86,
            backed_squish_ratio: 0.54,
            cleavage_closeness: 0.52,
            cleavage_lift: 1.0,
            collision_clearance: 1.0,
            arm_collider_scale: 1.0,
            thigh_collider_scale: 1.0,
            gpu_indentation: 1.0,
            gpu_rim_bulge: 1.20,
            modal_strength: 1.0,
            support_compression: 0.0,
            mouse_tap_enabled: true,
            tap_strength: 1.0,
            tap_radius: 0.065,
            face_tap_enabled: true,
            face_tap_strength: 1.0,
            impacts_enabled: true,
            impact_strength: 1.0,
            impact_threshold: 0.45,
            ripple_strength: 1.0,
            ripple_decay: 6.5,
            chest: ZoneTuning::default(),
            butt: ZoneTuning::default(),
            belly: ZoneTuning::default(),
            thighs: ZoneTuning::default(),
            hips: ZoneTuning::default(),
            upper_arms: ZoneTuning::default(),
            calves: ZoneTuning::default(),
            face_enabled: true,
            face_eye_shield_scale: 1.0,
            cheeks: ZoneTuning::default(),
            lips: ZoneTuning::default(),
            lip_press_enabled: true,
            lip_press_strength: 1.0,
            lip_press_margin: 0.50,
            nose: ZoneTuning::default(),
            ears: ZoneTuning {
                enabled: false,
                ..ZoneTuning::default()
            },
            male_pec_inertia: 0.15,
            male_stiffness_scale: 1.65,
            male_amplitude_scale: 0.65,
            groin: ZoneTuning {
                enabled: false,
                ..ZoneTuning::default()
            },
            groin_length_scale: 1.0,
            groin_pose_stiffness: 1.0,
            groin_base_pendulum: 1.0,
            glute_bridge: 0.25,
        }
    }
}

impl SoftTissueSettings {
    /// Copy mesh-body/head Fit calibration (radii, collider scales, eye shield, core clearance, and X/Y/Z offsets).
    pub fn copy_fit_from(&mut self, src: &Self) {
        self.collision_clearance = src.collision_clearance;
        self.arm_collider_scale = src.arm_collider_scale;
        self.thigh_collider_scale = src.thigh_collider_scale;
        self.pose_anticlip_margin = src.pose_anticlip_margin;
        self.face_eye_shield_scale = src.face_eye_shield_scale;
        self.groin_length_scale = src.groin_length_scale;
        for (dst, s) in [
            (&mut self.chest, &src.chest),
            (&mut self.butt, &src.butt),
            (&mut self.belly, &src.belly),
            (&mut self.thighs, &src.thighs),
            (&mut self.hips, &src.hips),
            (&mut self.upper_arms, &src.upper_arms),
            (&mut self.calves, &src.calves),
            (&mut self.cheeks, &src.cheeks),
            (&mut self.lips, &src.lips),
            (&mut self.nose, &src.nose),
            (&mut self.ears, &src.ears),
            (&mut self.groin, &src.groin),
        ] {
            dst.contact_radius_scale = s.contact_radius_scale;
            dst.offset = s.offset;
        }
    }

    /// Restore default Fit calibration without altering feel/preset settings.
    pub fn reset_fit(&mut self) {
        let defaults = Self::default();
        self.copy_fit_from(&defaults);
        self.sanitize();
    }

    pub fn apply_preset(&mut self, preset: SoftTissuePreset) {
        let prev_fit = self.clone();
        let keep_scope = self.scope;
        let keep_poser = self.active_in_poser;
        let keep_tier = self.tier;
        let keep_max_avatars = self.max_avatars;
        let keep_max_distance = self.max_distance;
        let keep_fallback = (self.fallback_unworn, self.others_extra_zones);
        let keep_anticlip = (self.pose_anticlip_enabled, self.pose_anticlip_strength, self.pose_anticlip_margin);
        let keep_face_toggles = (
            self.face_enabled,
            self.face_eye_shield_scale,
            self.cheeks.enabled,
            self.lips.enabled,
            self.lip_press_enabled,
            self.nose.enabled,
            self.ears.enabled,
            self.groin.enabled,
        );

        *self = Self::default();
        self.scope = keep_scope;
        self.active_in_poser = keep_poser;
        self.tier = keep_tier;
        self.max_avatars = keep_max_avatars;
        self.max_distance = keep_max_distance;
        (self.fallback_unworn, self.others_extra_zones) = keep_fallback;
        (
            self.face_enabled,
            self.face_eye_shield_scale,
            self.cheeks.enabled,
            self.lips.enabled,
            self.lip_press_enabled,
            self.nose.enabled,
            self.ears.enabled,
            self.groin.enabled,
        ) = keep_face_toggles;
        (self.pose_anticlip_enabled, self.pose_anticlip_strength, self.pose_anticlip_margin) = keep_anticlip;
        self.copy_fit_from(&prev_fit);
        self.preset = preset;

        match preset {
            SoftTissuePreset::Custom | SoftTissuePreset::Natural => {}
            SoftTissuePreset::SlFaithfulPlus => {
                self.rotational_inertia = 0.45;
                self.bilateral_independence = 0.35;
                self.cross_axis_coupling = 0.15;
                self.pendulum_tilt = 0.35;
                self.squash_stretch = 0.3;
                self.collision_deform = 0.55;
                self.rest_sag_compensation = 0.75;
                self.support_compression = 0.0;
            }
            SoftTissuePreset::Athletic => {
                self.intensity = 0.80;
                self.stiffness = 1.45;
                self.damping = 1.20;
                self.pendulum_tilt = 0.45;
                self.squash_stretch = 0.45;
                self.collision_deform = 0.7;
                self.free_push_ratio = 0.90;
                self.backed_squish_ratio = 0.40;
                self.gpu_rim_bulge = 0.85;
                self.rest_sag_compensation = 0.8;
                self.support_compression = 0.45;
            }
            SoftTissuePreset::Soft => {
                self.intensity = 1.35;
                self.stiffness = 0.75;
                self.damping = 0.72;
                self.mass_scale = 1.18;
                self.rotational_inertia = 1.2;
                self.bilateral_independence = 0.95;
                self.cross_axis_coupling = 0.45;
                self.pendulum_tilt = 1.05;
                self.squash_stretch = 0.9;
                self.collision_deform = 1.3;
                self.free_push_ratio = 0.78;
                self.backed_squish_ratio = 0.64;
                self.cleavage_lift = 1.25;
                self.gpu_rim_bulge = 1.50;
                self.rest_sag_compensation = 0.35;
                self.support_compression = 0.0;
            }
            SoftTissuePreset::Structured => {
                self.intensity = 0.50;
                self.stiffness = 1.90;
                self.damping = 1.45;
                self.pendulum_tilt = 0.2;
                self.squash_stretch = 0.25;
                self.collision_deform = 0.35;
                self.free_push_ratio = 0.94;
                self.backed_squish_ratio = 0.25;
                self.cleavage_lift = 0.55;
                self.gpu_rim_bulge = 0.45;
                self.rest_sag_compensation = 0.9;
                self.support_compression = 0.85;
            }
        }
        self.sanitize();
    }

    pub const MAX_DISTANCE_RANGE: std::ops::RangeInclusive<f32> = 4.0..=64.0;
    pub const COLLISION_SOFTNESS_RANGE: std::ops::RangeInclusive<f32> = 0.1..=1.0;

    pub fn sanitize(&mut self) {
        self.max_avatars = self.max_avatars.clamp(1, 64);
        self.max_distance = finite_clamp(
            self.max_distance,
            *Self::MAX_DISTANCE_RANGE.start(),
            *Self::MAX_DISTANCE_RANGE.end(),
            24.0,
        );
        self.intensity = finite_clamp(self.intensity, 0.0, 3.0, 1.0);
        self.stiffness = finite_clamp(self.stiffness, 0.2, 3.0, 1.0);
        self.damping = finite_clamp(self.damping, 0.2, 3.0, 1.0);
        self.mass_scale = finite_clamp(self.mass_scale, 0.25, 3.0, 1.0);
        self.rotational_inertia = finite_clamp(self.rotational_inertia, 0.0, 2.0, 1.0);
        self.bilateral_independence = finite_clamp(self.bilateral_independence, 0.0, 1.0, 0.85);
        self.cross_axis_coupling = finite_clamp(self.cross_axis_coupling, 0.0, 1.0, 0.35);
        self.nonlinear_stiffening = finite_clamp(self.nonlinear_stiffening, 0.0, 4.0, 1.5);
        self.snap_guard_m = finite_clamp(self.snap_guard_m, 0.15, 2.0, 0.45);
        self.pendulum_tilt = finite_clamp(self.pendulum_tilt, 0.0, 2.0, 0.75);
        self.squash_stretch = finite_clamp(self.squash_stretch, 0.0, 1.5, 0.65);
        self.poisson_ratio = finite_clamp(self.poisson_ratio, 0.0, 0.48, 0.42);
        self.gravity_scale = finite_clamp(self.gravity_scale, 0.0, 2.0, 1.0);
        self.rest_sag_compensation = finite_clamp(self.rest_sag_compensation, 0.0, 1.0, 0.55);
        self.underwater_damping = finite_clamp(self.underwater_damping, 0.0, 2.0, 1.0);
        self.cheeks.sanitize();
        self.lips.sanitize();
        self.lip_press_strength = finite_clamp(self.lip_press_strength, 0.0, 4.0, 1.0);
        self.lip_press_margin = finite_clamp(self.lip_press_margin, 0.0, 1.0, 0.50);
        self.face_tap_strength = finite_clamp(self.face_tap_strength, 0.10, 4.0, 1.0);
        self.face_eye_shield_scale = finite_clamp(self.face_eye_shield_scale, 0.70, 1.60, 1.0);
        self.pose_anticlip_strength = finite_clamp(self.pose_anticlip_strength, 0.0, 1.5, 1.0);
        self.pose_anticlip_margin = finite_clamp(self.pose_anticlip_margin, 0.40, 0.90, 0.60);
        self.nose.sanitize();
        self.ears.sanitize();
        self.collision_softness = finite_clamp(
            self.collision_softness,
            *Self::COLLISION_SOFTNESS_RANGE.start(),
            *Self::COLLISION_SOFTNESS_RANGE.end(),
            0.45,
        );
        self.collision_deform = finite_clamp(self.collision_deform, 0.0, 2.0, 1.0);
        self.free_push_ratio = finite_clamp(self.free_push_ratio, 0.40, 0.98, 0.86);
        self.backed_squish_ratio = finite_clamp(self.backed_squish_ratio, 0.15, 0.85, 0.54);
        self.cleavage_closeness = finite_clamp(self.cleavage_closeness, 0.35, 0.95, 0.52);
        self.cleavage_lift = finite_clamp(self.cleavage_lift, 0.0, 2.0, 1.0);
        self.collision_clearance = finite_clamp(self.collision_clearance, 0.35, 1.6, 1.0);
        self.arm_collider_scale = finite_clamp(self.arm_collider_scale, 0.50, 1.60, 1.0);
        self.thigh_collider_scale = finite_clamp(self.thigh_collider_scale, 0.50, 1.60, 1.0);
        self.gpu_indentation = finite_clamp(self.gpu_indentation, 0.0, 2.0, 1.0);
        self.gpu_rim_bulge = finite_clamp(self.gpu_rim_bulge, 0.0, 2.5, 1.20);
        self.modal_strength = finite_clamp(self.modal_strength, 0.0, 3.0, 1.0);
        self.support_compression = finite_clamp(self.support_compression, 0.0, 1.0, 0.0);
        self.tap_strength = finite_clamp(self.tap_strength, 0.10, 4.0, 1.0);
        self.tap_radius = finite_clamp(self.tap_radius, 0.025, 0.14, 0.065);
        self.impact_strength = finite_clamp(self.impact_strength, 0.0, 4.0, 1.0);
        self.impact_threshold = finite_clamp(self.impact_threshold, 0.15, 2.0, 0.45);
        self.ripple_strength = finite_clamp(self.ripple_strength, 0.0, 3.50, 1.0);
        self.ripple_decay = finite_clamp(self.ripple_decay, 2.0, 14.0, 6.5);
        self.chest.sanitize();
        self.butt.sanitize();
        self.belly.sanitize();
        self.thighs.sanitize();
        self.hips.sanitize();
        self.upper_arms.sanitize();
        self.calves.sanitize();
        self.male_pec_inertia = finite_clamp(self.male_pec_inertia, 0.0, 1.0, 0.15);
        self.male_stiffness_scale = finite_clamp(self.male_stiffness_scale, 0.5, 3.0, 1.65);
        self.male_amplitude_scale = finite_clamp(self.male_amplitude_scale, 0.0, 1.5, 0.65);
        self.groin.sanitize();
        self.groin_length_scale = finite_clamp(self.groin_length_scale, 0.5, 2.0, 1.0);
        self.groin_pose_stiffness = finite_clamp(self.groin_pose_stiffness, 0.0, 2.0, 1.0);
        self.groin_base_pendulum = finite_clamp(self.groin_base_pendulum, 0.0, 2.0, 1.0);
        self.glute_bridge = finite_clamp(self.glute_bridge, 0.0, 1.0, 0.25);
    }

    pub fn active(&self) -> bool {
        self.scope != SoftTissueScope::Off
    }

    pub fn applies_to(&self, own: bool, distance: f32, slot_index: usize) -> bool {
        match self.scope {
            SoftTissueScope::Off => false,
            SoftTissueScope::SelfOnly => own,
            SoftTissueScope::AllAvatars => own || (distance <= self.max_distance && slot_index < self.max_avatars as usize),
        }
    }

    /// Unworn fallback is strictly self-only.
    pub fn allows_fallback(&self, own: bool) -> bool {
        own && self.fallback_unworn
    }

    /// Masks extra zones on other avatars; mGroin is strictly self-only.
    pub fn for_avatar(&self, own: bool) -> std::borrow::Cow<'_, Self> {
        if own {
            return std::borrow::Cow::Borrowed(self);
        }
        if self.others_extra_zones && !self.groin.enabled {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut s = self.clone();
        s.groin.enabled = false;
        if !self.others_extra_zones {
            s.thighs.enabled = false;
            s.hips.enabled = false;
            s.upper_arms.enabled = false;
            s.calves.enabled = false;
            s.face_enabled = false;
            s.cheeks.enabled = false;
            s.lips.enabled = false;
            s.nose.enabled = false;
            s.ears.enabled = false;
        }
        std::borrow::Cow::Owned(s)
    }
}

fn finite_clamp(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { fallback }
}

/// The four anatomical collision-volume zones driven by soft-tissue physics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    LeftPec = 0,
    RightPec = 1,
    Butt = 2,
    Belly = 3,
}

impl Zone {
    const ALL: [Zone; 4] = [Zone::LeftPec, Zone::RightPec, Zone::Butt, Zone::Belly];

    fn parent_index(self) -> usize {
        match self {
            Zone::LeftPec | Zone::RightPec => 0, // mChest
            Zone::Butt | Zone::Belly => 1,       // mPelvis
        }
    }

    /// +1 for left side (+Y), -1 for right side (-Y), 0 for midline.
    fn side(self) -> f32 {
        match self {
            Zone::LeftPec => 1.0,
            Zone::RightPec => -1.0,
            Zone::Butt | Zone::Belly => 0.0,
        }
    }
}

/// Joint indices resolved once from `anim::Rig`.
#[derive(Clone, Debug)]
pub struct SoftTissueRig {
    /// `[mChest, mPelvis]`
    pub parents: [usize; 2],
    /// `[LEFT_PEC, RIGHT_PEC, BUTT, BELLY]`
    pub volumes: [usize; 4],
    /// Limb joints for analytical capsule collisions (upper arms, forearms, hands, thighs).
    pub left_shoulder: Option<usize>,
    pub left_elbow: Option<usize>,
    pub left_wrist: Option<usize>,
    pub left_hand_tip: Option<usize>,
    pub right_shoulder: Option<usize>,
    pub right_elbow: Option<usize>,
    pub right_wrist: Option<usize>,
    pub right_hand_tip: Option<usize>,
    pub left_hip: Option<usize>,
    pub left_knee: Option<usize>,
    pub left_ankle: Option<usize>,
    pub right_hip: Option<usize>,
    pub right_knee: Option<usize>,
    pub right_ankle: Option<usize>,
    pub l_upper_leg: Option<usize>,
    pub r_upper_leg: Option<usize>,
    pub l_lower_leg: Option<usize>,
    pub r_lower_leg: Option<usize>,
    pub l_upper_arm: Option<usize>,
    pub r_upper_arm: Option<usize>,
    pub left_handle: Option<usize>,
    pub right_handle: Option<usize>,
    pub pelvis_vol: Option<usize>,
    pub neck: Option<usize>,
    pub head: Option<usize>,
    // Bento fingertip joints for precision hand/finger indentation on body and face
    pub left_index_base: Option<usize>,
    pub left_index_tip: Option<usize>,
    pub left_middle_tip: Option<usize>,
    pub right_index_base: Option<usize>,
    pub right_index_tip: Option<usize>,
    pub right_middle_tip: Option<usize>,
    // Bento facial, eye, mouth, nose & ear landmarks (identity-preserving Phase 4)
    pub skull: Option<usize>,
    pub eye_left: Option<usize>,
    pub eye_right: Option<usize>,
    pub eye_alt_left: Option<usize>,
    pub eye_alt_right: Option<usize>,
    pub jaw: Option<usize>,
    pub chin: Option<usize>,
    pub cheek_upper_left: Option<usize>,
    pub cheek_lower_left: Option<usize>,
    pub cheek_upper_right: Option<usize>,
    pub cheek_lower_right: Option<usize>,
    pub lip_upper_center: Option<usize>,
    pub lip_lower_center: Option<usize>,
    pub lip_corner_left: Option<usize>,
    pub lip_corner_right: Option<usize>,
    pub nose_center: Option<usize>,
    pub nose_base: Option<usize>,
    pub nose_bridge: Option<usize>,
    pub ear1_left: Option<usize>,
    pub ear2_left: Option<usize>,
    pub ear1_right: Option<usize>,
    pub ear2_right: Option<usize>,
    pub groin: Option<usize>,
    pub groin_attach: Option<usize>,
    /// 288-bit strict rigid-lock mask: eyes, eyelids, eye corners, brows, teeth, tongue, forehead, nasal bridge, skull.
    pub face_lock_bits: [u32; 9],
    /// 288-bit allow masks per facial surface family (used by Phase 4B GPU shaders).
    pub face_head_bits: [u32; 9],
    pub face_lip_upper_bits: [u32; 9],
    pub face_lip_lower_bits: [u32; 9],
    pub face_nose_bits: [u32; 9],
    pub face_ear_l_bits: [u32; 9],
    pub face_ear_r_bits: [u32; 9],
}

impl SoftTissueRig {
    pub fn new(rig: &Rig) -> Option<Self> {
        let j = |name: &str| rig.names.get(name).copied();
        fn set_bit(bits: &mut [u32; 9], idx: usize) {
            if idx < 288 {
                bits[idx / 32] |= 1u32 << (idx % 32);
            }
        }
        let mut face_lock_bits = [0u32; 9];
        let mut face_head_bits = [0u32; 9];
        let mut face_lip_upper_bits = [0u32; 9];
        let mut face_lip_lower_bits = [0u32; 9];
        let mut face_nose_bits = [0u32; 9];
        let mut face_ear_l_bits = [0u32; 9];
        let mut face_ear_r_bits = [0u32; 9];

        for (name, &idx) in &rig.names {
            let n = name.as_str();
            let locked = n.starts_with("mEye")
                || n.starts_with("mFaceEye")
                || n.starts_with("mFaceTeeth")
                || n.starts_with("mFaceTongue")
                || n.starts_with("mFaceForehead")
                || n == "mFaceNoseBridge"
                || n == "mSkull";
            if locked {
                set_bit(&mut face_lock_bits, idx);
                continue;
            }
            if n == "mHead" || n == "HEAD" || n == "mFaceRoot" || n == "mFaceJaw" || n.starts_with("mFaceCheek") {
                set_bit(&mut face_head_bits, idx);
            }
            if n.starts_with("mFaceLipUpper") || n.starts_with("mFaceLipCorner") {
                set_bit(&mut face_lip_upper_bits, idx);
            }
            if n.starts_with("mFaceLipLower") || n.starts_with("mFaceLipCorner") {
                set_bit(&mut face_lip_lower_bits, idx);
            }
            if n.starts_with("mFaceNose") && n != "mFaceNoseBridge" {
                set_bit(&mut face_nose_bits, idx);
            }
            if n == "mFaceEar1Left" || n == "mFaceEar2Left" {
                set_bit(&mut face_ear_l_bits, idx);
            }
            if n == "mFaceEar1Right" || n == "mFaceEar2Right" {
                set_bit(&mut face_ear_r_bits, idx);
            }
        }

        Some(Self {
            parents: [j("mChest")?, j("mPelvis")?],
            volumes: [j("LEFT_PEC")?, j("RIGHT_PEC")?, j("BUTT")?, j("BELLY")?],
            left_shoulder: j("mShoulderLeft"),
            left_elbow: j("mElbowLeft"),
            left_wrist: j("mWristLeft"),
            left_hand_tip: j("mHandMiddle1Left"),
            right_shoulder: j("mShoulderRight"),
            right_elbow: j("mElbowRight"),
            right_wrist: j("mWristRight"),
            right_hand_tip: j("mHandMiddle1Right"),
            left_hip: j("mHipLeft"),
            left_knee: j("mKneeLeft"),
            left_ankle: j("mAnkleLeft"),
            right_hip: j("mHipRight"),
            right_knee: j("mKneeRight"),
            right_ankle: j("mAnkleRight"),
            l_upper_leg: j("L_UPPER_LEG"),
            r_upper_leg: j("R_UPPER_LEG"),
            l_lower_leg: j("L_LOWER_LEG"),
            r_lower_leg: j("R_LOWER_LEG"),
            l_upper_arm: j("L_UPPER_ARM"),
            r_upper_arm: j("R_UPPER_ARM"),
            left_handle: j("LEFT_HANDLE"),
            right_handle: j("RIGHT_HANDLE"),
            pelvis_vol: j("PELVIS"),
            neck: j("mNeck"),
            head: j("mHead"),
            left_index_base: j("mHandIndex1Left"),
            left_index_tip: j("mHandIndex3Left"),
            left_middle_tip: j("mHandMiddle3Left"),
            right_index_base: j("mHandIndex1Right"),
            right_index_tip: j("mHandIndex3Right"),
            right_middle_tip: j("mHandMiddle3Right"),
            skull: j("mSkull"),
            eye_left: j("mEyeLeft"),
            eye_right: j("mEyeRight"),
            eye_alt_left: j("mFaceEyeAltLeft"),
            eye_alt_right: j("mFaceEyeAltRight"),
            jaw: j("mFaceJaw"),
            chin: j("mFaceChin"),
            cheek_upper_left: j("mFaceCheekUpperLeft"),
            cheek_lower_left: j("mFaceCheekLowerLeft"),
            cheek_upper_right: j("mFaceCheekUpperRight"),
            cheek_lower_right: j("mFaceCheekLowerRight"),
            lip_upper_center: j("mFaceLipUpperCenter"),
            lip_lower_center: j("mFaceLipLowerCenter"),
            lip_corner_left: j("mFaceLipCornerLeft"),
            lip_corner_right: j("mFaceLipCornerRight"),
            nose_center: j("mFaceNoseCenter"),
            nose_base: j("mFaceNoseBase"),
            nose_bridge: j("mFaceNoseBridge"),
            ear1_left: j("mFaceEar1Left"),
            ear2_left: j("mFaceEar2Left"),
            ear1_right: j("mFaceEar1Right"),
            ear2_right: j("mFaceEar2Right"),
            groin: j("mGroin"),
            groin_attach: j("Groin"),
            face_lock_bits,
            face_head_bits,
            face_lip_upper_bits,
            face_lip_lower_bits,
            face_nose_bits,
            face_ear_l_bits,
            face_ear_r_bits,
        })
    }
}

/// Compact analytical capsule in skeleton space (shared by Tier 1.5 CPU contact
/// and Tier 2 GPU per-vertex indentation).
#[derive(Clone, Copy, Debug, Default)]
pub struct LimbCapsule {
    pub a: Vec3,
    pub b: Vec3,
    pub radius_a: f32,
    pub radius_b: f32,
    /// Endpoint velocities (m/s) in the capsule's coordinate space for kinetic impact detection.
    pub vel_a: Vec3,
    pub vel_b: Vec3,
}

/// Bounded local surface contact plane (world wall, bed, couch, prop, or terrain)
/// expressed in the avatar's skeleton space.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContactPlane {
    /// Hit point on the external solid surface in skeleton space.
    pub point: Vec3,
    /// Outward surface normal (pointing from the solid object toward the soft tissue).
    pub normal: Vec3,
    /// Surface velocity (m/s) in skeleton space (non-zero for moving physical prims/props).
    pub velocity: Vec3,
    /// Which zone (`0..4`) probed this surface hit.
    pub zone: u8,
}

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

/// Full set of body-part capsules extracted from the current posed skeleton.
#[derive(Clone, Copy, Debug, Default)]
pub struct BodyColliders {
    /// `[left_upper_arm, right_upper_arm, left_forearm, right_forearm, left_hand, right_hand]`
    pub upper: [Option<LimbCapsule>; 6],
    /// `[left_thigh, right_thigh]`
    pub thighs: [Option<LimbCapsule>; 2],
    /// `[left_calf, right_calf]` (kneeling, cross-legged sits, leg-on-leg contact)
    pub calves: [Option<LimbCapsule>; 2],
    /// Own ribcage/torso capsule (used strictly to flatten upper arms resting against the sides)
    pub torso: Option<LimbCapsule>,
    /// Precision Bento fingertip capsules: `[L_index, L_middle, R_index, R_middle]` (~8-10 mm)
    pub fingers: [Option<LimbCapsule>; 4],
}

/// Extract world-space tapered capsules (arms, forearms, hands, thighs, torso, head)
/// for a posed avatar so nearby avatars can collide against it in their own skeleton space.
pub fn extract_world_colliders(
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    root: (Vec3, Quat),
    clearance: f32,
    arm_scale: f32,
    thigh_scale: f32,
) -> Vec<LimbCapsule> {
    let local = extract_colliders(palette, soft_rig, clearance, arm_scale, thigh_scale);
    let to_world = |cap: LimbCapsule| LimbCapsule {
        a: root.0 + root.1 * cap.a,
        b: root.0 + root.1 * cap.b,
        radius_a: cap.radius_a,
        radius_b: cap.radius_b,
        vel_a: root.1 * cap.vel_a,
        vel_b: root.1 * cap.vel_b,
    };
    let mut out = Vec::with_capacity(18);
    for cap in local
        .upper
        .iter()
        .flatten()
        .chain(local.fingers.iter().flatten())
        .chain(local.thighs.iter().flatten())
        .chain(local.calves.iter().flatten())
    {
        out.push(to_world(*cap));
    }
    if let Some((pelvis, chest)) = capsule_segment(palette, Some(soft_rig.parents[1]), Some(soft_rig.parents[0])) {
        out.push(to_world(LimbCapsule {
            a: pelvis,
            b: chest,
            radius_a: 0.130 * clearance,
            radius_b: 0.140 * clearance,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        }));
    }
    if let Some((neck, head)) = capsule_segment(palette, soft_rig.neck, soft_rig.head) {
        out.push(to_world(LimbCapsule {
            a: neck,
            b: head,
            radius_a: 0.056 * clearance,
            radius_b: 0.088 * clearance,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        }));
    }
    // Contoured face-front / chin collider for flush head-on-shoulder, cheek, or chest contact.
    if let Some(head_j) = soft_rig.head
        && let Some(hm) = palette.get(head_j)
    {
        let (_, h_rot, h_pos) = Mat4::from_cols_array_2d(hm).to_scale_rotation_translation();
        if h_pos.is_finite() {
            let h_rot = h_rot.normalize();
            let chin_p = soft_rig
                .chin
                .and_then(|j| palette.get(j))
                .map(|m| Vec3::from_slice(&m[3][..3]))
                .filter(|v| v.is_finite())
                .unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.082, 0.0, -0.025));
            let mid_face = h_pos + h_rot * Vec3::new(0.068, 0.0, 0.055);
            out.push(to_world(LimbCapsule {
                a: chin_p,
                b: mid_face,
                radius_a: 0.044 * clearance,
                radius_b: 0.064 * clearance,
                vel_a: Vec3::ZERO,
                vel_b: Vec3::ZERO,
            }));
        }
    }
    // Precision mouth / lip-front collider for avatar-to-avatar lip and cheek contact.
    if let Some((lc, rc)) = capsule_segment(palette, soft_rig.lip_corner_left, soft_rig.lip_corner_right) {
        out.push(to_world(LimbCapsule {
            a: lc,
            b: rc,
            radius_a: 0.013 * clearance,
            radius_b: 0.013 * clearance,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        }));
    }
    out
}

/// Compact Tier 2 modal coordinates (4 zones × 4 modes: droop, apex lag, bulge, ripple).
/// Ready to pack into `palettes[base + AVATAR_SOFT_TISSUE]` when Tier 2 WGSL is wired.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModalFrame {
    pub active: bool,
    pub modes: [[f32; 4]; 4],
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
    bias_strength: f32,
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

/// A world-space 3D boundary ring rendered client-side in the UI accent color.
#[derive(Clone, Copy, Debug)]
pub struct WorldRing {
    pub center: Vec3,
    /// When `Some(end)`, renders as 3 wrapped capsule cuffs along `center -> end` (arms, legs, torso).
    pub end: Option<Vec3>,
    pub radius: f32,
    pub is_core: bool,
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

    /// Gather other nearby avatars' capsules and solid world-object / furniture / wall
    /// contact planes in this avatar's skeleton space.
    #[allow(clippy::too_many_arguments)]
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
        self.external_capsules.clear();
        self.world_planes.clear();
        if !settings.collisions_enabled {
            return;
        }

        let inv_root = root.1.inverse();

        // 1. Other avatars within ~2.6 m: transform their world capsules into our skeleton space.
        if settings.other_avatar_collisions {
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
                    // Reject capsules far from our actual torso midpoint (height- and pose-independent).
                    let (closest, _) = closest_point_on_segment_t(torso_center_skel, a, b);
                    if closest.distance_squared(torso_center_skel) < 1.15 * 1.15 {
                        self.external_capsules.push(LimbCapsule {
                            a,
                            b,
                            radius_a: cap.radius_a,
                            radius_b: cap.radius_b,
                            vel_a: inv_root * cap.vel_a,
                            vel_b: inv_root * cap.vel_b,
                        });
                    }
                }
            }
        }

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
        if settings.pose_anticlip_enabled && settings.pose_anticlip_strength > 1e-4 {
            self.apply_pose_anticlip(rig, soft_rig, settings, palette, apply_dt);
        } else {
            self.anticlip_rots = [Quat::IDENTITY; 8];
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
            if settings.collisions_enabled {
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
                disp_locals[i] = pushed;
                tensors[i] = tensor;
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
                let (pushed, tensor, impact) = if settings.collisions_enabled {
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

                let raw_c_delta = pushed - base_d;
                let c_delta = smooth_contact_vec(self.glutes[s].contact_disp, raw_c_delta, apply_dt);
                let tensor = smooth_contact_mat3(self.glutes[s].contact_tensor, tensor, apply_dt);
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
            let Some((raw_pa, raw_pb, p_rot, radius, side, bias_dir, bias_str)) =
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

            if settings.collisions_enabled {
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
                pushed = p_out;
                squish = sq_out;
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
                bias_strength: bias_str,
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
            let bulge = ((-gate_d(disp.x) / amp.x) + contact_bulge).clamp(-1.0, 1.0);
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
        let mut ranked_caps: Vec<(f32, LimbCapsule)> = Vec::with_capacity(32);
        if settings.collisions_enabled && settings.gpu_indentation > 1e-4 {
            let mut consider = |cap: LimbCapsule| {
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
                    if self.extra_valid_mask & (1u32 << ez) == 0 {
                        continue;
                    }
                    let eg = self.extra_gpu[ez];
                    let c = if ez == 2 || ez == 3 {
                        eg.pa_skel
                    } else {
                        eg.pa_skel.lerp(eg.pb_skel, 0.45)
                    };
                    let (closest, t) = closest_point_on_segment_t(c, cap.a, cap.b);
                    let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
                    let gap = c.distance(closest) - (cap_r + eg.radius);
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
                if best_gap < 0.09 {
                    ranked_caps.push((best_gap, cap));
                }
            };
            for cap in self
                .colliders
                .upper
                .iter()
                .flatten()
                .chain(self.colliders.fingers.iter().flatten())
                .chain(self.colliders.thighs.iter().flatten())
                .chain(self.colliders.calves.iter().flatten())
            {
                consider(*cap);
            }
            for cap in &self.external_capsules {
                consider(*cap);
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
                if best_arm_gap < 0.06 {
                    ranked_caps.push((
                        best_arm_gap,
                        LimbCapsule {
                            radius_a: -torso.radius_a.abs(),
                            ..torso
                        },
                    ));
                }
            }
            ranked_caps.sort_by(|a, b| a.0.total_cmp(&b.0));
            ranked_caps.truncate(8);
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
        let mut ranked_planes: Vec<(Vec3, Vec3, f32, u32)> = Vec::with_capacity(4);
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
            } else if ranked_planes.len() < 4 {
                ranked_planes.push((plane.point, plane.normal, disk_r, bit));
            }
        }

        if settings.collisions_enabled && settings.world_collisions && self.face_valid_mask != 0 {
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
                } else if ranked_planes.len() < 4 {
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

        // Matrices +3 (planes 0..1) and +19 (planes 2..3): Up to 4 merged world/ground planes
        for (p_idx, (pt, norm, disk_r, zmask)) in ranked_planes.iter().enumerate() {
            let m_idx = if p_idx < 2 { 3 } else { 19 };
            let col = (p_idx & 1) * 2;
            out[m_idx][col] = [pt.x, pt.y, pt.z, *disk_r];
            out[m_idx][col + 1] = [norm.x, norm.y, norm.z, *zmask as f32];
        }

        // Matrices +4..+7: Up to 8 tapered capsules (2 capsules per matrix)
        for (k, (_, cap)) in ranked_caps.iter().enumerate() {
            let m_idx = 4 + k / 2;
            let col = (k % 2) * 2;
            out[m_idx][col] = [cap.a.x, cap.a.y, cap.a.z, cap.radius_a];
            out[m_idx][col + 1] = [cap.b.x, cap.b.y, cap.b.z, cap.radius_b];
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
                out[11 + ez] = [
                    [eg.pa_skel.x, eg.pa_skel.y, eg.pa_skel.z, eg.radius],
                    [eg.pb_skel.x, eg.pb_skel.y, eg.pb_skel.z, eg.side],
                    [eg.disp_skel.x, eg.disp_skel.y, eg.disp_skel.z, eg.squish],
                    [eg.bias_dir_skel.x, eg.bias_dir_skel.y, eg.bias_dir_skel.z, eg.bias_strength],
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
                out[24 + fz] = [
                    [fg.pa_skel.x, fg.pa_skel.y, fg.pa_skel.z, fg.radius],
                    [fg.pb_skel.x, fg.pb_skel.y, fg.pb_skel.z, fg.contact_r],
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
                    settings.gpu_indentation,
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

        out
    }

    fn interpolated_face_disp(&self, fz: usize) -> Vec3 {
        let z = &self.face[fz];
        if !z.active {
            return Vec3::ZERO;
        }
        z.prev_disp.lerp(z.disp, self.face_alpha)
    }

    fn step_face_update(
        &mut self,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        sample: &FrameSample,
        palette: &[[[f32; 4]; 4]],
        t: f64,
    ) {
        let Some((anchors_skel, rots_skel, geom, _)) = sample_face_geometry(palette, soft_rig) else {
            self.face_initialized = false;
            return;
        };
        let Some(chest_m) = palette.get(soft_rig.parents[0]) else {
            return;
        };
        let (_, chest_rot_s, chest_pos_s) = Mat4::from_cols_array_2d(chest_m).to_scale_rotation_translation();
        let root_rot = (sample.parents[0].1 * chest_rot_s.normalize().inverse()).normalize();
        let root_pos = sample.parents[0].0 - root_rot * chest_pos_s;

        let mut anchors_w = [Vec3::ZERO; FACE_ZONES];
        let mut rots_w = [Quat::IDENTITY; FACE_ZONES];
        for fz in 0..FACE_ZONES {
            anchors_w[fz] = root_pos + root_rot * anchors_skel[fz];
            rots_w[fz] = (root_rot * rots_skel[fz]).normalize();
        }

        let mats = build_face_materials(settings, &geom);
        for fz in 0..FACE_ZONES {
            if !mats[fz].enabled {
                self.face[fz] = ZoneOscillator::default();
            } else if !self.face[fz].active {
                // Strictly zero rest drift: gravity is 0.0 on all facial & cartilage zones.
                self.face[fz] = ZoneOscillator {
                    active: true,
                    ..ZoneOscillator::default()
                };
            }
        }

        if !self.face_initialized || t <= self.face_last_t || (t - self.face_last_t) > MAX_GAP {
            self.face_initialized = true;
            self.face_prev_anchors = anchors_w;
            self.face_step_anchors = anchors_w;
            self.face_prev_rots = rots_w;
            self.face_sim_t = t;
            self.face_last_t = t;
            self.face_alpha = 1.0;
            return;
        }

        let dt = (t - self.face_last_t).max(1e-6);
        let h = f64::from(STEP);
        let h_f32 = STEP;
        while self.face_sim_t + h <= t {
            self.face_sim_t += h;
            let f = ((self.face_sim_t - self.face_last_t) / dt).clamp(0.0, 1.0) as f32;
            for fz in 0..FACE_ZONES {
                let a = self.face_prev_anchors[fz].lerp(anchors_w[fz], f);
                let disp_w = a - self.face_step_anchors[fz];
                self.face_step_anchors[fz] = a;
                if mats[fz].enabled {
                    let r = self.face_prev_rots[fz].slerp(rots_w[fz], f);
                    step_zone(
                        &mut self.face[fz],
                        Zone::Belly,
                        &mats[fz],
                        settings,
                        self.submersion,
                        r,
                        disp_w,
                        h_f32,
                    );
                }
            }
        }
        self.face_prev_anchors = anchors_w;
        self.face_prev_rots = rots_w;
        self.face_last_t = t;
        self.face_alpha = ((t - self.face_sim_t) / h).clamp(0.0, 1.0) as f32;
    }

    /// Phase 5A: Opt-in pose-space limb anti-clipping.
    /// Nudges limbs out of inner bone/muscle cores using temporally smoothed rigid-subtree
    /// rotations, then refreshes `self.colliders` so the outer ~40% flesh band still squishes flush.
    fn apply_pose_anticlip(
        &mut self,
        rig: &Rig,
        soft_rig: &SoftTissueRig,
        settings: &SoftTissueSettings,
        palette: &mut [[[f32; 4]; 4]],
        apply_dt: f32,
    ) {
        let j_pos = |pal: &[[[f32; 4]; 4]], opt: Option<usize>| -> Option<Vec3> {
            let m = pal.get(opt?)?;
            let p = Vec3::from_slice(&m[3][..3]);
            p.is_finite().then_some(p)
        };
        let named = |name: &str| rig.names.get(name).copied();

        let sh_l = named("mShoulderLeft");
        let sh_r = named("mShoulderRight");
        let el_l = named("mElbowLeft");
        let el_r = named("mElbowRight");
        let wr_l = named("mWristLeft");
        let wr_r = named("mWristRight");
        let hip_l = named("mHipLeft");
        let hip_r = named("mHipRight");
        let knee_l = named("mKneeLeft");
        let knee_r = named("mKneeRight");
        let ank_l = named("mAnkleLeft");
        let ank_r = named("mAnkleRight");

        let core = settings.pose_anticlip_margin.clamp(0.40, 0.90);
        let str_g = settings.pose_anticlip_strength.clamp(0.0, 1.5);
        let clear = settings.collision_clearance;
        let r_torso = 0.112 * clear * core;
        let r_head = 0.088 * clear * core;
        let r_uarm = 0.046 * settings.arm_collider_scale * clear * core;
        let r_farm = 0.036 * settings.arm_collider_scale * clear * core;
        let r_thigh = 0.074 * settings.thigh_collider_scale * clear * core;
        let r_calf = 0.052 * settings.thigh_collider_scale * clear * core;

        let alpha = if apply_dt <= 1e-5 {
            1.0_f32
        } else {
            (1.0 - (-apply_dt * 18.0).exp()).clamp(0.18, 1.0)
        };

        let mut apply_joint = |slot: usize, joint_opt: Option<usize>, target_dq: Quat, pal: &mut [[[f32; 4]; 4]]| {
            let smoothed = self.anticlip_rots[slot].slerp(target_dq, alpha).normalize();
            self.anticlip_rots[slot] = smoothed;
            if let Some(j) = joint_opt
                && smoothed.angle_between(Quat::IDENTITY) > 1e-4
            {
                rotate_subtree_in_palette(rig, pal, j, smoothed);
            }
        };

        let swing_push = |pivot: Vec3, tip: Vec3, push: Vec3, max_rad: f32| -> Quat {
            let from = (tip - pivot).normalize_or_zero();
            let to = (tip + push - pivot).normalize_or_zero();
            if from.length_squared() < 0.5 || to.length_squared() < 0.5 {
                return Quat::IDENTITY;
            }
            let dq = Quat::from_rotation_arc(from, to);
            let (axis, angle) = dq.to_axis_angle();
            let clamped = (angle * str_g).min(max_rad);
            if clamped < 1e-4 || axis.length_squared() < 0.5 {
                Quat::IDENTITY
            } else {
                Quat::from_axis_angle(axis, clamped)
            }
        };

        // 1. Upper arms vs Torso core (mShoulderLeft / mShoulderRight)
        let torso_seg = j_pos(palette, Some(soft_rig.parents[1])).zip(j_pos(palette, Some(soft_rig.parents[0])));
        for (slot, sh, el) in [(0usize, sh_l, el_l), (1usize, sh_r, el_r)] {
            let mut dq = Quat::IDENTITY;
            if let (Some(p_sh), Some(p_el), Some((t_a, t_b))) = (j_pos(palette, sh), j_pos(palette, el), torso_seg) {
                let mid = p_sh.lerp(p_el, 0.62);
                let (cl, _) = closest_point_on_segment_t(mid, t_a, t_b);
                let diff = mid - cl;
                let dist = diff.length();
                let min_d = r_uarm + r_torso;
                if dist < min_d && dist > 1e-4 {
                    dq = swing_push(p_sh, mid, (diff / dist) * (min_d - dist), 0.66);
                }
            }
            apply_joint(slot, sh, dq, palette);
        }

        // 2. Forearms / Hands vs Torso, Head & Thighs (mElbowLeft / mElbowRight)
        let head_c = j_pos(palette, soft_rig.head);
        let thigh_l_seg = j_pos(palette, hip_l).zip(j_pos(palette, knee_l));
        let thigh_r_seg = j_pos(palette, hip_r).zip(j_pos(palette, knee_r));
        for (slot, el, wr) in [(2usize, el_l, wr_l), (3usize, el_r, wr_r)] {
            let mut best_push = Vec3::ZERO;
            let mut best_pen = 0.0_f32;
            if let (Some(p_el), Some(p_wr)) = (j_pos(palette, el), j_pos(palette, wr)) {
                let sample_p = p_el.lerp(p_wr, 0.72);
                let mut test_seg = |sa: Vec3, sb: Vec3, rad: f32| {
                    let (cl, _) = closest_point_on_segment_t(sample_p, sa, sb);
                    let diff = sample_p - cl;
                    let d = diff.length();
                    let min_d = r_farm + rad;
                    if d < min_d && d > 1e-4 && (min_d - d) > best_pen {
                        best_pen = min_d - d;
                        best_push = (diff / d) * best_pen;
                    }
                };
                if let Some((t_a, t_b)) = torso_seg {
                    test_seg(t_a, t_b, r_torso);
                }
                if let Some(hc) = head_c {
                    test_seg(hc, hc, r_head);
                }
                if let Some((ha, hb)) = thigh_l_seg {
                    test_seg(ha, hb, r_thigh);
                }
                if let Some((ha, hb)) = thigh_r_seg {
                    test_seg(ha, hb, r_thigh);
                }
                let dq = if best_pen > 1e-4 {
                    swing_push(p_el, sample_p, best_push, 0.78)
                } else {
                    Quat::IDENTITY
                };
                apply_joint(slot, el, dq, palette);
            } else {
                apply_joint(slot, el, Quat::IDENTITY, palette);
            }
        }

        // 3. Thigh vs Thigh & Calf vs Calf separation (mHipLeft / mHipRight)
        let mut hip_dq_l = Quat::IDENTITY;
        let mut hip_dq_r = Quat::IDENTITY;
        if let (Some(hl), Some(kl), Some(hr), Some(kr)) = (
            j_pos(palette, hip_l),
            j_pos(palette, knee_l),
            j_pos(palette, hip_r),
            j_pos(palette, knee_r),
        ) {
            let ml = hl.lerp(kl, 0.58);
            let mr = hr.lerp(kr, 0.58);
            let diff = ml - mr;
            let dist = diff.length();
            let min_d = 2.0 * r_thigh;
            if dist < min_d && dist > 1e-4 {
                let half = (diff / dist) * (0.5 * (min_d - dist));
                hip_dq_l = swing_push(hl, ml, half, 0.38);
                hip_dq_r = swing_push(hr, mr, -half, 0.38);
            }
        }
        apply_joint(4, hip_l, hip_dq_l, palette);
        apply_joint(5, hip_r, hip_dq_r, palette);

        // 4. Kneeling / Deep-Squat Thigh vs Calf flexion relief.
        // When opening the knee would push the ankle/foot downward into the ground, keep the
        // knee, shin, ankle & foot planted and instead pivot the thigh upward + lift the upper body.
        let mut hip_lift_sum = Vec3::ZERO;
        let mut hip_lift_count = 0usize;
        let mut lifted_hips = [None, None];
        for (leg_i, (slot, hip, knee, ank)) in [(6usize, hip_l, knee_l, ank_l), (7usize, hip_r, knee_r, ank_r)]
            .into_iter()
            .enumerate()
        {
            let mut dq = Quat::IDENTITY;
            if let (Some(ph), Some(pk), Some(pa)) = (j_pos(palette, hip), j_pos(palette, knee), j_pos(palette, ank)) {
                let thigh_v = (ph - pk).normalize_or_zero();
                let calf_v = (pa - pk).normalize_or_zero();
                let seg_len = 0.5 * (ph.distance(pk) + pk.distance(pa)).max(0.20);
                if thigh_v.length_squared() > 0.5 && calf_v.length_squared() > 0.5 {
                    let cur_ang = thigh_v.dot(calf_v).clamp(-1.0, 1.0).acos();
                    let min_ang = (((r_thigh + r_calf) / (seg_len * 0.55)).atan()).clamp(0.38, 0.85);
                    if cur_ang < min_ang {
                        let axis = thigh_v.cross(calf_v).normalize_or_zero();
                        if axis.length_squared() > 0.5 {
                            let add = ((min_ang - cur_ang) * str_g).min(0.62);
                            dq = Quat::from_axis_angle(axis, add);
                        }
                    }
                }
            }

            let smoothed = self.anticlip_rots[slot].slerp(dq, alpha).normalize();
            self.anticlip_rots[slot] = smoothed;
            if smoothed.angle_between(Quat::IDENTITY) > 1e-4
                && let (Some(h_j), Some(k_j), Some(ph), Some(pk), Some(pa)) =
                    (hip, knee, j_pos(palette, hip), j_pos(palette, knee), j_pos(palette, ank))
            {
                let pushed_ank_z = (pk + smoothed * (pa - pk)).z;
                if pushed_ank_z < pa.z - 0.001 {
                    // Ground-anchored kneel/squat: keep knee/shin/foot planted and lift thigh + upper body.
                    let inv_dq = smoothed.inverse();
                    let delta_hip = (pk + inv_dq * (ph - pk)) - ph;
                    rotate_subtree_except_in_palette(rig, palette, h_j, k_j, pk, inv_dq);
                    hip_lift_sum += delta_hip;
                    hip_lift_count += 1;
                    lifted_hips[leg_i] = Some(h_j);
                } else {
                    rotate_subtree_in_palette(rig, palette, k_j, smoothed);
                }
            }
        }

        if hip_lift_count > 0 {
            let lift = hip_lift_sum / (hip_lift_count as f32);
            translate_palette_except_subtrees(rig, palette, &lifted_hips, lift);
        }

        // Refresh own-limb colliders so the soft-tissue flesh solver sees the de-clipped bone pose.
        self.colliders = if settings.self_collisions {
            extract_colliders(
                palette,
                soft_rig,
                settings.collision_clearance,
                settings.arm_collider_scale,
                settings.thigh_collider_scale,
            )
        } else {
            BodyColliders::default()
        };
    }

    fn apply_face_zones(&mut self, soft_rig: &SoftTissueRig, settings: &SoftTissueSettings, palette: &[[[f32; 4]; 4]], apply_dt: f32) {
        self.face_valid_mask = 0;
        self.face_preview_valid = false;
        let Some((mut anchors_skel, rots_skel, mut geom, mut shields)) = sample_face_geometry(palette, soft_rig) else {
            self.lip_prev_press = 0.0;
            return;
        };
        // Apply per-zone X/Y/Z offsets once across all 6 facial slots (0/1 Cheeks, 2 Lips, 3 Nose, 4/5 Ears)
        // and cache preview geometry so Fit indicators stay live even if an individual part is toggled off.
        for fz in 0..FACE_ZONES {
            let f_off = match fz {
                0 => Vec3::new(settings.cheeks.offset[0], settings.cheeks.offset[1], settings.cheeks.offset[2]),
                1 => Vec3::new(settings.cheeks.offset[0], -settings.cheeks.offset[1], settings.cheeks.offset[2]),
                2 => Vec3::new(settings.lips.offset[0], settings.lips.offset[1], settings.lips.offset[2]),
                3 => Vec3::new(settings.nose.offset[0], settings.nose.offset[1], settings.nose.offset[2]),
                4 => Vec3::new(settings.ears.offset[0], settings.ears.offset[1], settings.ears.offset[2]),
                _ => Vec3::new(settings.ears.offset[0], -settings.ears.offset[1], settings.ears.offset[2]),
            };
            let f_off_skel = rots_skel[fz] * f_off;
            anchors_skel[fz] += f_off_skel;
            geom[fz].pa_skel += f_off_skel;
            // Ears (4, 5) store a unit direction axis in pb_skel, not an endpoint.
            if fz < 4 {
                geom[fz].pb_skel += f_off_skel;
            }
            self.face_preview[fz] = geom[fz];
        }
        self.face_preview_valid = true;
        if !settings.face_enabled {
            self.lip_prev_press = 0.0;
            return;
        }
        let mats = build_face_materials(settings, &geom);

        // Calibrate neutral upper<->lower lip distance once so neutral rest closure = 0.000 mm.
        let cur_lip_gap = (
            soft_rig.lip_upper_center.and_then(|j| palette.get(j)),
            soft_rig.lip_lower_center.and_then(|j| palette.get(j)),
        );
        let lip_gap_opt = match cur_lip_gap {
            (Some(um), Some(lm)) => {
                let up = Vec3::from_slice(&um[3][..3]);
                let lp = Vec3::from_slice(&lm[3][..3]);
                if up.is_finite() && lp.is_finite() {
                    Some(up.distance(lp))
                } else {
                    None
                }
            }
            _ => None,
        };
        if self.lip_neutral_gap.is_none()
            && let Some(g) = lip_gap_opt
        {
            self.lip_neutral_gap = Some(g.clamp(0.010, 0.038));
        }

        let mut lip_external_squish = 0.0_f32;
        for fz in 0..FACE_ZONES {
            if !self.face[fz].active || !mats[fz].enabled || (self.locked_zones & (1u32 << (12 + fz))) != 0 {
                continue;
            }
            let base_d = self.interpolated_face_disp(fz);
            let p_rot = rots_skel[fz];
            let (raw_pushed, raw_squish) = if settings.collisions_enabled {
                resolve_face_zone_collisions(
                    fz,
                    base_d,
                    anchors_skel[fz],
                    p_rot,
                    &self.colliders,
                    &self.external_capsules,
                    &self.world_planes,
                    geom[fz].contact_r * settings.collision_clearance * face_zone_tuning(fz, settings).contact_radius_scale,
                    &mats[fz],
                    settings,
                )
            } else {
                (base_d, 0.0)
            };

            let raw_c = raw_pushed - base_d;
            let c_delta = smooth_contact_vec(self.face[fz].contact_disp, raw_c, apply_dt);
            let pushed = base_d + c_delta;
            let squish = smooth_contact_scalar(self.face_prev_squish[fz], raw_squish, apply_dt);
            self.face[fz].contact_disp = c_delta;
            self.face_prev_squish[fz] = squish;
            if fz == 2 {
                lip_external_squish = squish;
            }

            geom[fz].disp_skel = p_rot * pushed;
            geom[fz].squish = squish;
            geom[fz].parent_rot = p_rot;
            self.face_gpu[fz] = geom[fz];
            self.face_valid_mask |= 1u32 << fz;
        }

        // Neutral-calibrated mutual lip-to-lip press (0.000 mm at rest).
        let raw_lip_press = if (self.face_valid_mask & 4) != 0 && settings.lip_press_enabled {
            let own_press = match (self.lip_neutral_gap, lip_gap_opt) {
                (Some(neutral), Some(cur)) => {
                    let engage = neutral * (0.78 + 0.22 * settings.lip_press_margin);
                    if cur < engage {
                        ((engage - cur) / (neutral * 0.42).max(0.005)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            (own_press + lip_external_squish * 0.35).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let lip_press = smooth_contact_scalar(self.lip_prev_press, raw_lip_press, apply_dt);
        self.lip_prev_press = lip_press;
        let lip_drive = (settings.intensity * settings.lips.strength).max(0.0);
        let lip_over = if lip_drive <= 1.0 {
            lip_drive
        } else {
            (1.0 + (lip_drive - 1.0).powf(0.90) * 0.65).min(3.5)
        };
        shields.lip_press = lip_press;
        shields.lip_puff = (settings.lip_press_strength * lip_over).clamp(0.0, 6.0);
        shields.eye_rad = (shields.eye_rad * settings.face_eye_shield_scale).clamp(0.015, 0.055);
        self.face_shields = shields;
    }

    fn push_wave(&mut self, hit_skel: Vec3, inward_skel: Vec3, radius: f32, initial_amp: f32) {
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
                if let Some(t) = self.colliders.torso {
                    push_cap(&mut out, t.a, t.b, 0.112 * settings.collision_clearance * m, true);
                }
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

    fn interpolated_groin_primary(&self) -> Vec3 {
        if !self.groin_primary.active {
            return Vec3::ZERO;
        }
        self.groin_primary.prev_disp.lerp(self.groin_primary.disp, self.groin_alpha)
    }

    fn interpolated_groin_secondary(&self) -> Vec3 {
        if !self.groin_secondary.active {
            return Vec3::ZERO;
        }
        self.groin_secondary.prev_disp.lerp(self.groin_secondary.disp, self.groin_alpha)
    }

    fn step_groin_update(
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

    fn apply_groin_zone(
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

    /// Diagnostic offsets in parent-local meters (useful for tests and debug logging).
    pub fn zone_displacements(&self) -> [Vec3; 4] {
        std::array::from_fn(|i| self.interpolated_disp(Zone::ALL[i]) + self.zones[i].contact_disp)
    }
}

/// Maps animated mGroin pitch relative to mPelvis to [0=hanging down, 1=horizontal/raised].
fn groin_pose_elevation(pelvis_rot: Quat, groin_rot: Quat) -> f32 {
    let axis_p = (pelvis_rot.inverse() * groin_rot * GROIN_REST_AXIS).normalize_or(GROIN_REST_AXIS);
    let up_norm = ((axis_p.z + 1.0) * 0.5).clamp(0.0, 1.0);
    let fwd_norm = axis_p.x.clamp(0.0, 1.0);
    (fwd_norm * 0.55 + up_norm * 0.85).clamp(0.0, 1.0)
}

fn build_groin_materials(settings: &SoftTissueSettings, elev: f32, length: f32, submersion: f32) -> (ZoneMaterial, ZoneMaterial) {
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

fn step_groin_oscillator(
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
    z.disp = next_disp;
}

fn groin_segment_closest(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> (Vec3, Vec3) {
    let d1 = a1 - a0;
    let d2 = b1 - b0;
    let r = a0 - b0;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let (s, t) = if a <= 1e-8 && e <= 1e-8 {
        (0.0, 0.0)
    } else if a <= 1e-8 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-8 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > 1e-8 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    (a0 + d1 * s, b0 + d2 * t)
}

#[allow(clippy::too_many_arguments)]
fn resolve_groin_collisions(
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

fn extract_colliders(
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
    clearance: f32,
    arm_scale: f32,
    thigh_scale: f32,
) -> BodyColliders {
    let seg_trim = |a: Option<usize>, b: Option<usize>, t0: f32, ra: f32, rb: f32, scale: f32| -> Option<LimbCapsule> {
        let (pa, pb) = capsule_segment(palette, a, b)?;
        let s = clearance * scale;
        Some(LimbCapsule {
            a: pa.lerp(pb, t0),
            b: pb,
            radius_a: ra * s,
            radius_b: rb * s,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        })
    };
    let seg =
        |a: Option<usize>, b: Option<usize>, ra: f32, rb: f32, scale: f32| -> Option<LimbCapsule> { seg_trim(a, b, 0.0, ra, rb, scale) };

    // Hands: use mWrist -> mHandMiddle1 if Bento exists, else project 7.0 cm along forearm direction.
    let hand = |elbow: Option<usize>, wrist: Option<usize>, tip: Option<usize>| -> Option<LimbCapsule> {
        if let Some(c) = seg(wrist, tip, 0.025, 0.020, arm_scale) {
            return Some(c);
        }
        let (pe, pw) = capsule_segment(palette, elbow, wrist)?;
        let dir = (pw - pe).normalize_or_zero();
        let s = clearance * arm_scale;
        Some(LimbCapsule {
            a: pw,
            b: pw + dir * 0.070,
            radius_a: 0.025 * s,
            radius_b: 0.020 * s,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        })
    };

    BodyColliders {
        upper: [
            seg(soft_rig.left_shoulder, soft_rig.left_elbow, 0.044, 0.032, arm_scale),
            seg(soft_rig.right_shoulder, soft_rig.right_elbow, 0.044, 0.032, arm_scale),
            seg(soft_rig.left_elbow, soft_rig.left_wrist, 0.032, 0.023, arm_scale),
            seg(soft_rig.right_elbow, soft_rig.right_wrist, 0.032, 0.023, arm_scale),
            hand(soft_rig.left_elbow, soft_rig.left_wrist, soft_rig.left_hand_tip),
            hand(soft_rig.right_elbow, soft_rig.right_wrist, soft_rig.right_hand_tip),
        ],
        thighs: [
            seg_trim(soft_rig.left_hip, soft_rig.left_knee, 0.22, 0.064, 0.048, thigh_scale),
            seg_trim(soft_rig.right_hip, soft_rig.right_knee, 0.22, 0.064, 0.048, thigh_scale),
        ],
        calves: [
            seg_trim(soft_rig.left_knee, soft_rig.left_ankle, 0.14, 0.046, 0.030, thigh_scale),
            seg_trim(soft_rig.right_knee, soft_rig.right_ankle, 0.14, 0.046, 0.030, thigh_scale),
        ],
        torso: seg_trim(Some(soft_rig.parents[1]), Some(soft_rig.parents[0]), 0.06, 0.106, 0.114, 1.0),
        fingers: [
            seg(soft_rig.left_index_base, soft_rig.left_index_tip, 0.010, 0.0075, arm_scale),
            seg(soft_rig.left_hand_tip, soft_rig.left_middle_tip, 0.010, 0.0075, arm_scale),
            seg(soft_rig.right_index_base, soft_rig.right_index_tip, 0.010, 0.0075, arm_scale),
            seg(soft_rig.right_hand_tip, soft_rig.right_middle_tip, 0.010, 0.0075, arm_scale),
        ],
    }
}

/// Pelvis-local offset (m) from the `BUTT` volume bone to the fleshy center
/// of the Left (`side = +1`) or Right (`side = -1`) cheek, cleanly below any
/// Bento tail root on the upper sacrum.
fn extra_zone_tuning(ez: usize, settings: &SoftTissueSettings) -> ZoneTuning {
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

fn build_extra_materials(male: bool, settings: &SoftTissueSettings, submersion: f32) -> [ZoneMaterial; EXTRA_ZONES] {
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

fn compute_extra_anchors(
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

fn extra_zone_geometry(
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

#[allow(clippy::too_many_arguments)]
fn resolve_extra_zone_collisions(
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
fn rotate_subtree_in_palette(rig: &Rig, palette: &mut [[[f32; 4]; 4]], root_joint: usize, dq: Quat) {
    let Some(root_m) = palette.get(root_joint) else {
        return;
    };
    let pivot = Vec3::from_slice(&root_m[3][..3]);
    if !pivot.is_finite() {
        return;
    }
    let delta = Mat4::from_translation(pivot) * Mat4::from_quat(dq) * Mat4::from_translation(-pivot);
    let len = palette.len().min(rig.parent.len());
    for j in 0..len {
        let mut cur = Some(j);
        let mut inside = false;
        let mut hops = 0usize;
        while let Some(idx) = cur {
            if idx == root_joint {
                inside = true;
                break;
            }
            hops += 1;
            if hops > 64 {
                break;
            }
            cur = rig.parent.get(idx).copied().flatten();
        }
        if inside {
            let m = delta * Mat4::from_cols_array_2d(&palette[j]);
            palette[j] = m.to_cols_array_2d();
        }
    }
}

fn is_descendant_of(rig: &Rig, joint: usize, ancestor: usize) -> bool {
    let mut cur = Some(joint);
    let mut hops = 0usize;
    while let Some(idx) = cur {
        if idx == ancestor {
            return true;
        }
        hops += 1;
        if hops > 64 {
            break;
        }
        cur = rig.parent.get(idx).copied().flatten();
    }
    false
}

/// Rotate `root_joint` and its descendants around `pivot` by `dq`, excluding `excluded_joint` and its descendants.
fn rotate_subtree_except_in_palette(
    rig: &Rig,
    palette: &mut [[[f32; 4]; 4]],
    root_joint: usize,
    excluded_joint: usize,
    pivot: Vec3,
    dq: Quat,
) {
    if !pivot.is_finite() {
        return;
    }
    let delta = Mat4::from_translation(pivot) * Mat4::from_quat(dq) * Mat4::from_translation(-pivot);
    let len = palette.len().min(rig.parent.len());
    for j in 0..len {
        if is_descendant_of(rig, j, root_joint) && !is_descendant_of(rig, j, excluded_joint) {
            let m = delta * Mat4::from_cols_array_2d(&palette[j]);
            palette[j] = m.to_cols_array_2d();
        }
    }
}

/// Translate all joints in `palette` by `offset`, except those inside `excluded_roots` subtrees.
fn translate_palette_except_subtrees(rig: &Rig, palette: &mut [[[f32; 4]; 4]], excluded_roots: &[Option<usize>], offset: Vec3) {
    if !offset.is_finite() || offset.length_squared() < 1e-12 {
        return;
    }
    let len = palette.len().min(rig.parent.len());
    for j in 0..len {
        if excluded_roots.iter().flatten().any(|&r| is_descendant_of(rig, j, r)) {
            continue;
        }
        palette[j][3][0] += offset.x;
        palette[j][3][1] += offset.y;
        palette[j][3][2] += offset.z;
    }
}

fn pack_288_bits(bits: &[u32; 9]) -> [[f32; 4]; 4] {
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

fn face_zone_tuning(fz: usize, settings: &SoftTissueSettings) -> ZoneTuning {
    match fz {
        0 | 1 => settings.cheeks,
        2 => settings.lips,
        3 => settings.nose,
        _ => settings.ears,
    }
}

fn sample_face_geometry(
    palette: &[[[f32; 4]; 4]],
    soft_rig: &SoftTissueRig,
) -> Option<([Vec3; FACE_ZONES], [Quat; FACE_ZONES], [FaceGpuZone; FACE_ZONES], FaceGpuShields)> {
    let head_j = soft_rig.head?;
    let hm = palette.get(head_j)?;
    let (_, h_rot_raw, h_pos) = Mat4::from_cols_array_2d(hm).to_scale_rotation_translation();
    if !h_pos.is_finite() {
        return None;
    }
    let h_rot = h_rot_raw.normalize();
    let h_fwd = (h_rot * Vec3::X).normalize_or(Vec3::X);
    let h_left = (h_rot * Vec3::Y).normalize_or(Vec3::Y);
    let h_up = (h_rot * Vec3::Z).normalize_or(Vec3::Z);

    let jpos = |opt: Option<usize>| -> Option<Vec3> {
        let m = palette.get(opt?)?;
        let p = Vec3::from_slice(&m[3][..3]);
        p.is_finite().then_some(p)
    };

    // Orbital & skull shields (strict eye/skull protection)
    let eye_l = jpos(soft_rig.eye_alt_left)
        .or_else(|| jpos(soft_rig.eye_left))
        .unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.095, 0.032, 0.079));
    let eye_r = jpos(soft_rig.eye_alt_right)
        .or_else(|| jpos(soft_rig.eye_right))
        .unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.095, -0.032, 0.079));
    let eye_sep = eye_l.distance(eye_r).clamp(0.044, 0.095);
    let eye_rad = (eye_sep * 0.38).clamp(0.021, 0.032);

    let skull_p = jpos(soft_rig.skull).unwrap_or_else(|| h_pos + h_up * 0.08);
    let skull_c = h_pos.lerp(skull_p, 0.45) + h_fwd * 0.008;
    let skull_r = (eye_sep * 1.15).clamp(0.068, 0.095);
    let jaw_p = jpos(soft_rig.jaw).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.032, 0.0, 0.012));

    // Cheeks (L & R): centered cleanly below the orbital rim over the buccal pad.
    let cheek_l = match (jpos(soft_rig.cheek_upper_left), jpos(soft_rig.cheek_lower_left)) {
        (Some(u), Some(l)) => u.lerp(l, 0.58),
        (Some(u), None) => u - h_up * 0.012,
        (None, Some(l)) => l,
        (None, None) => h_pos + h_rot * Vec3::new(0.082, 0.046, 0.034),
    };
    let cheek_r = match (jpos(soft_rig.cheek_upper_right), jpos(soft_rig.cheek_lower_right)) {
        (Some(u), Some(l)) => u.lerp(l, 0.58),
        (Some(u), None) => u - h_up * 0.012,
        (None, Some(l)) => l,
        (None, None) => h_pos + h_rot * Vec3::new(0.082, -0.046, 0.034),
    };
    let cheek_bone_l = jaw_p.lerp(cheek_l, 0.45);
    let cheek_bone_r = jaw_p.lerp(cheek_r, 0.45);

    // Lips: corners + upper/lower seal plane
    let lip_u = jpos(soft_rig.lip_upper_center).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.104, 0.0, 0.018));
    let lip_l = jpos(soft_rig.lip_lower_center).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.102, 0.0, 0.002));
    let lip_mid = 0.5 * (lip_u + lip_l);
    let lip_up = (lip_u - lip_l).normalize_or(h_up);
    let lip_cl = jpos(soft_rig.lip_corner_left).unwrap_or_else(|| lip_mid + h_left * 0.024 - h_fwd * 0.008);
    let lip_cr = jpos(soft_rig.lip_corner_right).unwrap_or_else(|| lip_mid - h_left * 0.024 - h_fwd * 0.008);
    let lip_half_w = (lip_cl.distance(lip_cr) * 0.5).clamp(0.016, 0.042);

    // Nose: rigid upper bridge anchor -> base -> elastic tip
    let nose_bridge = jpos(soft_rig.nose_bridge).unwrap_or_else(|| 0.5 * (eye_l + eye_r));
    let nose_base = jpos(soft_rig.nose_base).unwrap_or_else(|| nose_bridge - h_up * 0.034 + h_fwd * 0.012);
    let nose_tip = jpos(soft_rig.nose_center).unwrap_or_else(|| nose_base + h_fwd * 0.022);
    let nose_out = (nose_tip - nose_base).normalize_or(h_fwd);

    // Ears (L & R): cantilevered beam root -> axis (adapts to human & long elven/fantasy ears)
    let make_ear = |e1: Option<usize>, e2: Option<usize>, side: f32| -> (Vec3, Vec3, f32, Vec3) {
        let root = jpos(e1).unwrap_or_else(|| h_pos + h_rot * Vec3::new(0.012, side * 0.078, 0.058));
        let tip = jpos(e2).unwrap_or_else(|| root + h_rot * Vec3::new(-0.016, side * 0.032, 0.010));
        let vec = tip - root;
        let len = vec.length().clamp(0.028, 0.140);
        let axis = vec.normalize_or((h_left * side - h_fwd * 0.35 + h_up * 0.25).normalize());
        let out_d = (h_left * side).normalize();
        (root, axis, len, out_d)
    };
    let (el_root, el_axis, el_len, el_out) = make_ear(soft_rig.ear1_left, soft_rig.ear2_left, 1.0);
    let (er_root, er_axis, er_len, er_out) = make_ear(soft_rig.ear1_right, soft_rig.ear2_right, -1.0);

    let anchors = [
        cheek_l,
        cheek_r,
        lip_mid,
        nose_tip,
        el_root + el_axis * (el_len * 0.75),
        er_root + er_axis * (er_len * 0.75),
    ];
    let rots = [h_rot; FACE_ZONES];
    let geom = [
        FaceGpuZone {
            pa_skel: cheek_l,
            pb_skel: cheek_bone_l,
            radius: 0.034,
            contact_r: 0.032,
            out_dir_skel: (cheek_l - cheek_bone_l).normalize_or((h_fwd * 0.65 + h_left * 0.75).normalize()),
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: cheek_r,
            pb_skel: cheek_bone_r,
            radius: 0.034,
            contact_r: 0.032,
            out_dir_skel: (cheek_r - cheek_bone_r).normalize_or((h_fwd * 0.65 - h_left * 0.75).normalize()),
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: lip_cl,
            pb_skel: lip_cr,
            radius: 0.017,
            contact_r: 0.018,
            out_dir_skel: h_fwd,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: nose_base,
            pb_skel: nose_tip,
            radius: 0.016,
            contact_r: 0.016,
            out_dir_skel: nose_out,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: el_root,
            pb_skel: el_axis,
            radius: el_len,
            contact_r: 0.022,
            out_dir_skel: el_out,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
        FaceGpuZone {
            pa_skel: er_root,
            pb_skel: er_axis,
            radius: er_len,
            contact_r: 0.022,
            out_dir_skel: er_out,
            parent_rot: h_rot,
            ..FaceGpuZone::default()
        },
    ];
    let shields = FaceGpuShields {
        eye_l,
        eye_r,
        eye_rad,
        skull_c,
        skull_r,
        head_fwd: h_fwd,
        head_up: h_up,
        lip_mid,
        lip_up,
        lip_half_w,
        lip_press: 0.0,
        lip_puff: 1.0,
    };
    Some((anchors, rots, geom, shields))
}

fn build_face_materials(settings: &SoftTissueSettings, geom: &[FaceGpuZone; FACE_ZONES]) -> [ZoneMaterial; FACE_ZONES] {
    let mut out = [ZoneMaterial::default(); FACE_ZONES];
    if !settings.face_enabled {
        return out;
    }
    for fz in 0..FACE_ZONES {
        let tuning = face_zone_tuning(fz, settings);
        if !tuning.enabled || settings.intensity <= 0.0 {
            continue;
        }
        let drive = (settings.intensity * tuning.strength).max(0.0);
        // Zero gravity across all facial & cartilage zones -> exact 0.000 mm identity preservation at rest.
        // At default drive == 1.0, amplitude and gain remain at their subtle baseline values;
        // dialing strength/intensity above 1.0 unlocks generous expressive headroom.
        let (base_amp, max_amp_cap, base_omega2, base_damp, base_gain, over_gain_add, max_gain_cap) = match fz {
            0 | 1 => (0.0075_f32, 0.068_f32, 260.0_f32, 14.5_f32, 0.16_f32, 0.22_f32, 9.0_f32), // Cheeks
            2 => (0.0055_f32, 0.044_f32, 420.0_f32, 19.0_f32, 0.03_f32, 0.12_f32, 6.0_f32),     // Lips
            3 => (0.0060_f32, 0.048_f32, 950.0_f32, 26.0_f32, 0.015_f32, 0.11_f32, 6.0_f32),    // Nose
            _ => {
                // Ears: scales gracefully for short human vs. long elven/fantasy ears.
                let len_scale = (geom[fz].radius / 0.035).clamp(0.85, 2.4);
                (
                    0.012 * len_scale,
                    (0.095 * len_scale.sqrt()).min(0.16),
                    (680.0 / len_scale.sqrt()).clamp(260.0, 900.0),
                    17.5_f32,
                    0.24 * len_scale.sqrt(),
                    0.28 * len_scale.sqrt(),
                    11.0_f32,
                )
            }
        };
        let amp_scale = if drive <= 1.0 { drive } else { drive.powf(1.25) };
        let amp = (base_amp * amp_scale).clamp(0.0, max_amp_cap);
        let over = (drive - 1.0).max(0.0);
        let gain_val = if drive <= 1.0 {
            base_gain * drive
        } else {
            base_gain * (1.0 + over * 2.2 + over * over * 0.45) + over * over_gain_add
        }
        .clamp(0.0, max_gain_cap);
        let omega2 = (base_omega2 * settings.stiffness * tuning.stiffness).clamp(60.0, MAX_OMEGA2);
        let damp = (base_damp * settings.damping * tuning.damping).clamp(4.0, 48.0);
        out[fz] = ZoneMaterial {
            enabled: amp > 1e-5,
            omega2: Vec3::splat(omega2),
            damping_rate: Vec3::splat(damp),
            gain: Vec3::splat(gain_val),
            drag: 0.15,
            gravity: -1.0,
            max_amp: Vec3::splat(amp),
            ref_radius: geom[fz].radius,
            contact_radius: geom[fz].contact_r,
        };
    }
    out
}

fn resolve_face_zone_collisions(
    fz: usize,
    mut disp: Vec3,
    rest_center_skel: Vec3,
    parent_rot: Quat,
    colliders: &BodyColliders,
    external_capsules: &[LimbCapsule],
    world_planes: &[ContactPlane],
    contact_radius: f32,
    mat: &ZoneMaterial,
    settings: &SoftTissueSettings,
) -> (Vec3, f32) {
    let inv_rot = parent_rot.inverse();
    let soft = settings.collision_softness;
    let deform = settings.collision_deform;
    let drive = (settings.intensity * face_zone_tuning(fz, settings).strength).max(0.0);
    let contact_boost = if drive <= 1.0 {
        1.0
    } else {
        (1.0 + (drive - 1.0).powf(0.85) * 0.45).min(2.2)
    };
    let bone_floor = (contact_radius
        * match fz {
            0 | 1 => 0.44, // Cheekbone / maxilla floor
            2 => 0.40,     // Rigid dental arch (teeth) floor
            3 => 0.36,     // Septal cartilage floor
            _ => 0.55,     // Cantilevered ear cartilage
        }
        * (0.65 + 0.35 * contact_boost))
        .min(contact_radius * 0.82);
    let fat_band = bone_floor * 0.45;
    let compress = |raw_pen: f32| -> (f32, f32) {
        let s1 = raw_pen.min(fat_band);
        let p1 = s1 * 0.88;
        let rem = (raw_pen - fat_band).max(0.0);
        let room = (bone_floor - p1).max(1e-4);
        let p2 = room * (1.0 - (-0.85 * rem / (room * 1.45)).exp());
        let depth = (p1 + p2).min(bone_floor);
        (depth, (raw_pen - depth).max(0.0))
    };

    let mut squish = 0.0_f32;
    let mut apply_cap = |cap: LimbCapsule, weight: f32| {
        let cur = rest_center_skel + parent_rot * disp;
        let (cl, t) = closest_point_on_segment_t(cur, cap.a, cap.b);
        let cap_r = cap.radius_a + (cap.radius_b - cap.radius_a) * t;
        let diff = cur - cl;
        let dist = diff.length();
        let min_d = contact_radius + cap_r;
        if dist < min_d && dist > 1e-5 {
            let n_skel = diff / dist;
            let n_local = (inv_rot * n_skel).normalize_or_zero();
            let (depth, overflow) = compress((min_d - dist) * weight);
            disp += n_local * (depth * (0.45 + 0.30 * (1.0 - soft)));
            squish = (squish + ((depth + overflow * 1.25) / contact_radius.max(0.015)) * 0.85 * deform * contact_boost).min(2.4);
        }
    };

    // Own forearms, palms & precision fingertips can touch cheeks, lips, nose, and ears.
    for cap in colliders.upper[2..].iter().flatten().chain(colliders.fingers.iter().flatten()) {
        apply_cap(*cap, 0.85);
    }
    for cap in external_capsules {
        apply_cap(*cap, 0.90);
    }

    let target_zone = (12 + fz) as u8;
    for plane in world_planes {
        if plane.zone != target_zone {
            continue;
        }
        let cur = rest_center_skel + parent_rot * disp;
        let sd = (cur - plane.point).dot(plane.normal);
        if sd < contact_radius {
            let (depth, overflow) = compress(contact_radius - sd);
            let n_local = (inv_rot * plane.normal).normalize_or_zero();
            disp += n_local * (depth * (0.55 + 0.25 * (1.0 - soft)));
            squish = (squish + ((depth + overflow * 1.35) / contact_radius.max(0.015)) * 1.0 * deform * contact_boost).min(2.4);
        }
    }

    let limit = (mat.max_amp * 1.4).max(Vec3::splat(bone_floor));
    (disp.clamp(-limit, limit), squish)
}

fn glute_cheek_offset(side: f32, size_ratio: f32) -> Vec3 {
    Vec3::new(-0.026 * size_ratio, side * 0.072 * size_ratio, -0.012 * size_ratio)
}

/// World-space anchors for Left (`[0]`) and Right (`[1]`) glute cheeks, coupling
/// each cheek's pelvis-local lever arm with pelvis-relative hip/thigh stride motion.
fn compute_glute_anchors(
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

fn effective_anchors(parents: [(Vec3, Quat); 2], raw: [Vec3; 4], settings: &SoftTissueSettings) -> [Vec3; 4] {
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

fn build_materials(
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
            (base_m * b.max_effect * tuning.strength * settings.intensity * support_amp).clamp(0.0, 0.095)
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

        let omega_for = |b: Option<Behavior>| -> f32 {
            let s = b.map_or(shared.spring, |x| x.spring);
            ((s / mass) * settings.stiffness * tuning.stiffness * support_stiff).clamp(MIN_OMEGA2, MAX_OMEGA2)
        };
        let damp_for = |b: Option<Behavior>| -> f32 {
            let d = b.map_or(shared.damping, |x| x.damping);
            ((d / mass) * settings.damping * tuning.damping * support_damp * water_damp_mult).clamp(0.4, 45.0)
        };
        let gain_drive = drive.powf(0.95);
        let gain_for = |b: Option<Behavior>| -> f32 { ((b.map_or(shared.gain, |x| x.gain) / 10.0) * gain_drive).clamp(0.0, 18.0) };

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
            (base_m * b.max_effect * drive * gender_amp * support_amp).clamp(0.0, 0.24)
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
        let gain_for =
            |b: Option<Behavior>| -> f32 { ((b.map_or(shared.gain, |x| x.gain) / 10.0) * gain_mult * gain_drive).clamp(0.0, 22.0) };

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

fn effective_gravity_local(parent_rot: Quat, sl_gravity: f32, settings: &SoftTissueSettings, submersion: f32) -> Vec3 {
    if settings.gravity_scale <= 0.0 || sl_gravity < 0.0 {
        return Vec3::ZERO;
    }
    let buoyancy = 1.0 - 0.85 * submersion * settings.underwater_damping.min(1.0);
    let base_g = if sl_gravity > 1e-4 {
        (sl_gravity / 10.0).clamp(0.0, 4.0)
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
fn static_equilibrium(g_local: Vec3, omega2: Vec3, max_amp: Vec3, nonlinear_stiffening: f32) -> Vec3 {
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

fn contact_chatter_alpha(delta_mag: f32, dt: f32, chatter_band: f32) -> f32 {
    if !(1e-4..=0.12).contains(&dt) || delta_mag >= chatter_band * 2.0 {
        return 1.0;
    }
    let t = (delta_mag / (chatter_band * 2.0).max(1e-5)).clamp(0.0, 1.0);
    let smooth = 1.0 - (-dt / 0.055).exp();
    smooth + (1.0 - smooth) * (t * t)
}

fn smooth_contact_vec(prev: Vec3, target: Vec3, dt: f32) -> Vec3 {
    // Never lag real deepening contact (keeps arm/breast & limb contacts millimeter-flush).
    if target.length_squared() >= prev.length_squared() && target.length_squared() > 0.003 * 0.003 {
        return target;
    }
    let a = contact_chatter_alpha(prev.distance(target), dt, 0.003);
    prev.lerp(target, a)
}

fn smooth_contact_scalar(prev: f32, target: f32, dt: f32) -> f32 {
    if target >= prev && target > 0.04 {
        return target;
    }
    let a = contact_chatter_alpha((target - prev).abs(), dt, 0.06);
    prev + (target - prev) * a
}

fn smooth_contact_mat3(prev: Mat3, target: Mat3, dt: f32) -> Mat3 {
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

fn step_zone(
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
fn soft_bound_vec(v: Vec3, max_amp: Vec3) -> Vec3 {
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

fn outer_product(n: Vec3) -> Mat3 {
    Mat3::from_cols(n * n.x, n * n.y, n * n.z)
}

/// Analytical ribcage back-stop, sternum midline guard, and full limb capsule collisions
/// (upper arms, forearms, hands for chest/belly; thighs for belly/butt).
///
/// Returns `(pushed_disp_local, contact_compression_tensor_local)` where the symmetric
/// compression tensor `C = sum(c_k * n_k ⊗ n_k)` drives directional flattening along each
/// contact normal and volume-preserving perpendicular bulge.
#[allow(clippy::too_many_arguments)]
fn resolve_zone_collisions(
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

/// Constructs the local 3×3 deformation matrix in the parent bone's orthonormal frame:
/// 1. Pendulum cantilever tilt from inertial displacement.
/// 2. Volume-preserving inertial squash-and-stretch (Poisson ratio).
/// 3. 3D directional contact compression `normalize_det(I - C)` so arms/forearms/hands
///    flatten tissue directly along the contact normal and bulge it perpendicular to contact.
fn build_local_deform_matrix(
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

fn joint_world(palette: &[[[f32; 4]; 4]], joint: usize, root: (Vec3, Quat)) -> Option<(Vec3, Quat)> {
    let (_, r, t) = Mat4::from_cols_array_2d(palette.get(joint)?).to_scale_rotation_translation();
    Some((root.0 + root.1 * t, (root.1 * r).normalize()))
}

fn capsule_segment(palette: &[[[f32; 4]; 4]], a: Option<usize>, b: Option<usize>) -> Option<(Vec3, Vec3)> {
    let pa = Vec3::from_slice(&palette.get(a?)?[3][..3]);
    let pb = Vec3::from_slice(&palette.get(b?)?[3][..3]);
    (pa.is_finite() && pb.is_finite() && pa.distance_squared(pb) > 1e-6).then_some((pa, pb))
}

fn closest_point_on_segment_t(p: Vec3, a: Vec3, b: Vec3) -> (Vec3, f32) {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom <= 1e-8 {
        return (a, 0.0);
    }
    let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
    (a + ab * t, t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::time::Duration;

    fn rigs() -> (AvatarLibrary, PhysicsRig, SoftTissueRig) {
        let lib = AvatarLibrary::load();
        let phys = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let soft = SoftTissueRig::new(&lib.rig).expect("soft tissue rig");
        (lib, phys, soft)
    }

    fn base_palette(lib: &AvatarLibrary, chest_rot: Quat) -> Vec<[[f32; 4]; 4]> {
        let rig = &lib.rig;
        let mut rot = rig.local_rot.clone();
        let chest = rig.names["mChest"];
        rot[chest] = chest_rot;
        rig.world_with(&rot, Vec3::ZERO, &rig.local_pos, &rig.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect()
    }

    fn female_params() -> Params {
        let b = Behavior {
            mass: 0.25,
            gravity: 6.0,
            drag: 0.15,
            max_effect: 1.0,
            spring: 14.0,
            gain: 10.0,
            damping: 0.45,
        };
        Params::with(false, [Some(b); 6])
    }

    fn active_settings() -> SoftTissueSettings {
        SoftTissueSettings {
            scope: SoftTissueScope::AllAvatars,
            ..SoftTissueSettings::default()
        }
    }

    #[test]
    fn rest_with_full_sag_compensation_leaves_palette_unchanged() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let rest_pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);

        for k in 0..120 {
            let mut pal = rest_pal.clone();
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut pal);
            for &j in &soft.volumes {
                let a = Mat4::from_cols_array_2d(&pal[j]);
                let b = Mat4::from_cols_array_2d(&rest_pal[j]);
                assert!(a.abs_diff_eq(b, 1e-4), "joint {j} drifted at rest: {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn torso_twist_drives_opposite_bilateral_pec_motion() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        settings.rotational_inertia = 1.2;
        settings.bilateral_independence = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);

        let mut max_opposite = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let yaw = if t > 0.2 { 0.55 * ((t - 0.2) * 8.0).sin() } else { 0.0 };
            let pal = base_palette(&lib, Quat::from_rotation_z(yaw));
            state.update(&phys, &soft, &params, &settings, start + Duration::from_secs_f32(t), root, &pal);
            let d = state.zone_displacements();
            if d[0].x * d[1].x < 0.0 {
                max_opposite = max_opposite.max((d[0].x - d[1].x).abs());
            }
        }
        assert!(max_opposite > 1e-3, "expected opposite left/right twist lag, got {max_opposite}");

        settings.rotational_inertia = 0.0;
        let mut locked = SoftTissueState::new(start);
        let mut max_locked = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let yaw = if t > 0.2 { 0.55 * ((t - 0.2) * 8.0).sin() } else { 0.0 };
            let pal = base_palette(&lib, Quat::from_rotation_z(yaw));
            locked.update(&phys, &soft, &params, &settings, start + Duration::from_secs_f32(t), root, &pal);
            let d = locked.zone_displacements();
            max_locked = max_locked.max((d[0].x - d[1].x).abs());
        }
        assert!(
            max_locked < 1e-4,
            "expected near-zero bilateral twist lag when disabled: {max_locked}"
        );
    }

    #[test]
    fn bounce_preserves_volume_and_produces_pendulum_tilt() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        settings.squash_stretch = 1.0;
        settings.pendulum_tilt = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let rest_pal = base_palette(&lib, Quat::IDENTITY);
        let pec = soft.volumes[0];
        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&rest_pal[pec]));
        let rest_det = rest_lin.determinant();

        let mut max_tilt = 0.0_f32;
        let mut max_dz = 0.0_f32;
        for k in 0..120 {
            let t = k as f32 / 60.0;
            let hop = if (0.2..0.5).contains(&t) {
                0.08 * ((t - 0.2) / 0.3 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let root = (Vec3::new(0.0, 0.0, 1.5 + hop), Quat::IDENTITY);
            let mut pal = rest_pal.clone();
            state.update(&phys, &soft, &params, &settings, start + Duration::from_secs_f32(t), root, &pal);
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut pal);

            let cur_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec]));
            let cur_det = cur_lin.determinant();
            assert!(
                ((cur_det / rest_det) - 1.0).abs() < 0.02,
                "volume not preserved: rest={rest_det}, cur={cur_det}"
            );
            let axis_shift = cur_lin.x_axis.normalize().distance(rest_lin.x_axis.normalize());
            max_tilt = max_tilt.max(axis_shift);
            max_dz = max_dz.max(state.zone_displacements()[0].z.abs());
        }
        assert!(max_dz > 0.004, "expected vertical bounce: {max_dz}");
        assert!(max_tilt > 0.01, "expected pendulum tilt: {max_tilt}");
    }

    #[test]
    fn reclining_world_gravity_pulls_toward_ribcage_without_standing_sag() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.world_gravity_alignment = true;
        settings.rest_sag_compensation = 1.0;
        settings.collisions_enabled = false;

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let supine_pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 0.5), Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));

        for k in 0..180 {
            state.update(
                &phys,
                &soft,
                &params,
                &settings,
                start + Duration::from_millis(k * 16),
                root,
                &supine_pal,
            );
        }
        let d = state.zone_displacements()[0];
        assert!(d.x < -0.005, "expected supine gravity along -X: {d:?}");
        assert!(d.z.abs() < 1e-3, "expected no phantom Z drift while supine: {d:?}");
    }

    #[test]
    fn arm_capsule_collision_pushes_and_deforms_pec() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");

        // Place left upper arm pressing directly against the outer (+Y) side of LEFT_PEC.
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        pal[sh][3] = [pec_pos.x, pec_pos.y + 0.055, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, pec_pos.y + 0.055, pec_pos.z - 0.12, 1.0];

        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let rest_det = rest_lin.determinant();

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let after_pos = Vec3::from_slice(&deformed[pec_j][3][..3]);
        let after_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&deformed[pec_j]));
        let after_det = after_lin.determinant();

        // Pushed inward (-Y) toward sternum
        assert!(
            after_pos.y < pec_pos.y - 0.005,
            "expected inward push: before={pec_pos:?} after={after_pos:?}"
        );
        // Compressed laterally along Y, bulged forward (+X) and vertically (+Z)
        let sx = after_lin.x_axis.length() / rest_lin.x_axis.length();
        let sy = after_lin.y_axis.length() / rest_lin.y_axis.length();
        let sz = after_lin.z_axis.length() / rest_lin.z_axis.length();
        assert!(sy < 0.94, "expected lateral compression along arm contact normal Y, got sy={sy}");
        assert!(sx > 1.03 && sz > 1.03, "expected forward/vertical bulge, got sx={sx}, sz={sz}");
        assert!(
            ((after_det / rest_det) - 1.0).abs() < 0.02,
            "volume not preserved under arm squish: {after_det} vs {rest_det}"
        );
    }

    #[test]
    fn forearm_squeeze_triggers_bilateral_cleavage_squish_without_crossing() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let l_pec = soft.volumes[0];
        let r_pec = soft.volumes[1];
        let l_el = soft.left_elbow.expect("mElbowLeft");
        let l_wr = soft.left_wrist.expect("mWristLeft");
        let r_el = soft.right_elbow.expect("mElbowRight");
        let r_wr = soft.right_wrist.expect("mWristRight");

        let pos_l = Vec3::from_slice(&pal[l_pec][3][..3]);
        let pos_r = Vec3::from_slice(&pal[r_pec][3][..3]);
        // Press both forearms inward against the outer sides of both breasts.
        pal[l_el][3] = [pos_l.x + 0.01, pos_l.y + 0.045, pos_l.z + 0.08, 1.0];
        pal[l_wr][3] = [pos_l.x + 0.01, pos_l.y + 0.045, pos_l.z - 0.08, 1.0];
        pal[r_el][3] = [pos_r.x + 0.01, pos_r.y - 0.045, pos_r.z + 0.08, 1.0];
        pal[r_wr][3] = [pos_r.x + 0.01, pos_r.y - 0.045, pos_r.z - 0.08, 1.0];

        let rest_lin_l = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[l_pec]));
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let after_l = Vec3::from_slice(&deformed[l_pec][3][..3]);
        let after_r = Vec3::from_slice(&deformed[r_pec][3][..3]);
        let after_lin_l = Mat3::from_mat4(Mat4::from_cols_array_2d(&deformed[l_pec]));
        let sy = after_lin_l.y_axis.length() / rest_lin_l.y_axis.length();
        let sz = after_lin_l.z_axis.length() / rest_lin_l.z_axis.length();

        let rest_gap = pos_l.y - pos_r.y;
        let after_gap = after_l.y - after_r.y;
        assert!(
            after_gap < rest_gap - 0.025,
            "expected arms from sides to visibly close cleavage gap: rest={rest_gap:.4} after={after_gap:.4}"
        );
        assert!(
            after_l.y > after_r.y + 0.03,
            "lobes should not cross midline: L={after_l:?} R={after_r:?}"
        );
        assert!(sy < 0.92 && sz > 1.04, "expected bilateral cleavage flatten/bulge: sy={sy} sz={sz}");
    }

    #[test]
    fn front_hand_press_compresses_inward_and_bulges_outward() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let el = soft.left_elbow.expect("mElbowLeft");
        let wr = soft.left_wrist.expect("mWristLeft");

        // Press left forearm/hand straight inward against the front (+X) of LEFT_PEC.
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        pal[el][3] = [pec_pos.x + 0.045, pec_pos.y + 0.10, pec_pos.z, 1.0];
        pal[wr][3] = [pec_pos.x + 0.045, pec_pos.y - 0.04, pec_pos.z, 1.0];

        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let rest_det = rest_lin.determinant();

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let after_pos = Vec3::from_slice(&deformed[pec_j][3][..3]);
        let after_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&deformed[pec_j]));
        let after_det = after_lin.determinant();

        let sx = after_lin.x_axis.length() / rest_lin.x_axis.length();
        let sy = after_lin.y_axis.length() / rest_lin.y_axis.length();
        let sz = after_lin.z_axis.length() / rest_lin.z_axis.length();

        assert!(
            after_pos.x < pec_pos.x - 0.005,
            "expected inward (-X) push: before={pec_pos:?} after={after_pos:?}"
        );
        assert!(sx < 0.94, "expected front-to-back compression along X, got sx={sx}");
        assert!(sy > 1.02 && sz > 1.02, "expected outward spread in Y/Z, got sy={sy} sz={sz}");
        assert!(
            ((after_det / rest_det) - 1.0).abs() < 0.02,
            "volume not preserved: {after_det} vs {rest_det}"
        );
    }

    #[test]
    fn outer_arm_contact_stays_flush_without_phantom_gap() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);

        // 1. Arm separated by 1.5 cm outside skin -> must NOT deform early.
        let arm_r_mid = 0.5 * (0.044 + 0.032);
        let lobe_r = 0.054;
        let far_y = pec_pos.y + arm_r_mid + lobe_r + 0.015;
        pal[sh][3] = [pec_pos.x, far_y, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, far_y, pec_pos.z - 0.12, 1.0];

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut out_far = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_far);
        let far_pos = Vec3::from_slice(&out_far[pec_j][3][..3]);
        assert!(
            (far_pos.y - pec_pos.y).abs() < 1e-4,
            "separated arm should not push early: before={pec_pos:?} after={far_pos:?}"
        );

        // 2. Arm pressing 2.5 cm past skin contact -> outer surface stays flush on arm skin (< 2 mm error).
        let touch_y = pec_pos.y + arm_r_mid + lobe_r - 0.025;
        pal[sh][3] = [pec_pos.x, touch_y, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, touch_y, pec_pos.z - 0.12, 1.0];

        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(16), root, &pal);
        let mut out_touch = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_touch);

        let after_pos = Vec3::from_slice(&out_touch[pec_j][3][..3]);
        let after_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&out_touch[pec_j]));
        let sy = after_lin.y_axis.length() / rest_lin.y_axis.length();
        let outer_breast_y = after_pos.y + lobe_r * sy;
        let inner_arm_y = touch_y - arm_r_mid;
        let gap = (inner_arm_y - outer_breast_y).abs();
        assert!(
            gap < 0.0025,
            "expected outer breast surface flush with arm (gap < 2.5mm), got gap={:.4}m (arm={:.4}, breast={:.4})",
            gap,
            inner_arm_y,
            outer_breast_y
        );
    }

    #[test]
    fn gender_profiles_respect_male_and_female_rules() {
        let (lib, phys, soft) = rigs();
        let male_params = Params::with(
            true,
            [
                None,
                None,
                None,
                Some(Behavior {
                    mass: 0.3,
                    gravity: 0.0,
                    drag: 0.15,
                    max_effect: 1.0,
                    spring: 16.0,
                    gain: 10.0,
                    damping: 0.5,
                }),
                None,
                Some(Behavior {
                    mass: 0.3,
                    gravity: 0.0,
                    drag: 0.15,
                    max_effect: 1.0,
                    spring: 16.0,
                    gain: 10.0,
                    damping: 0.5,
                }),
            ],
        );

        let mut settings = active_settings();
        settings.male_pec_inertia = 0.0;
        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state_no_pec = SoftTissueState::new(start);

        let mut max_pec_off = 0.0_f32;
        let mut max_belly = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let hop = if (0.2..0.5).contains(&t) {
                0.08 * ((t - 0.2) / 0.3 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let root = (Vec3::new(0.0, 0.0, 1.5 + hop), Quat::IDENTITY);
            state_no_pec.update(
                &phys,
                &soft,
                &male_params,
                &settings,
                start + Duration::from_secs_f32(t),
                root,
                &pal,
            );
            let d = state_no_pec.zone_displacements();
            max_pec_off = max_pec_off.max(d[0].length());
            max_belly = max_belly.max(d[3].length());
        }
        assert!(
            max_pec_off < 1e-6,
            "male chest should stay still when male_pec_inertia=0: {max_pec_off}"
        );
        assert!(max_belly > 1e-3, "male belly should still animate: {max_belly}");

        settings.male_pec_inertia = 0.5;
        let mut state_pec = SoftTissueState::new(start);
        let mut max_pec_on = 0.0_f32;
        for k in 0..90 {
            let t = k as f32 / 60.0;
            let hop = if (0.2..0.5).contains(&t) {
                0.08 * ((t - 0.2) / 0.3 * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let root = (Vec3::new(0.0, 0.0, 1.5 + hop), Quat::IDENTITY);
            state_pec.update(
                &phys,
                &soft,
                &male_params,
                &settings,
                start + Duration::from_secs_f32(t),
                root,
                &pal,
            );
            max_pec_on = max_pec_on.max(state_pec.zone_displacements()[0].length());
        }
        assert!(
            max_pec_on > 1e-4 && max_pec_on < 0.015,
            "expected subtle male pec inertia: {max_pec_on}"
        );
    }

    #[test]
    fn teleport_and_ao_snap_guard_prevent_blowups() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.rest_sag_compensation = 1.0;
        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);

        for k in 0..30 {
            state.update(
                &phys,
                &soft,
                &params,
                &settings,
                start + Duration::from_millis(k * 16),
                (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
                &pal,
            );
        }
        state.update(
            &phys,
            &soft,
            &params,
            &settings,
            start + Duration::from_millis(496),
            (Vec3::new(0.0, 0.0, 121.5), Quat::IDENTITY),
            &pal,
        );
        state.update(
            &phys,
            &soft,
            &params,
            &settings,
            start + Duration::from_millis(512),
            (Vec3::new(0.9, 0.0, 121.5), Quat::IDENTITY),
            &pal,
        );
        for d in state.zone_displacements() {
            assert!(d.is_finite() && d.length() < 1e-3, "unexpected snap kick: {d:?}");
        }
    }

    #[test]
    fn other_avatar_hand_and_world_surface_deform_tissue_flush() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.other_avatar_collisions = true;
        settings.world_collisions = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let rest_det = rest_lin.determinant();

        let root = (Vec3::new(10.0, 10.0, 1.5), Quat::IDENTITY);
        let owner = uuid::Uuid::from_u128(1);
        let partner = uuid::Uuid::from_u128(2);
        let pec_world = root.0 + pec_pos;

        // 1. Partner's hand capsule presses straight inward (+X) against LEFT_PEC.
        let partner_hand = LimbCapsule {
            a: pec_world + Vec3::new(0.055, -0.03, 0.0),
            b: pec_world + Vec3::new(0.055, 0.04, 0.0),
            radius_a: 0.024,
            radius_b: 0.020,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        };
        let world_avatars = vec![(partner, root.0 + Vec3::new(0.4, 0.0, 0.0), vec![partner_hand])];

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        state.collect_external_colliders(&soft, &settings, root, owner, &world_avatars, |_, _, _, _| None, &pal);
        let mut after_partner = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut after_partner);

        let pos_p = Vec3::from_slice(&after_partner[pec_j][3][..3]);
        let lin_p = Mat3::from_mat4(Mat4::from_cols_array_2d(&after_partner[pec_j]));
        let sx_p = lin_p.x_axis.length() / rest_lin.x_axis.length();
        assert!(
            pos_p.x < pec_pos.x - 0.005,
            "partner hand should press chest inward: {pos_p:?} vs {pec_pos:?}"
        );
        assert!(sx_p < 0.94, "partner hand should flatten along X: sx={sx_p}");
        assert!(((lin_p.determinant() / rest_det) - 1.0).abs() < 0.02, "volume not preserved");

        // 2. Rigid wall directly in front of LEFT_PEC (3 cm in front of center) flattens tissue flush.
        let wall_x_world = pec_world.x + 0.030;
        let mut wall_state = SoftTissueState::new(start);
        wall_state.update(&phys, &soft, &params, &settings, start, root, &pal);
        wall_state.collect_external_colliders(
            &soft,
            &settings,
            root,
            owner,
            &[],
            |origin, dir, _, _| {
                (dir.x > 0.7 && (origin.y - pec_world.y).abs() < 0.03).then_some((
                    Vec3::new(wall_x_world, origin.y, origin.z),
                    -Vec3::X,
                    Vec3::ZERO,
                ))
            },
            &pal,
        );
        let mut after_wall = pal.clone();
        wall_state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut after_wall);

        let pos_w = Vec3::from_slice(&after_wall[pec_j][3][..3]);
        let lin_w = Mat3::from_mat4(Mat4::from_cols_array_2d(&after_wall[pec_j]));
        let sx_w = lin_w.x_axis.length() / rest_lin.x_axis.length();
        let front_surface = pos_w.x + 0.054 * sx_w;
        assert!(sx_w < 0.92, "wall should flatten front-to-back: sx={sx_w}");
        assert!(
            (front_surface - (pec_pos.x + 0.030)).abs() < 0.004,
            "front surface should sit flush against wall: surface={front_surface:.4} wall={:.4}",
            pec_pos.x + 0.030
        );
    }

    #[test]
    fn gpu_block_packs_modal_rom_and_closest_colliders() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.gpu_indentation = 1.0;
        settings.modal_strength = 1.0;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        pal[sh][3] = [pec_pos.x, pec_pos.y + 0.06, pec_pos.z + 0.12, 1.0];
        pal[el][3] = [pec_pos.x, pec_pos.y + 0.06, pec_pos.z - 0.12, 1.0];

        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        state.update(&phys, &soft, &params, &settings, start, root, &pal);
        state.collect_external_colliders(
            &soft,
            &settings,
            root,
            uuid::Uuid::from_u128(1),
            &[],
            |origin, dir, _, _| (dir.x > 0.7).then_some((origin + Vec3::X * 0.03, -Vec3::X, Vec3::ZERO)),
            &pal,
        );
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(block[0][3][3], aurora_render::AVATAR_SNOW_MARK);
        assert_eq!(block[0][0][0] as usize, soft.volumes[0]);
        assert!(block[0][1][0] >= 1.0, "expected at least one packed arm capsule");
        assert!(block[0][1][1] >= 1.0, "expected at least one packed world plane");
        assert!(block[1][0][3] > 0.03, "expected positive zone radius");

        // EnhancedBone tier leaves header unmarked so shaders skip in 1 branch.
        settings.tier = SoftTissueTier::EnhancedBone;
        let off_block = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(off_block[0][3][3], 0.0);
    }

    #[test]
    fn anisotropic_backing_pushes_free_side_more_and_squishes_backed_front_more() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.collisions_enabled = true;
        settings.collision_deform = 1.0;
        settings.pendulum_tilt = 0.0;
        settings.squash_stretch = 0.0;
        settings.rest_sag_compensation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        let rest_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&pal[pec_j]));
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");

        let arm_r_mid = 0.5 * (0.044 + 0.032);
        let lobe_r = 0.054;
        let pen = 0.028;
        let offset = arm_r_mid + lobe_r - pen;
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        // 1. Free-side press (+Y -> pushes inward -Y toward cleavage)
        let mut pal_side = pal.clone();
        pal_side[sh][3] = [pec_pos.x, pec_pos.y + offset, pec_pos.z + 0.12, 1.0];
        pal_side[el][3] = [pec_pos.x, pec_pos.y + offset, pec_pos.z - 0.12, 1.0];
        let mut st_side = SoftTissueState::new(start);
        st_side.update(&phys, &soft, &params, &settings, start, root, &pal_side);
        let mut out_side = pal_side.clone();
        st_side.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_side);
        let side_push = (pec_pos.y - Vec3::from_slice(&out_side[pec_j][3][..3]).y).abs();
        let side_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&out_side[pec_j]));
        let side_squish = 1.0 - (side_lin.y_axis.length() / rest_lin.y_axis.length());

        // 2. Backed front press (+X -> pushes backward -X into ribcage) with identical penetration
        let mut pal_front = pal.clone();
        pal_front[sh][3] = [pec_pos.x + offset, pec_pos.y, pec_pos.z + 0.12, 1.0];
        pal_front[el][3] = [pec_pos.x + offset, pec_pos.y, pec_pos.z - 0.12, 1.0];
        let mut st_front = SoftTissueState::new(start);
        st_front.update(&phys, &soft, &params, &settings, start, root, &pal_front);
        let mut out_front = pal_front.clone();
        st_front.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut out_front);
        let front_push = (pec_pos.x - Vec3::from_slice(&out_front[pec_j][3][..3]).x).abs();
        let front_lin = Mat3::from_mat4(Mat4::from_cols_array_2d(&out_front[pec_j]));
        let front_squish = 1.0 - (front_lin.x_axis.length() / rest_lin.x_axis.length());

        assert!(
            side_push > front_push + 0.004,
            "free side should push more easily than backed front: side_push={side_push:.4} front_push={front_push:.4}"
        );
        assert!(
            front_squish > side_squish + 0.06,
            "backed front should squish more than free side: front_squish={front_squish:.4} side_squish={side_squish:.4}"
        );
    }

    #[test]
    fn fast_slap_and_mouse_tap_fire_impulse_and_traveling_wave() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.other_avatar_collisions = true;
        settings.impacts_enabled = true;
        settings.mouse_tap_enabled = true;
        settings.rest_sag_compensation = 1.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let pec_j = soft.volumes[0];
        let pec_pos = Vec3::from_slice(&pal[pec_j][3][..3]);
        let root = (Vec3::new(5.0, 5.0, 1.5), Quat::IDENTITY);
        let pec_world = root.0 + pec_pos;
        let start = Instant::now();

        // 1. Partner hand slapping inward (-X) at 2.4 m/s launches impulse + Tier 2 wave.
        let slapping_hand = LimbCapsule {
            a: pec_world + Vec3::new(0.055, -0.03, 0.0),
            b: pec_world + Vec3::new(0.055, 0.04, 0.0),
            radius_a: 0.024,
            radius_b: 0.020,
            vel_a: Vec3::new(-2.4, 0.0, 0.0),
            vel_b: Vec3::new(-2.4, 0.0, 0.0),
        };
        let avatars = vec![(uuid::Uuid::from_u128(2), root.0 + Vec3::new(0.4, 0.0, 0.0), vec![slapping_hand])];
        let mut state = SoftTissueState::new(start);
        // Settle past the 0.25s startup/teleport anti-phantom-slap guard (20 frames @ 16 ms).
        for k in 0..20 {
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
            let mut tmp = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut tmp);
        }
        state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(320), root, &pal);
        state.collect_external_colliders(&soft, &settings, root, uuid::Uuid::from_u128(1), &avatars, |_, _, _, _| None, &pal);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        assert!(
            state.zones[0].vel.x < -0.35,
            "slap should impart inward velocity: {:?}",
            state.zones[0].vel
        );
        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let wave_amp = Vec3::from_slice(&block[8][1][..3]).length();
        assert!(
            wave_amp > 0.003,
            "slap should pack active surface ripple into slot +8: amp={wave_amp}"
        );

        // 2. Pass-through mouse tap ray straight onto front of LEFT_PEC hits, kicks, and ripples.
        let mut tap_state = SoftTissueState::new(start);
        tap_state.update(&phys, &soft, &params, &settings, start, root, &pal);
        let mut d2 = pal.clone();
        tap_state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut d2);
        let ray = (pec_world + Vec3::new(1.0, 0.0, 0.0), -Vec3::X);
        let depth = Some(pec_world + Vec3::new(0.05, 0.0, 0.0));
        let hit = tap_state.hit_test_tap(root, ray, depth).expect("tap should hit LEFT_PEC");
        assert_eq!(hit.1, 0);
        tap_state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);
        assert!(
            tap_state.zones[0].vel.x < -0.25,
            "mouse tap should kick velocity: {:?}",
            tap_state.zones[0].vel
        );
        let tap_block = tap_state.gpu_block(&phys, &soft, &params, &settings);
        assert!(
            Vec3::from_slice(&tap_block[8][1][..3]).length() > 0.003,
            "mouse tap should spawn surface wave"
        );
    }

    #[test]
    fn poser_opt_in_defaults_off_and_locked_zones_yield_to_manual_edits() {
        assert!(
            !SoftTissueSettings::default().active_in_poser,
            "Poser physics must be opt-in and off by default"
        );

        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.rest_sag_compensation = 0.0;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..10 {
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }

        // Lock LEFT_PEC (bit 0) as manually edited in the Poser; RIGHT_PEC (bit 1) stays simulated.
        state.set_locked_zones(1u32 << 0);
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        assert_eq!(
            deformed[soft.volumes[0]], pal[soft.volumes[0]],
            "locked LEFT_PEC must stay untouched"
        );
        assert_ne!(
            deformed[soft.volumes[1]], pal[soft.volumes[1]],
            "unlocked RIGHT_PEC should still simulate"
        );
        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let mask = block[0][2][3].round() as u32;
        assert_eq!(mask & 1, 0, "locked LEFT_PEC must be excluded from Tier 2 GPU mask");
        assert_ne!(mask & 2, 0, "unlocked RIGHT_PEC should remain in Tier 2 GPU mask");

        state.clear_gpu_output();
        let cleared = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(cleared[0][2][3].round() as u32, 0, "clearing GPU output zeroes valid_mask");
    }

    #[test]
    fn bilateral_glutes_stride_moves_cheeks_independently_and_packs_gpu_block() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.bilateral_independence = 1.0;

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);

        let mut rots = lib.rig.local_rot.clone();
        let l_hip = soft.left_hip.expect("mHipLeft");
        let r_hip = soft.right_hip.expect("mHipRight");

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        for k in 0..16 {
            let phase = k as f32 * 0.22;
            rots[l_hip] = (lib.rig.local_rot[l_hip] * Quat::from_rotation_y(-0.55 * phase.sin())).normalize();
            rots[r_hip] = (lib.rig.local_rot[r_hip] * Quat::from_rotation_y(0.55 * phase.sin())).normalize();
            pal = lib
                .rig
                .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }

        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let diff_vec = state.glute_disp_locals[0] - state.glute_disp_locals[1];
        assert!(
            diff_vec.length() > 1e-3,
            "opposite hip stride must move left & right cheeks independently (diff={diff_vec:?})"
        );
        let block = state.gpu_block(&phys, &soft, &params, &settings);
        assert_eq!(block[9][2][3], 1.0, "Matrix +9 must flag bilateral glute block active");
        assert!(
            Vec3::from_slice(&block[9][2][..3]).length() > 5e-4,
            "Matrix +9 must pack non-zero left/right cheek differential"
        );
        assert!(
            block[9][1][3] >= 0.020,
            "Matrix +9 must pack smooth clothing-safe midline half-width"
        );
    }

    #[test]
    fn bilateral_glute_mouse_tap_kicks_target_cheek_and_skips_tail_root() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // 1. Tap right cheek (-Y) from behind (+X ray): hits RightButt (4) and kicks right cheek more than left.
        let r_cheek_w = root.0 + root.1 * state.glute_centers_skel[1];
        let hit_r_w = r_cheek_w + Vec3::new(-0.07, 0.0, 0.0);
        let ray_r = (hit_r_w + Vec3::new(-0.8, 0.0, 0.0), Vec3::X);
        let hit = state.hit_test_tap(root, ray_r, Some(hit_r_w)).expect("tap on right cheek must hit");
        assert_eq!(hit.1, 4, "right cheek tap must report RightButt (zone_idx = 4)");
        state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);
        assert!(
            state.glutes[1].vel.length() > state.glutes[0].vel.length() * 3.0,
            "right cheek tap must kick right cheek much harder than left"
        );

        // 2. Click directly on Bento tail-root socket above upper sacrum midline: must NOT hijack as a glute tap.
        let mid_skel = 0.5 * (state.glute_centers_skel[0] + state.glute_centers_skel[1]);
        let tail_root_w = root.0 + root.1 * (mid_skel + Vec3::new(-0.06, 0.0, 0.095));
        let ray_tail = (tail_root_w + Vec3::new(-0.8, 0.0, 0.0), Vec3::X);
        let tail_hit = state.hit_test_tap(root, ray_tail, Some(tail_root_w));
        assert!(
            tail_hit.is_none_or(|(_, z, ..)| z != 2 && z != 4),
            "clicking Bento tail root above sacrum must not trigger a glute tap"
        );
    }

    #[test]
    fn high_intensity_and_butt_strength_scale_glute_response_strongly() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let l_hip = soft.left_hip.expect("mHipLeft");
        let r_hip = soft.right_hip.expect("mHipRight");

        let measure_peak = |intensity: f32, butt_strength: f32| -> f32 {
            let mut settings = active_settings();
            settings.tier = SoftTissueTier::ModalRom;
            settings.intensity = intensity;
            settings.butt.strength = butt_strength;
            settings.bilateral_independence = 1.0;

            let start = Instant::now();
            let mut state = SoftTissueState::new(start);
            let mut rots = lib.rig.local_rot.clone();
            let mut peak = 0.0_f32;
            for k in 0..20 {
                let phase = k as f32 * 0.25;
                rots[l_hip] = (lib.rig.local_rot[l_hip] * Quat::from_rotation_y(-0.55 * phase.sin())).normalize();
                rots[r_hip] = (lib.rig.local_rot[r_hip] * Quat::from_rotation_y(0.55 * phase.sin())).normalize();
                let mut pal: Vec<[[f32; 4]; 4]> = lib
                    .rig
                    .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
                    .into_iter()
                    .map(|m| m.to_cols_array_2d())
                    .collect();
                let t_k = start + Duration::from_millis(k * 16);
                state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
                state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut pal);
                peak = peak
                    .max(state.glute_disp_locals[0].length())
                    .max(state.glute_disp_locals[1].length());
            }
            peak
        };

        let normal_peak = measure_peak(1.0, 1.0);
        let max_peak = measure_peak(3.0, 4.0);
        assert!(
            normal_peak > 0.004,
            "normal 1.0 glute stride should be clearly active ({normal_peak:.4} m)"
        );
        assert!(
            max_peak > normal_peak * 2.5 && max_peak.is_finite(),
            "max intensity + butt strength must scale glute travel strongly (normal={normal_peak:.4} m, max={max_peak:.4} m)"
        );
    }

    #[test]
    fn full_body_extra_zones_simulate_and_pack_gpu_block() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let mut rots = lib.rig.local_rot.clone();
        let l_hip = soft.left_hip.expect("mHipLeft");
        let l_sh = soft.left_shoulder.expect("mShoulderLeft");
        let l_kn = soft.left_knee.expect("mKneeLeft");

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        for k in 0..14 {
            let p = k as f32 * 0.25;
            rots[l_hip] = (lib.rig.local_rot[l_hip] * Quat::from_rotation_y(-0.5 * p.sin())).normalize();
            rots[l_sh] = (lib.rig.local_rot[l_sh] * Quat::from_rotation_x(0.45 * p.sin())).normalize();
            rots[l_kn] = (lib.rig.local_rot[l_kn] * Quat::from_rotation_y(0.4 * p.sin().abs())).normalize();
            pal = lib
                .rig
                .world_with(&rots, Vec3::ZERO, &lib.rig.local_pos, &lib.rig.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let t_k = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t_k, root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let extra_mask = block[10][3][3].round() as u32;
        assert_eq!(extra_mask, 0xFF, "all 8 full-body extra zones should be active in Matrix +10");
        assert!(
            Vec3::from_slice(&block[11][2][..3]).length() > 5e-4,
            "left thigh should displace on stride"
        );
        assert!(
            Vec3::from_slice(&block[15][2][..3]).length() > 2e-4,
            "left upper arm should displace on swing"
        );
        assert!(
            Vec3::from_slice(&block[17][2][..3]).length() > 2e-4,
            "left calf should displace on stride"
        );
    }

    #[test]
    fn full_body_universal_tap_hits_thigh_arm_and_calf() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // Tap left thigh (zone_id 5), left upper arm (9), and left calf (11)
        for (ez, expected_id) in [(0usize, 5usize), (4, 9), (6, 11)] {
            let eg = state.extra_gpu[ez];
            let mid_skel = eg.pa_skel.lerp(eg.pb_skel, 0.45);
            let surf_w = root.0 + root.1 * (mid_skel + Vec3::new(0.0, 0.05, 0.0));
            let ray = (surf_w + Vec3::new(0.0, 0.8, 0.0), Vec3::NEG_Y);
            let hit = state
                .hit_test_tap(root, ray, Some(surf_w))
                .unwrap_or_else(|| panic!("expected tap hit on extra zone {ez}"));
            assert_eq!(hit.1, expected_id);
            state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);
            assert!(
                state.extras[ez].vel.length() > 0.18,
                "extra zone {ez} must receive tap velocity kick"
            );
        }
    }

    #[test]
    fn full_body_coplanar_seat_planes_merge_across_butt_and_thighs() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.world_collisions = true;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // Inject coplanar horizontal seat plane touching Butt (2), L Thigh (4), and R Thigh (5).
        let butt_c = state.glute_centers_skel[0];
        let seat_z = butt_c.z - 0.04;
        state.world_planes.clear();
        state.world_planes.push(ContactPlane {
            point: Vec3::new(butt_c.x, 0.0, seat_z),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 2,
        });
        for ez in 0..2 {
            let eg = state.extra_gpu[ez];
            let tc = eg.pa_skel.lerp(eg.pb_skel, 0.45);
            state.world_planes.push(ContactPlane {
                point: Vec3::new(tc.x, tc.y, tc.z - 0.04),
                normal: Vec3::Z,
                velocity: Vec3::ZERO,
                zone: (4 + ez) as u8,
            });
        }
        // Align Z heights to simulate a flat bench under glutes & thighs.
        let flat_z = state.world_planes[0].point.z;
        for p in &mut state.world_planes {
            p.point.z = flat_z;
        }
        // Place thigh centers near the flat bench height so both qualify.
        state.extra_gpu[0].pa_skel.z = flat_z + 0.03;
        state.extra_gpu[0].pb_skel.z = flat_z + 0.03;
        state.extra_gpu[1].pa_skel.z = flat_z + 0.03;
        state.extra_gpu[1].pb_skel.z = flat_z + 0.03;

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let plane_count = block[0][1][1].round() as u32;
        let zmask = block[3][1][3].round() as u32;
        assert_eq!(plane_count, 1, "coplanar seat hits should merge into 1 GPU plane");
        assert_eq!(zmask & ((1 << 2) | (1 << 4) | (1 << 5)), (1 << 2) | (1 << 4) | (1 << 5));
    }

    #[test]
    fn bone_core_thigh_tap_fires_ripple_and_biases_inner_posterior_flesh() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);

        // Left thigh bias must point medial (-Y) & posterior (-X), not outer lateral (+Y IT band).
        let l_bias = state.extra_gpu[0].bias_dir_skel;
        assert!(
            l_bias.x < -0.3 && l_bias.y < -0.2,
            "left thigh softest flesh must bias inner-posterior (got {l_bias:?})"
        );
        // Right thigh bias must mirror to medial (+Y) & posterior (-X).
        let r_bias = state.extra_gpu[1].bias_dir_skel;
        assert!(
            r_bias.x < -0.3 && r_bias.y > 0.2,
            "right thigh softest flesh must bias inner-posterior (got {r_bias:?})"
        );

        // Tapping front of left thigh spawns a crisp surface ripple while keeping transverse limb shift restrained.
        let eg = state.extra_gpu[0];
        let mid_skel = eg.pa_skel.lerp(eg.pb_skel, 0.45);
        let front_w = root.0 + root.1 * (mid_skel + Vec3::new(0.07, 0.0, 0.0));
        let ray = (front_w + Vec3::new(0.8, 0.0, 0.0), Vec3::NEG_X);
        let hit = state.hit_test_tap(root, ray, Some(front_w)).expect("front thigh tap must hit");
        assert_eq!(hit.1, 5);
        state.apply_tap_impulse(hit.1, hit.2, hit.3, &settings);

        assert!(
            state.waves[0].active && state.waves[0].initial_amp >= 0.014,
            "thigh tap must launch a visible surface ripple"
        );
        assert!(
            state.extras[0].vel.length() > 0.30 && state.extras[0].vel.length() < 0.65,
            "thigh tap must give subtle damped flesh shiver, not rigid sideways shift (vel={:?})",
            state.extras[0].vel
        );
    }

    #[test]
    fn anatomical_compression_packs_four_planes_arms_only_torso_and_bone_floor() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;
        settings.world_collisions = true;

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        // Bring left upper arm close to torso ribcage so own-torso collider activates for arms.
        let chest_p = Vec3::from_slice(&pal[soft.parents[0]][3][..3]);
        let pelvis_p = Vec3::from_slice(&pal[soft.parents[1]][3][..3]);
        let sh = soft.left_shoulder.expect("mShoulderLeft");
        let el = soft.left_elbow.expect("mElbowLeft");
        pal[sh][3] = [chest_p.x, chest_p.y + 0.14, chest_p.z, 1.0];
        pal[el][3] = [pelvis_p.x, pelvis_p.y + 0.13, pelvis_p.z + 0.08, 1.0];

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..4 {
            state.update(&phys, &soft, &params, &settings, start + Duration::from_millis(k * 16), root, &pal);
        }

        // Inject 4 non-coplanar world/ground contact planes across Butt, Thigh, Flank, and Calf.
        let mut deformed = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
        state.world_planes.clear();
        let butt_c = state.glute_centers_skel[0];
        let thigh_c = state.extra_gpu[0].pa_skel.lerp(state.extra_gpu[0].pb_skel, 0.45);
        let flank_c = state.extra_gpu[2].pa_skel;
        let calf_c = state.extra_gpu[6].pa_skel.lerp(state.extra_gpu[6].pb_skel, 0.45);
        state.world_planes.push(ContactPlane {
            point: butt_c - Vec3::Z * 0.03,
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            zone: 2,
        });
        state.world_planes.push(ContactPlane {
            point: thigh_c - Vec3::X * 0.03,
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            zone: 4,
        });
        state.world_planes.push(ContactPlane {
            point: flank_c + Vec3::Y * 0.03,
            normal: Vec3::NEG_Y,
            velocity: Vec3::ZERO,
            zone: 6,
        });
        state.world_planes.push(ContactPlane {
            point: calf_c + Vec3::X * 0.03,
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            zone: 10,
        });

        // Re-apply with deep ground plane on thigh to confirm bone-floor saturation feeds squish.
        let mut deformed2 = pal.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed2);
        assert!(
            state.extra_gpu[0].squish > 0.35,
            "deep plane press on thigh must drive strong flank squish"
        );

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let plane_count = block[0][1][1].round() as u32;
        assert_eq!(
            plane_count, 4,
            "all 4 distinct world/ground planes must pack into matrices +3 and +19"
        );
        assert!(
            block[19][1][3] > 0.0 && block[19][3][3] > 0.0,
            "Matrix +19 must store planes 2 and 3"
        );

        let cap_count = block[0][1][0].round() as usize;
        let has_arms_only_torso = (0..cap_count).any(|k| block[4 + k / 2][(k % 2) * 2][3] < 0.0);
        assert!(
            has_arms_only_torso,
            "own-torso collider near upper arm must pack with negative ra flag"
        );
    }

    #[test]
    fn rest_and_slow_creep_stay_calm_without_belly_or_limb_vibration() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let mut t = start;

        // 1. Standing at rest with realistic sub-millimeter idle / network jitter & uneven frame dt:
        //    Belly must have zero standing thigh overlap and zero vibration across all zones.
        let mut prev_belly = Vec3::ZERO;
        let mut max_belly_step = 0.0_f32;
        let mut max_belly_contact = 0.0_f32;
        for k in 0..45u64 {
            let dt_ms = if k % 2 == 0 { 12 } else { 20 };
            t += Duration::from_millis(dt_ms);
            let jitter = if k % 2 == 0 { 0.00035 } else { -0.00035 };
            let root = (Vec3::new(0.0, jitter, 1.5 + jitter), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut deformed = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
            let belly = state.zone_displacements()[3];
            if k > 4 {
                max_belly_step = max_belly_step.max(belly.distance(prev_belly));
                max_belly_contact = max_belly_contact.max(state.zones[3].contact_disp.length());
            }
            prev_belly = belly;
        }
        assert!(
            max_belly_contact < 0.001,
            "standing thighs must not falsely push/vibrate the belly at rest (contact={max_belly_contact:.5} m)"
        );
        assert!(
            max_belly_step < 0.0008,
            "idle jitter must not vibrate the belly (max_step={max_belly_step:.5} m)"
        );

        // 2. Very slow creep (0.08 m/s) with uneven frame pacing must stay calm,
        //    then a real upward jump immediately after must still produce strong bounce.
        let mut max_creep_vel = 0.0_f32;
        let mut x_pos = 0.0_f32;
        for k in 0..30u64 {
            let dt_ms = if k % 2 == 0 { 11 } else { 22 };
            t += Duration::from_millis(dt_ms);
            x_pos += 0.08 * (dt_ms as f32 * 0.001);
            let root = (Vec3::new(x_pos, 0.0, 1.5), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut deformed = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
            if k > 6 {
                max_creep_vel = max_creep_vel.max(state.zones[3].vel.length());
            }
        }
        assert!(
            max_creep_vel < 0.03,
            "slow steady creep with uneven frame pacing must not vibrate belly (max_vel={max_creep_vel:.4} m/s)"
        );

        let mut jump_peak = 0.0_f32;
        for k in 0..16u64 {
            t += Duration::from_millis(16);
            let dz = (k as f32 * 0.35).sin() * 0.14;
            let root = (Vec3::new(x_pos, 0.0, 1.5 + dz), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut deformed = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut deformed);
            jump_peak = jump_peak.max(state.zone_displacements()[0].length());
        }
        assert!(
            jump_peak > 0.006,
            "real jump bounce must remain lively after anti-jitter filtering (peak={jump_peak:.5} m)"
        );
    }

    #[test]
    fn modal_rom_belly_stays_calm_with_small_wearable_amp_and_jitter() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = false;
        settings.belly.strength = 0.25;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        let mut t = start;

        let mut prev_m = [0.0_f32; 4];
        let mut max_step = 0.0_f32;
        let mut max_lag = 0.0_f32;
        for k in 0..40u64 {
            let dt_ms = if k % 2 == 0 { 11 } else { 21 };
            t += Duration::from_millis(dt_ms);
            let jitter = if k % 2 == 0 { 0.0004 } else { -0.0004 };
            let root = (Vec3::new(jitter, jitter, 1.5 + jitter), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let modal = state.modal_frame(&phys, &soft, &params, &settings);
            let m = modal.modes[3];
            if k > 6 {
                for a in 0..4 {
                    max_step = max_step.max((m[a] - prev_m[a]).abs());
                }
                max_lag = max_lag.max(m[1].abs());
            }
            prev_m = m;
        }
        assert!(
            max_step < 0.025 && max_lag < 0.02,
            "Tier 2 belly modal coords must stay calm on idle jitter even with small max_amp (step={max_step:.4}, lag={max_lag:.4})"
        );

        // Real jump at normal 1.0 belly strength must still produce lively Tier 2 modal contour.
        settings.belly.strength = 1.0;
        let mut jump_lag = 0.0_f32;
        for k in 0..16u64 {
            t += Duration::from_millis(16);
            let dz = (k as f32 * 0.35).sin() * 0.14;
            let root = (Vec3::new(0.0, 0.0, 1.5 + dz), Quat::IDENTITY);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let modal = state.modal_frame(&phys, &soft, &params, &settings);
            jump_lag = jump_lag.max(modal.modes[3][1].abs());
        }
        assert!(
            jump_lag > 0.08,
            "real jump must still drive belly Tier 2 modal lag (got {jump_lag:.4})"
        );
    }

    #[test]
    fn phase4a_precision_colliders_eye_teeth_locks_and_face_defaults() {
        let (lib, _phys, soft) = rigs();
        let mut settings = SoftTissueSettings::default();
        assert!(settings.cheeks.enabled && settings.lips.enabled && settings.nose.enabled);
        assert!(settings.lip_press_enabled);
        assert!(!settings.ears.enabled, "ears must default to off");

        // Switching body presets must preserve user's face toggle choices.
        settings.ears.enabled = true;
        settings.nose.enabled = false;
        settings.apply_preset(SoftTissuePreset::Soft);
        assert!(settings.ears.enabled && !settings.nose.enabled);

        // Strict rigid-lock bitmask must include eyes, lids, brows, teeth, tongue, forehead, nasal bridge, and skull,
        // and must NOT lock cheeks, lips, nose tip, or ears.
        let is_locked = |name: &str| -> bool {
            let idx = lib.rig.names[name];
            (soft.face_lock_bits[idx / 32] & (1u32 << (idx % 32))) != 0
        };
        for must_lock in [
            "mEyeLeft",
            "mEyeRight",
            "mFaceEyeAltLeft",
            "mFaceEyeLidUpperLeft",
            "mFaceEyebrowInnerLeft",
            "mFaceTeethUpper",
            "mFaceTeethLower",
            "mFaceTongueTip",
            "mFaceForeheadCenter",
            "mFaceNoseBridge",
            "mSkull",
        ] {
            assert!(is_locked(must_lock), "{must_lock} must be hard-locked rigid in face_lock_bits");
        }
        for must_allow in [
            "mFaceCheekUpperLeft",
            "mFaceLipUpperCenter",
            "mFaceLipLowerCenter",
            "mFaceNoseCenter",
            "mFaceEar2Left",
        ] {
            assert!(!is_locked(must_allow), "{must_allow} must not be hard-locked");
        }

        // Precision fingertip, face-front/chin, and mouth colliders must extract cleanly.
        let pal = base_palette(&lib, Quat::IDENTITY);
        let local = extract_colliders(&pal, &soft, 1.0, 1.0, 1.0);
        assert_eq!(
            local.fingers.iter().flatten().count(),
            4,
            "all 4 Bento fingertip capsules must extract"
        );
        assert!(
            local.fingers.iter().flatten().all(|c| c.radius_b < 0.010),
            "fingertips must stay slim (< 1 cm) for localized face/body indentation"
        );
        let world_caps = extract_world_colliders(&pal, &soft, (Vec3::ZERO, Quat::IDENTITY), 1.0, 1.0, 1.0);
        assert!(
            world_caps.len() >= 16,
            "world colliders must include limbs, 4 fingertips, torso, cranium, face-front/chin, and mouth (got {})",
            world_caps.len()
        );
    }

    #[test]
    fn phase4b_face_zero_rest_drift_lip_press_elven_ears_and_eye_shields() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut settings = active_settings();
        settings.tier = SoftTissueTier::ModalRom;
        settings.collisions_enabled = true;

        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut state = SoftTissueState::new(start);
        for k in 0..8u64 {
            let t = start + Duration::from_millis(k * 16);
            state.update(&phys, &soft, &params, &settings, t, root, &pal);
            let mut def = pal.clone();
            state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut def);
        }

        // 1. Exact 0.000 mm identity preservation at rest (zero gravity sag, zero lip press, ears off by default).
        assert_eq!(state.face_valid_mask, 0b00_1111, "cheeks, lips & nose active; ears off by default");
        for fz in 0..4 {
            assert!(
                state.face_gpu[fz].disp_skel.length() < 1e-6,
                "facial zone {fz} must stay strictly 0.000 mm at rest"
            );
        }
        assert!(
            state.face_shields.lip_press < 1e-6,
            "lip-to-lip mutual press must stay 0.000 at neutral rest"
        );

        let block = state.gpu_block(&phys, &soft, &params, &settings);
        let packed_mask = block[22][1][3].round() as u32;
        assert_eq!(packed_mask, 0b00_1111, "Matrix +22 must pack active facial mask");
        // Verify mEyeLeft bit is set in Matrix +20 (288-bit strict lock mask)
        let eye_j = lib.rig.names["mEyeLeft"];
        let eye_word = block[20][(eye_j / 18) / 4][(eye_j / 18) % 4].round() as u32;
        assert!(
            (eye_word & (1u32 << (eye_j % 18))) != 0,
            "mEyeLeft must be set in GPU lock matrix +20"
        );

        // 2. Pressing upper & lower lips closer than neutral must smoothly engage lip-to-lip cushion.
        let mut pursed = pal.clone();
        let lu = soft.lip_upper_center.expect("mFaceLipUpperCenter");
        let ll = soft.lip_lower_center.expect("mFaceLipLowerCenter");
        let mid_z = 0.5 * (pursed[lu][3][2] + pursed[ll][3][2]);
        pursed[lu][3][2] = mid_z + 0.002;
        pursed[ll][3][2] = mid_z - 0.002;
        let t_purse = start + Duration::from_millis(160);
        state.update(&phys, &soft, &params, &settings, t_purse, root, &pursed);
        let mut def_p = pursed.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut def_p);
        assert!(
            state.face_shields.lip_press > 0.35,
            "pursing lips closer than neutral must engage mutual lip press (got {})",
            state.face_shields.lip_press
        );

        // 3. Opt-in Ears with long elven ear geometry must activate, pack ear length, and respond to ear taps.
        settings.ears.enabled = true;
        let mut elven = pal.clone();
        let e1 = soft.ear1_left.expect("mFaceEar1Left");
        let e2 = soft.ear2_left.expect("mFaceEar2Left");
        elven[e2][3][0] = elven[e1][3][0] - 0.045;
        elven[e2][3][1] = elven[e1][3][1] + 0.085;
        elven[e2][3][2] = elven[e1][3][2] + 0.030;
        let t_elf = start + Duration::from_millis(192);
        state.update(&phys, &soft, &params, &settings, t_elf, root, &elven);
        let mut def_e = elven.clone();
        state.apply_to_palette(&lib.rig, &phys, &soft, &params, &settings, &mut def_e);
        assert_eq!(state.face_valid_mask, 0b11_1111, "enabling ears must activate bits 4 & 5");
        assert!(
            state.face_gpu[4].radius > 0.09,
            "long elven ear geometry must scale cantilever beam length (got {:.3} m)",
            state.face_gpu[4].radius
        );

        // Tap nose & elven ear: must kick oscillators cleanly without touching eyes.
        let nose_p = state.face_gpu[3].pb_skel;
        state.apply_tap_impulse(16, nose_p, -Vec3::X, &settings);
        assert!(
            state.face[3].vel.length() > 0.1,
            "nose boop tap must kick elastic cartilage oscillator"
        );
        let ear_tip = state.face_gpu[4].pa_skel + state.face_gpu[4].pb_skel * state.face_gpu[4].radius;
        state.apply_tap_impulse(17, ear_tip, -Vec3::X, &settings);
        assert!(
            state.face[4].vel.length() > 0.2,
            "elven ear tap must kick cantilever ear oscillator"
        );
    }

    #[test]
    fn phase4b_face_headroom_scales_strongly_above_default() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let (_, _, geom, _) = sample_face_geometry(&pal, &soft).expect("face geometry");

        let mut def_s = active_settings();
        def_s.tier = SoftTissueTier::ModalRom;
        def_s.ears.enabled = true;
        let def_mats = build_face_materials(&def_s, &geom);

        let mut high_s = def_s.clone();
        high_s.cheeks.strength = 3.5;
        high_s.lips.strength = 3.5;
        high_s.lip_press_strength = 3.5;
        high_s.nose.strength = 3.5;
        high_s.ears.strength = 3.5;
        high_s.sanitize();
        assert!(
            (high_s.lip_press_strength - 3.5).abs() < 1e-5,
            "lip_press_strength must allow up to 4.0"
        );
        let high_mats = build_face_materials(&high_s, &geom);

        for fz in 0..FACE_ZONES {
            assert!(
                high_mats[fz].max_amp.x > def_mats[fz].max_amp.x * 3.5,
                "facial zone {fz} max_amp must scale up strongly above default ({:.4} vs {:.4})",
                high_mats[fz].max_amp.x,
                def_mats[fz].max_amp.x
            );
            assert!(
                high_mats[fz].gain.x > def_mats[fz].gain.x * 5.0,
                "facial zone {fz} gain must scale up strongly above default ({:.4} vs {:.4})",
                high_mats[fz].gain.x,
                def_mats[fz].gain.x
            );
        }

        // High-strength cheek tap must fire a noticeably larger velocity & ripple than default while remaining calm at rest.
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut s_def = SoftTissueState::new(start);
        let mut s_high = SoftTissueState::new(start);
        for k in 0..4u64 {
            let t = start + Duration::from_millis(k * 16);
            s_def.update(&phys, &soft, &params, &def_s, t, root, &pal);
            s_high.update(&phys, &soft, &params, &high_s, t, root, &pal);
            let mut d1 = pal.clone();
            let mut d2 = pal.clone();
            s_def.apply_to_palette(&lib.rig, &phys, &soft, &params, &def_s, &mut d1);
            s_high.apply_to_palette(&lib.rig, &phys, &soft, &params, &high_s, &mut d2);
        }
        assert!(
            s_high.face_gpu[0].disp_skel.length() < 1e-6,
            "cranked facial zones must stay 0.000 mm at rest"
        );
        let cheek_p = s_def.face_gpu[0].pa_skel;
        s_def.apply_tap_impulse(13, cheek_p, -Vec3::X, &def_s);
        s_high.apply_tap_impulse(13, cheek_p, -Vec3::X, &high_s);
        assert!(
            s_high.face[0].vel.length() > s_def.face[0].vel.length() * 3.5,
            "cranked cheek tap must kick >3.5x harder ({:.3} vs {:.3})",
            s_high.face[0].vel.length(),
            s_def.face[0].vel.length()
        );
        assert!(
            s_high.waves[0].initial_amp > 0.012,
            "cranked facial ripple must clear old 6.5 mm cap (got {:.4} m)",
            s_high.waves[0].initial_amp
        );
    }

    #[test]
    fn phase4d_new_ui_controls_self_collisions_face_master_eye_shield_and_face_tap() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        // 1. Master face_enabled = false disables all facial zones cleanly.
        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        s.face_enabled = false;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        assert_eq!(st.face_valid_mask, 0, "face_enabled = false must disable all facial zones");

        // 2. face_eye_shield_scale scales orbital exclusion sphere radius.
        s.face_enabled = true;
        s.face_eye_shield_scale = 1.0;
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        let base_eye_r = st.face_shields.eye_rad;
        s.face_eye_shield_scale = 1.45;
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        assert!(
            st.face_shields.eye_rad > base_eye_r * 1.35,
            "eye shield scale must enlarge orbital protection"
        );

        // 3. face_tap_enabled & independent face_tap_strength.
        let cheek_p = st.face_gpu[0].pa_skel;
        s.face_tap_enabled = false;
        st.apply_tap_impulse(13, cheek_p, -Vec3::X, &s);
        assert!(st.face[0].vel.length() < 1e-6, "face_tap_enabled = false must block facial taps");

        s.face_tap_enabled = true;
        s.face_tap_strength = 2.5;
        s.tap_strength = 0.25; // body tap strength must not affect face tap
        st.apply_tap_impulse(13, cheek_p, -Vec3::X, &s);
        assert!(
            st.face[0].vel.length() > 0.5,
            "face_tap_strength must drive facial tap independently of body tap_strength"
        );

        // 4. self_collisions = false clears own-limb colliders.
        s.self_collisions = false;
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(48), root, &pal);
        assert!(
            st.colliders().upper.iter().all(|c| c.is_none()) && st.colliders().fingers.iter().all(|c| c.is_none()),
            "self_collisions = false must clear own-limb colliders"
        );
    }

    #[test]
    fn phase5a_pose_anticlip_defaults_off_separates_arm_torso_and_kneeling_thigh_calf() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let mut s = active_settings();
        assert!(!s.pose_anticlip_enabled, "pose anti-clipping must default to OFF");

        let mut pal = base_palette(&lib, Quat::IDENTITY);
        let sh_l = lib.rig.names["mShoulderLeft"];
        let el_l = lib.rig.names["mElbowLeft"];
        let hip_l = lib.rig.names["mHipLeft"];
        let knee_l = lib.rig.names["mKneeLeft"];
        let ank_l = lib.rig.names["mAnkleLeft"];

        // 1. Drive left elbow deep into torso core and hyper-flex left knee (calf folded into thigh).
        let chest_p = Vec3::from_slice(&pal[soft.parents[0]][3][..3]);
        pal[el_l][3][0] = chest_p.x;
        pal[el_l][3][1] = chest_p.y + 0.02;
        pal[el_l][3][2] = chest_p.z - 0.08;

        let knee_p = Vec3::from_slice(&pal[knee_l][3][..3]);
        let thigh_len = knee_p.distance(Vec3::from_slice(&pal[hip_l][3][..3]));
        let calf_len_before = knee_p.distance(Vec3::from_slice(&pal[ank_l][3][..3]));
        // Real kneeling pose: shin/ankle flat back along -X, thigh folded back over calf.
        let kneel_ank = knee_p + Vec3::new(-calf_len_before, 0.0, 0.0);
        let kneel_hip = knee_p + Vec3::new(-1.0, 0.0, 0.06).normalize() * thigh_len;
        pal[ank_l][3][0] = kneel_ank.x;
        pal[ank_l][3][1] = kneel_ank.y;
        pal[ank_l][3][2] = kneel_ank.z;
        pal[hip_l][3][0] = kneel_hip.x;
        pal[hip_l][3][1] = kneel_hip.y;
        pal[hip_l][3][2] = kneel_hip.z;

        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        let mut off_pal = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut off_pal);
        assert!(
            Vec3::from_slice(&off_pal[el_l][3][..3]).distance(Vec3::from_slice(&pal[el_l][3][..3])) < 1e-5,
            "with pose_anticlip_enabled = false, limb bones must remain untouched"
        );

        // 2. Enable pose anti-clipping: arm must push outward from torso & kneeling knee must open while preserving bone length.
        s.pose_anticlip_enabled = true;
        let mut on_pal = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut on_pal);

        let el_before = Vec3::from_slice(&pal[el_l][3][..3]);
        let el_after = Vec3::from_slice(&on_pal[el_l][3][..3]);
        assert!(
            el_after.y > el_before.y + 0.015,
            "torso-clipping left arm must be nudged outward (y {:.3} -> {:.3})",
            el_before.y,
            el_after.y
        );

        let thigh_v_before = (Vec3::from_slice(&pal[hip_l][3][..3]) - Vec3::from_slice(&pal[knee_l][3][..3])).normalize();
        let thigh_v_after = (Vec3::from_slice(&on_pal[hip_l][3][..3]) - Vec3::from_slice(&on_pal[knee_l][3][..3])).normalize();
        let calf_v_before = (Vec3::from_slice(&pal[ank_l][3][..3]) - Vec3::from_slice(&pal[knee_l][3][..3])).normalize();
        let calf_v_after = (Vec3::from_slice(&on_pal[ank_l][3][..3]) - Vec3::from_slice(&on_pal[knee_l][3][..3])).normalize();
        assert!(
            thigh_v_after.dot(calf_v_after) < thigh_v_before.dot(calf_v_before) - 0.05,
            "hyper-flexed kneeling thigh-into-calf must open up"
        );
        let calf_len_after = Vec3::from_slice(&on_pal[knee_l][3][..3]).distance(Vec3::from_slice(&on_pal[ank_l][3][..3]));
        assert!(
            (calf_len_after - calf_len_before).abs() < 1e-4,
            "rigid-subtree rotation must preserve exact bone length"
        );
        let ank_z_before = pal[ank_l][3][2];
        let ank_z_after = on_pal[ank_l][3][2];
        assert!(
            ank_z_after >= ank_z_before - 1e-4,
            "kneeling anti-clip must not push feet downward into the ground ({:.4} -> {:.4})",
            ank_z_before,
            ank_z_after
        );
        let chest_z_before = pal[soft.parents[0]][3][2];
        let chest_z_after = on_pal[soft.parents[0]][3][2];
        assert!(
            chest_z_after > chest_z_before + 0.005,
            "kneeling anti-clip must lift upper body off lower legs ({:.4} -> {:.4})",
            chest_z_before,
            chest_z_after
        );
        let _ = sh_l;
    }

    #[test]
    fn phase5b_preview_rings_reflect_live_zone_radius_and_eye_shield_scale() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(10.0, 20.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);

        let chest_base = st.preview_rings(root, RingPreviewTarget::Chest, &s);
        let cheek_base = st.preview_rings(root, RingPreviewTarget::Cheeks, &s);
        let eye_base = st.preview_rings(root, RingPreviewTarget::EyeShield, &s);
        assert_eq!(chest_base.len(), 2, "chest preview must emit left + right rings");
        assert_eq!(cheek_base.len(), 2, "cheek preview must emit left + right facial rings");
        assert_eq!(eye_base.len(), 2, "eye-shield preview must emit left + right orbital rings");

        s.chest.contact_radius_scale = 1.45;
        s.face_eye_shield_scale = 1.40;
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);
        let chest_big = st.preview_rings(root, RingPreviewTarget::Chest, &s);
        let eye_big = st.preview_rings(root, RingPreviewTarget::EyeShield, &s);
        assert!(
            chest_big[0].radius > chest_base[0].radius * 1.35,
            "chest ring radius must track contact_radius_scale"
        );
        assert!(
            eye_big[0].radius > eye_base[0].radius * 1.30,
            "eye-shield ring radius must track face_eye_shield_scale"
        );
    }

    #[test]
    fn phase5c_limb_cuff_capsules_and_zone_xyz_offset_shift_rings_cleanly() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);

        // 1. Limb & belly previews must emit capsule endpoints (end = Some) for wrapped cuffs.
        let arm_rings = st.preview_rings(root, RingPreviewTarget::UpperArms, &s);
        assert_eq!(arm_rings.len(), 2, "upper arms must emit left + right capsule cuffs");
        assert!(arm_rings.iter().all(|r| r.end.is_some()), "limb rings must carry capsule endpoints");
        let belly_rings = st.preview_rings(root, RingPreviewTarget::Belly, &s);
        assert_eq!(belly_rings.len(), 1, "belly must emit a wrapped torso cuff");
        assert!(
            belly_rings[0].end.is_some(),
            "belly preview must render as a waist cuff rather than a sphere"
        );

        // 2. Raising butt Z offset by +4 cm must lift both glute rings by ~4 cm on a fresh frame palette.
        let butt_before = st.preview_rings(root, RingPreviewTarget::Butt, &s);
        s.butt.offset = [0.0, 0.0, 0.04];
        let mut def2 = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def2);
        let butt_after = st.preview_rings(root, RingPreviewTarget::Butt, &s);
        assert!(
            (butt_after[0].center.z - butt_before[0].center.z - 0.04).abs() < 0.008,
            "butt Z offset must lift glute ring cleanly ({:.4} -> {:.4})",
            butt_before[0].center.z,
            butt_after[0].center.z
        );
    }

    #[test]
    fn phase5d_presets_preserve_fit_calibration_and_reset_fit_restores_defaults() {
        let mut s = SoftTissueSettings::default();
        s.collision_clearance = 1.18;
        s.arm_collider_scale = 0.86;
        s.thigh_collider_scale = 1.24;
        s.pose_anticlip_margin = 0.72;
        s.face_eye_shield_scale = 1.32;
        s.butt.contact_radius_scale = 1.22;
        s.butt.offset = [-0.015, 0.012, 0.045];
        s.cheeks.contact_radius_scale = 0.88;
        s.cheeks.offset = [0.005, 0.010, -0.008];

        for preset in [SoftTissuePreset::Soft, SoftTissuePreset::Athletic, SoftTissuePreset::Structured] {
            s.apply_preset(preset);
            assert_eq!(s.preset, preset);
            assert!((s.collision_clearance - 1.18).abs() < 1e-5);
            assert!((s.arm_collider_scale - 0.86).abs() < 1e-5);
            assert!((s.thigh_collider_scale - 1.24).abs() < 1e-5);
            assert!((s.pose_anticlip_margin - 0.72).abs() < 1e-5);
            assert!((s.face_eye_shield_scale - 1.32).abs() < 1e-5);
            assert!((s.butt.contact_radius_scale - 1.22).abs() < 1e-5);
            assert_eq!(s.butt.offset, [-0.015, 0.012, 0.045]);
            assert!((s.cheeks.contact_radius_scale - 0.88).abs() < 1e-5);
            assert_eq!(s.cheeks.offset, [0.005, 0.010, -0.008]);
        }

        let keep_intensity = s.intensity;
        let keep_stiffness = s.stiffness;
        s.reset_fit();
        assert_eq!(s.preset, SoftTissuePreset::Structured);
        assert!((s.intensity - keep_intensity).abs() < 1e-5);
        assert!((s.stiffness - keep_stiffness).abs() < 1e-5);
        assert!((s.collision_clearance - 1.0).abs() < 1e-5);
        assert_eq!(s.butt.offset, [0.0; 3]);
        assert_eq!(s.cheeks.offset, [0.0; 3]);
    }

    #[test]
    fn phase5e_nose_and_ears_emit_rings_cuffs_scale_radius_and_preserve_ear_axis() {
        let (lib, phys, soft) = rigs();
        let params = female_params();
        let pal = base_palette(&lib, Quat::IDENTITY);
        let root = (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY);
        let start = Instant::now();

        let mut s = active_settings();
        s.tier = SoftTissueTier::ModalRom;
        let mut st = SoftTissueState::new(start);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(16), root, &pal);
        st.update(&phys, &soft, &params, &s, start + Duration::from_millis(32), root, &pal);
        let mut def = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def);

        let nose_base = st.preview_rings(root, RingPreviewTarget::Nose, &s);
        let ears_base = st.preview_rings(root, RingPreviewTarget::Ears, &s);
        let lips_base = st.preview_rings(root, RingPreviewTarget::Lips, &s);
        assert_eq!(lips_base.len(), 1, "lips must emit 1 centered ring");
        assert_eq!(nose_base.len(), 1, "nose must emit 1 tip ring");
        assert_eq!(ears_base.len(), 2, "ears must emit left + right wrapped cuffs");
        assert!(
            ears_base.iter().all(|r| r.end.is_some()),
            "ears must render as wrapped root-to-tip cuffs"
        );

        let ear_len_before = ears_base[0].center.distance(ears_base[0].end.unwrap());
        s.nose.contact_radius_scale = 1.40;
        s.nose.offset = [0.0, 0.0, 0.015];
        s.ears.contact_radius_scale = 1.35;
        s.ears.offset = [0.0, 0.012, 0.010];
        s.ears.enabled = false;
        let mut def2 = pal.clone();
        st.apply_to_palette(&lib.rig, &phys, &soft, &params, &s, &mut def2);

        let nose_after = st.preview_rings(root, RingPreviewTarget::Nose, &s);
        let ears_after = st.preview_rings(root, RingPreviewTarget::Ears, &s);
        assert!(
            nose_after[0].radius > nose_base[0].radius * 1.30,
            "nose ring must scale with contact_radius_scale"
        );
        assert!(
            (nose_after[0].center.z - nose_base[0].center.z - 0.015).abs() < 0.005,
            "nose Z offset must shift tip ring"
        );
        assert_eq!(ears_after.len(), 2, "ear Fit cuffs must still show even when ears are toggled off");
        assert!(
            ears_after[0].radius > ears_base[0].radius * 1.25,
            "ear cuffs must scale with contact_radius_scale"
        );
        let ear_len_after = ears_after[0].center.distance(ears_after[0].end.unwrap());
        assert!(
            (ear_len_after - ear_len_before).abs() < 0.003,
            "ear offset must translate root without distorting ear axis length"
        );
    }

    #[test]
    fn settings_sanitize_clamps_invalid_values() {
        let mut s = SoftTissueSettings {
            intensity: f32::NAN,
            poisson_ratio: 9.0,
            stiffness: -5.0,
            collision_deform: 99.0,
            collision_clearance: 0.01,
            max_avatars: 999,
            max_distance: f32::INFINITY,
            ..SoftTissueSettings::default()
        };
        s.sanitize();
        assert_eq!(s.intensity, 1.0);
        assert_eq!(s.poisson_ratio, 0.48);
        assert_eq!(s.stiffness, 0.2);
        assert_eq!(s.collision_deform, 2.0);
        assert_eq!(s.collision_clearance, 0.35);
        assert_eq!(s.max_avatars, 64);
        assert_eq!(s.max_distance, 24.0);
    }

    #[test]
    fn unworn_fallback_is_self_only_and_others_default_to_classic_sl_zones() {
        let mut s = SoftTissueSettings::default();
        assert!(!s.allows_fallback(true));
        assert!(!s.allows_fallback(false));

        s.fallback_unworn = true;
        assert!(s.allows_fallback(true));
        assert!(!s.allows_fallback(false));

        let other_default = s.for_avatar(false);
        assert!(other_default.chest.enabled && other_default.butt.enabled && other_default.belly.enabled);
        assert!(!other_default.thighs.enabled && !other_default.hips.enabled);
        assert!(!other_default.upper_arms.enabled && !other_default.calves.enabled);
        assert!(!other_default.face_enabled && !other_default.cheeks.enabled && !other_default.lips.enabled);

        let own = s.for_avatar(true);
        assert!(own.thighs.enabled && own.face_enabled);

        s.others_extra_zones = true;
        let other_opt_in = s.for_avatar(false);
        assert!(other_opt_in.thighs.enabled && other_opt_in.face_enabled);
    }

    #[test]
    fn groin_is_off_by_default_and_strictly_self_only_even_when_others_extra_enabled() {
        let mut s = SoftTissueSettings::default();
        assert!(!s.groin.enabled);

        s.groin.enabled = true;
        s.others_extra_zones = true;
        assert!(s.for_avatar(true).groin.enabled);
        assert!(!s.for_avatar(false).groin.enabled);

        s.others_extra_zones = false;
        assert!(!s.for_avatar(false).groin.enabled);
    }

    #[test]
    fn groin_pose_elevation_scales_cantilever_stiffness_and_gravity() {
        let mut s = SoftTissueSettings::default();
        s.groin.enabled = true;

        let elev_down = groin_pose_elevation(Quat::IDENTITY, Quat::IDENTITY);
        let elev_fwd = groin_pose_elevation(Quat::IDENTITY, Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));
        assert!(elev_down < 0.15, "hanging pose should read near 0: {elev_down}");
        assert!(elev_fwd > 0.85, "forward pose should read near 1: {elev_fwd}");

        let (m_down, sec_down) = build_groin_materials(&s, elev_down, 0.115, 0.0);
        let (m_fwd, _) = build_groin_materials(&s, elev_fwd, 0.115, 0.0);
        assert!(m_fwd.omega2.z > m_down.omega2.z * 1.6, "raised pose must stiffen cantilever");
        assert!(m_fwd.gravity < m_down.gravity * 0.5, "raised pose must hold angle against gravity");
        assert!(
            sec_down.enabled && sec_down.omega2.x < m_down.omega2.x,
            "secondary base stays softer"
        );
    }

    #[test]
    fn groin_thigh_corridor_lifts_forward_and_tap_is_self_only_with_poser_bit_18() {
        let mut s = SoftTissueSettings::default();
        s.groin.enabled = true;

        let mut col = BodyColliders::default();
        col.thighs[0] = Some(LimbCapsule {
            a: Vec3::new(0.06, 0.042, -0.09),
            b: Vec3::new(0.06, 0.042, -0.45),
            radius_a: 0.048,
            radius_b: 0.042,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        });
        col.thighs[1] = Some(LimbCapsule {
            a: Vec3::new(0.06, -0.042, -0.09),
            b: Vec3::new(0.06, -0.042, -0.45),
            radius_a: 0.048,
            radius_b: 0.042,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
        });
        let base = Vec3::new(0.064, 0.0, -0.097);
        let tip = base + GROIN_REST_AXIS * 0.115;
        let (pushed, squish, _) = resolve_groin_collisions(
            Vec3::ZERO,
            Vec3::ZERO,
            base,
            tip,
            Quat::IDENTITY,
            0.05,
            0.025,
            0.115,
            &col,
            &[],
            &[],
            &s,
        );
        assert!(
            pushed.x > 0.01 && pushed.z > 0.005,
            "closed thighs must lift forward/up: {pushed:?}"
        );
        assert!(squish > 0.05);

        let mut st = SoftTissueState::new(Instant::now());
        st.set_locked_zones(1u32 << 18);
        assert_eq!(st.locked_zones & (1u32 << 18), 1u32 << 18);

        st.groin_gpu.active = true;
        st.groin_gpu.pelvis_rot = Quat::IDENTITY;
        st.set_own(false);
        st.apply_tap_impulse(19, tip, Vec3::new(-1.0, 0.0, 0.0), &s);
        assert_eq!(st.groin_primary.vel, Vec3::ZERO, "other avatars must ignore groin tap");

        st.set_own(true);
        st.apply_tap_impulse(19, tip, Vec3::new(-1.0, 0.0, 0.0), &s);
        assert!(st.groin_primary.vel.length() > 0.1, "own avatar groin tap must fire impulse");
    }

    #[test]
    fn groin_gpu_slots_pack_for_self_and_zero_for_others() {
        let (_lib, phys_rig, soft_rig) = rigs();
        let params = Params::fallback(true);
        let mut s = SoftTissueSettings::default();
        s.scope = SoftTissueScope::SelfOnly;
        s.tier = SoftTissueTier::ModalRom;
        s.groin.enabled = true;

        let mut st = SoftTissueState::new(Instant::now());
        st.groin_gpu = GroinGpuState {
            active: true,
            base_skel: Vec3::new(0.064, 0.0, -0.097),
            tip_skel: Vec3::new(0.071, 0.0, -0.212),
            axis_skel: GROIN_REST_AXIS,
            pelvis_rot: Quat::IDENTITY,
            radius: 0.025,
            length: 0.115,
            elevation: 0.25,
            primary_disp_skel: Vec3::new(0.012, 0.004, 0.002),
            secondary_disp_skel: Vec3::new(0.003, -0.005, -0.004),
            squish: 0.2,
            joint_idx: 42,
            attach_idx: 43,
        };

        st.set_own(false);
        let blk_other = st.gpu_block(&phys_rig, &soft_rig, &params, &s);
        assert_eq!(blk_other[30][3][2], 0.0, "groin GPU slots must stay zero for other avatars");

        st.set_own(true);
        let blk_own = st.gpu_block(&phys_rig, &soft_rig, &params, &s);
        assert_eq!(blk_own[30][3][2], 1.0, "groin GPU slots must pack for own avatar");
        assert!((blk_own[30][1][3] - 0.115).abs() < 1e-5);
        assert!((blk_own[31][0][0] - 0.012).abs() < 1e-5);
    }

    #[test]
    fn groin_oscillator_decays_cleanly_at_max_tuning_limits() {
        let mut settings = SoftTissueSettings::default();
        settings.groin.enabled = true;
        settings.stiffness = 3.0;
        settings.groin.stiffness = 4.0;
        settings.mass_scale = 0.25;
        settings.damping = 3.0;
        settings.groin.damping = 4.0;
        settings.support_compression = 1.0;
        settings.groin_pose_stiffness = 2.0;
        settings.sanitize();

        let h = 1.0_f32 / 120.0;
        for elev in [0.0_f32, 1.0] {
            let (mat_pri, _) = build_groin_materials(&settings, elev, 0.115, 0.0);
            assert!(mat_pri.enabled);
            let mut osc = ZoneOscillator {
                active: true,
                vel: Vec3::new(1.5, -1.5, 3.0),
                ..ZoneOscillator::default()
            };
            let mut z_min = f32::INFINITY;
            let mut z_max = f32::NEG_INFINITY;
            for step in 0..180 {
                step_groin_oscillator(&mut osc, &mat_pri, &settings, 0.0, Quat::IDENTITY, Vec3::ZERO, h);
                assert!(osc.disp.is_finite() && osc.vel.is_finite());
                if step >= 120 {
                    z_min = z_min.min(osc.disp.z);
                    z_max = z_max.max(osc.disp.z);
                }
            }
            assert!(
                osc.vel.length() < 1e-3,
                "groin velocity failed to decay at elev={elev}: {:?}",
                osc.vel
            );
            assert!(
                (z_max - z_min) < 1e-4,
                "groin kept oscillating at elev={elev}: span={}",
                z_max - z_min
            );
        }

        settings.groin.strength = 0.0;
        let (mat_off, mat_sec_off) = build_groin_materials(&settings, 0.0, 0.115, 0.0);
        assert!(!mat_off.enabled && !mat_sec_off.enabled);
    }
}
