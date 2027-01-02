// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Client-side soft-tissue physics settings, presets, Fit calibration, and saved profiles.

use serde::{Deserialize, Serialize};

/// Which avatars receive enhanced soft-tissue physics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftTissueScope {
    /// Use Aurora's standard SL-compatible 1D spring solver unless overridden per-avatar.
    #[default]
    Off,
    /// Apply enhanced physics only to our own avatar (and preview copies).
    SelfOnly,
    /// Apply enhanced physics to our avatar and nearby friends.
    #[serde(alias = "friends")]
    FriendsOnly,
    /// Apply enhanced physics to our avatar and nearby non-impostor avatars.
    AllAvatars,
}

#[allow(dead_code)]
impl SoftTissueScope {
    pub fn as_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::SelfOnly => 1,
            Self::FriendsOnly => 2,
            Self::AllAvatars => 3,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::SelfOnly,
            2 => Self::FriendsOnly,
            3 => Self::AllAvatars,
            _ => Self::Off,
        }
    }

    pub fn includes_others(self) -> bool {
        matches!(self, Self::FriendsOnly | Self::AllAvatars)
    }
}

/// Per-avatar physics override (`Settings::physics_exceptions`, compatible with PR #7600):
/// `0` = follow viewer preferences, `1` = Always Enhanced, `2` = Always Legacy, `3` = Off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AvatarPhysicsOverride {
    #[default]
    Preferences,
    AlwaysEnhanced,
    AlwaysLegacy,
    Off,
}

impl AvatarPhysicsOverride {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::AlwaysEnhanced,
            2 => Self::AlwaysLegacy,
            3 => Self::Off,
            _ => Self::Preferences,
        }
    }

    #[allow(dead_code)]
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Preferences => 0,
            Self::AlwaysEnhanced => 1,
            Self::AlwaysLegacy => 2,
            Self::Off => 3,
        }
    }
}

/// Resolved body-physics solver choice for a single avatar before worn-layer check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedAvatarPhysics {
    Off,
    Legacy,
    Enhanced,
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
    /// Per-zone contact deformation strength multiplier (0.0 = off, 1.0 = default, 2.0 = double).
    pub contact_strength: f32,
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
            contact_strength: 1.0,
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
        self.contact_strength = finite_clamp(self.contact_strength, 0.0, 2.0, 1.0);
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
    /// Flatten soft limb pairs toward a shared mid-plane instead of rigid radial indentation.
    pub soft_pair_midplane: bool,
    /// Blend from rounded dome (0.0) to shared flat seam (1.0) to firmer press (0.0..=5.0).
    pub contact_flatness: f32,
    /// How tightly compressed flesh follows the contact seam before muscle resistance ramps (0.2..=8.0).
    pub contact_compliance: f32,
    /// Scale on limb fat/muscle depth before stopping at the rigid bone core (0.5..=5.0).
    pub contact_bone_depth: f32,
    /// Sideways widening multiplier under compression, independent of outer rim bulge (0.0..=5.0).
    pub contact_lateral_spread: f32,
    /// How close contact coverage reaches toward knee, elbow, and hip creases (0.0..=2.0).
    pub contact_joint_reach: f32,
    /// Suppress collider-facing rim bulge so displaced tissue spreads sideways instead of wrapping (0.0..=2.0).
    pub contact_collar_suppress: f32,
    /// Fraction trimmed off limb capsule ends near knee and elbow hinges (0.0..=0.65).
    pub collider_hinge_trim: f32,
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
    /// Bento mTail1..mTail6 collision and target-tracking dynamics settings.
    #[serde(default)]
    pub tail: crate::scene::tail_physics::TailCollisionSettings,
    /// User-saved named body/outfit profiles (feel + Fit calibration), Arc-shared for zero-alloc per-frame clones.
    #[serde(default, with = "arc_profiles", skip_serializing_if = "arc_profiles::is_empty")]
    pub profiles: std::sync::Arc<Vec<SoftTissueProfile>>,
}

mod arc_profiles {
    use super::SoftTissueProfile;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn is_empty(v: &Arc<Vec<SoftTissueProfile>>) -> bool {
        v.is_empty()
    }

    pub fn serialize<S: Serializer>(v: &Arc<Vec<SoftTissueProfile>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_ref().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<SoftTissueProfile>>, D::Error> {
        Vec::<SoftTissueProfile>::deserialize(d).map(Arc::new)
    }
}

/// A named user-saved snapshot of soft-tissue feel and Fit calibration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoftTissueProfile {
    pub name: String,
    pub settings: Box<SoftTissueSettings>,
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
            soft_pair_midplane: true,
            contact_flatness: 2.00,
            contact_compliance: 3.00,
            contact_bone_depth: 2.00,
            contact_lateral_spread: 0.90,
            contact_joint_reach: 1.00,
            contact_collar_suppress: 1.00,
            collider_hinge_trim: 0.35,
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
            tail: crate::scene::tail_physics::TailCollisionSettings::default(),
            profiles: std::sync::Arc::default(),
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
        self.tail.radius_scale = src.tail.radius_scale;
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

    /// Restore default Fit calibration without altering feel/preset settings or allocating.
    pub fn reset_fit(&mut self) {
        self.collision_clearance = 1.0;
        self.arm_collider_scale = 1.0;
        self.thigh_collider_scale = 1.0;
        self.pose_anticlip_margin = 0.60;
        self.face_eye_shield_scale = 1.0;
        self.groin_length_scale = 1.0;
        self.tail.radius_scale = 1.0;
        for dst in [
            &mut self.chest,
            &mut self.butt,
            &mut self.belly,
            &mut self.thighs,
            &mut self.hips,
            &mut self.upper_arms,
            &mut self.calves,
            &mut self.cheeks,
            &mut self.lips,
            &mut self.nose,
            &mut self.ears,
            &mut self.groin,
        ] {
            dst.contact_radius_scale = 1.0;
            dst.offset = [0.0; 3];
        }
    }

    /// Save the current feel + Fit calibration under `name` (overwrites case-insensitively, max 12 profiles).
    pub fn save_profile(&mut self, name: &str) -> bool {
        let clean = name.trim();
        if clean.is_empty() {
            return false;
        }
        let mut snap = self.clone();
        snap.profiles = std::sync::Arc::default();
        snap.sanitize();
        let list = std::sync::Arc::make_mut(&mut self.profiles);
        if let Some(existing) = list.iter_mut().find(|p| p.name.eq_ignore_ascii_case(clean)) {
            existing.name = clean.to_owned();
            existing.settings = Box::new(snap);
        } else {
            if list.len() >= 12 {
                return false;
            }
            list.push(SoftTissueProfile {
                name: clean.to_owned(),
                settings: Box::new(snap),
            });
        }
        true
    }

    /// Load a saved profile by `name`, preserving global host/budget settings and saved `profiles`.
    pub fn load_profile(&mut self, name: &str) -> bool {
        let Some(found) = self.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name)).cloned() else {
            return false;
        };
        let keep_scope = self.scope;
        let keep_tier = self.tier;
        let keep_poser = self.active_in_poser;
        let keep_max_avatars = self.max_avatars;
        let keep_max_distance = self.max_distance;
        let keep_fallback = (self.fallback_unworn, self.others_extra_zones);
        let keep_tail_host = (self.tail.all_avatars, self.tail.active_in_poser);
        let keep_profiles = self.profiles.clone();
        *self = *found.settings;
        self.scope = keep_scope;
        self.tier = keep_tier;
        self.active_in_poser = keep_poser;
        self.max_avatars = keep_max_avatars;
        self.max_distance = keep_max_distance;
        (self.fallback_unworn, self.others_extra_zones) = keep_fallback;
        (self.tail.all_avatars, self.tail.active_in_poser) = keep_tail_host;
        self.profiles = keep_profiles;
        self.sanitize();
        true
    }

    /// Delete a saved profile by `name`.
    pub fn delete_profile(&mut self, name: &str) -> bool {
        if !self.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
            return false;
        }
        let list = std::sync::Arc::make_mut(&mut self.profiles);
        let before = list.len();
        list.retain(|p| !p.name.eq_ignore_ascii_case(name));
        list.len() != before
    }

    pub fn apply_preset(&mut self, preset: SoftTissuePreset) {
        let prev_fit = self.clone();
        let keep_scope = self.scope;
        let keep_profiles = self.profiles.clone();
        let keep_poser = self.active_in_poser;
        let keep_tier = self.tier;
        let keep_max_avatars = self.max_avatars;
        let keep_max_distance = self.max_distance;
        let keep_fallback = (self.fallback_unworn, self.others_extra_zones);
        let keep_anticlip = (self.pose_anticlip_enabled, self.pose_anticlip_strength, self.pose_anticlip_margin);
        let keep_switches = (
            self.collisions_enabled,
            self.self_collisions,
            self.other_avatar_collisions,
            self.world_collisions,
            self.soft_pair_midplane,
            self.collider_hinge_trim,
            self.world_gravity_alignment,
            self.mouse_tap_enabled,
            self.face_tap_enabled,
            self.impacts_enabled,
        );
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
            self.collisions_enabled,
            self.self_collisions,
            self.other_avatar_collisions,
            self.world_collisions,
            self.soft_pair_midplane,
            self.collider_hinge_trim,
            self.world_gravity_alignment,
            self.mouse_tap_enabled,
            self.face_tap_enabled,
            self.impacts_enabled,
        ) = keep_switches;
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
        for (dst, s) in [
            (&mut self.chest, &prev_fit.chest),
            (&mut self.butt, &prev_fit.butt),
            (&mut self.belly, &prev_fit.belly),
            (&mut self.thighs, &prev_fit.thighs),
            (&mut self.hips, &prev_fit.hips),
            (&mut self.upper_arms, &prev_fit.upper_arms),
            (&mut self.calves, &prev_fit.calves),
        ] {
            dst.enabled = s.enabled;
            dst.contact_strength = s.contact_strength;
        }
        self.copy_fit_from(&prev_fit);
        self.tail = prev_fit.tail;
        self.profiles = keep_profiles;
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
        self.tail.sanitize();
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
        self.contact_flatness = finite_clamp(self.contact_flatness, 0.0, 5.0, 2.00);
        self.contact_compliance = finite_clamp(self.contact_compliance, 0.2, 8.0, 3.00);
        self.contact_bone_depth = finite_clamp(self.contact_bone_depth, 0.5, 5.0, 2.00);
        self.contact_lateral_spread = finite_clamp(self.contact_lateral_spread, 0.0, 5.0, 0.90);
        self.contact_joint_reach = finite_clamp(self.contact_joint_reach, 0.0, 2.0, 1.00);
        self.contact_collar_suppress = finite_clamp(self.contact_collar_suppress, 0.0, 2.0, 1.00);
        self.collider_hinge_trim = finite_clamp(self.collider_hinge_trim, 0.0, 0.65, 0.35);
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
        if !self.profiles.is_empty() {
            let list = std::sync::Arc::make_mut(&mut self.profiles);
            list.retain(|p| !p.name.trim().is_empty());
            list.truncate(12);
            for p in list.iter_mut() {
                p.settings.profiles = std::sync::Arc::default();
                p.settings.sanitize();
            }
        }
    }

    pub fn active(&self) -> bool {
        self.scope != SoftTissueScope::Off
    }

    pub fn applies_to(&self, own: bool, friend: bool, distance: f32, slot_index: usize) -> bool {
        let in_budget = distance <= self.max_distance && slot_index < self.max_avatars as usize;
        match self.scope {
            SoftTissueScope::Off => false,
            SoftTissueScope::SelfOnly => own,
            SoftTissueScope::FriendsOnly => own || (friend && in_budget),
            SoftTissueScope::AllAvatars => own || in_budget,
        }
    }

    /// Cohesive per-avatar solver resolution combining master `body_physics_on`,
    /// per-avatar right-click `exception` (`0..=3`), `SoftTissueScope`, friend status, and crowd budget.
    /// Note: Worn SL physics layer check remains separate so `AlwaysEnhanced` never forces
    /// synthesized fallback bounce onto another avatar who is not wearing a physics wearable.
    pub fn resolve_avatar(
        &self,
        body_physics_on: bool,
        own: bool,
        friend: bool,
        exception: u8,
        is_impostor: bool,
        soft_rig_ready: bool,
        distance: f32,
        slot_index: usize,
    ) -> ResolvedAvatarPhysics {
        if !body_physics_on {
            return ResolvedAvatarPhysics::Off;
        }
        match AvatarPhysicsOverride::from_u8(exception) {
            AvatarPhysicsOverride::Off => ResolvedAvatarPhysics::Off,
            AvatarPhysicsOverride::AlwaysLegacy => ResolvedAvatarPhysics::Legacy,
            AvatarPhysicsOverride::AlwaysEnhanced => {
                if soft_rig_ready && !is_impostor {
                    ResolvedAvatarPhysics::Enhanced
                } else {
                    ResolvedAvatarPhysics::Legacy
                }
            }
            AvatarPhysicsOverride::Preferences => {
                if soft_rig_ready && !is_impostor && self.applies_to(own, friend, distance, slot_index) {
                    ResolvedAvatarPhysics::Enhanced
                } else {
                    ResolvedAvatarPhysics::Legacy
                }
            }
        }
    }

    /// Unworn fallback is strictly self-only.
    pub fn allows_fallback(&self, own: bool) -> bool {
        own && self.fallback_unworn
    }

    /// Masks extra zones and neutralizes personal Fit calibration on other avatars; mGroin is strictly self-only.
    pub fn for_avatar(&self, own: bool) -> std::borrow::Cow<'_, Self> {
        if own {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut s = self.clone();
        s.reset_fit();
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

pub(super) fn finite_clamp(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { fallback }
}