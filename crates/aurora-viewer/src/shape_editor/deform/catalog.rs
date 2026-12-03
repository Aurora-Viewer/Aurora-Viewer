//! The Advanced Deformation sliders: for each one, the joints it moves, how
//! and how far. This table is the single source of the slider → bone →
//! transform mapping (ANALYSE.md section 5): the engine reads it, the
//! interface lists it, the tests check every joint against the skeleton.
//!
//! Only joint *positions* are used: that is the one body change a worn
//! rigged mesh stores and every viewer reproduces (the joint position
//! overrides of `scene/joint_overrides.rs`). Bone scale, rotation and mesh
//! morphs are not offered here (they cannot be saved in a deformer).

use crate::shape_editor::studio::{Cat, Region};
use aurora_i18n::tr;

/// How an effect moves its joint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Forward (+X of the avatar), metres at ±100.
    X,
    /// Up (+Z), metres at ±100.
    Z,
    /// Away from the body's midline (the sign of the joint's own Y), metres
    /// at ±100. Mirrors left and right by itself.
    Out,
    /// Along the bone, from the parent to this joint: a fraction of the
    /// bone's length at ±100 (0.35 = 35 % longer at +100).
    Along,
}

/// One joint moved by a slider. Sided sliders name the left joint only; the
/// right one is mirrored (`mirror`).
#[derive(Clone, Copy, Debug)]
pub struct Effect {
    pub joint: &'static str,
    pub axis: Axis,
    pub amount: f32,
}

/// Where a slider is listed inside its category's Advanced tab: by body
/// part, so that everything about the belly or the arms is in one place
/// whether it moves bones or collision volumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    /// The face categories, one feature each: no heading.
    Main,
    Proportions,
    Neck,
    Shoulders,
    Chest,
    Belly,
    Back,
    Arms,
    Hands,
    Legs,
    Hips,
    Butt,
    Feet,
    /// Bento joints of tails, wings and hind limbs.
    Creature,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Section::Main => "",
            Section::Proportions => tr!("shape-deform-section-proportions"),
            Section::Neck => tr!("shape-deform-section-neck"),
            Section::Shoulders => tr!("shape-deform-section-shoulders"),
            Section::Chest => tr!("shape-deform-section-chest"),
            Section::Belly => tr!("shape-deform-section-belly"),
            Section::Back => tr!("shape-deform-section-back"),
            Section::Arms => tr!("shape-deform-section-arms"),
            Section::Hands => tr!("shape-deform-section-hands"),
            Section::Legs => tr!("shape-deform-section-legs"),
            Section::Hips => tr!("shape-deform-section-hips"),
            Section::Butt => tr!("shape-deform-section-butt"),
            Section::Feet => tr!("shape-deform-section-feet"),
            Section::Creature => tr!("shape-deform-section-creature"),
        }
    }
}

/// Collision volumes are named in capitals (`BELLY`, `L_UPPER_ARM`), bones
/// start with `m`.
pub fn is_collision_volume(joint: &str) -> bool {
    joint.starts_with(|c: char| c.is_ascii_uppercase())
}

pub struct Slider {
    /// Stable key of the saved configuration: never rename one.
    pub id: &'static str,
    pub cat: Cat,
    pub section: Section,
    pub region: Region,
    /// Left and right joints: one value per side when symmetry is off.
    pub sided: bool,
    pub effects: &'static [Effect],
    pub label: fn() -> &'static str,
    pub tip: fn() -> &'static str,
}

impl Slider {
    /// Moves collision volumes only: only Fitted Mesh bodies and clothes
    /// follow it (the interface tags it).
    pub fn fitted(&self) -> bool {
        self.effects.iter().all(|e| is_collision_volume(e.joint))
    }
}

const fn e(joint: &'static str, axis: Axis, amount: f32) -> Effect {
    Effect { joint, axis, amount }
}

use Axis::{Along, Out, X, Z};

macro_rules! slider {
    ($id:literal, $cat:ident, $section:ident, $region:ident, $sided:literal, [$($effect:expr),+ $(,)?], $label:literal, $tip:literal) => {
        Slider {
            id: $id,
            cat: Cat::$cat,
            section: Section::$section,
            region: Region::$region,
            sided: $sided,
            effects: &[$($effect),+],
            label: || tr!($label),
            tip: || tr!($tip),
        }
    };
}

/// Every Advanced Deformation slider, in display order within each category.
pub static SLIDERS: &[Slider] = &[
    // ---------------------------------------------------------------- Body
    slider!(
        "body_height",
        Body,
        Proportions,
        Height,
        false,
        [
            e("mTorso", Along, 0.35),
            e("mChest", Along, 0.35),
            e("mNeck", Along, 0.35),
            e("mHead", Along, 0.35),
            e("mKneeLeft", Along, 0.35),
            e("mAnkleLeft", Along, 0.35),
            e("mKneeRight", Along, 0.35),
            e("mAnkleRight", Along, 0.35),
            e("mHipLeft", Along, 0.35),
            e("mHipRight", Along, 0.35),
            e("mCollarLeft", Along, 0.35),
            e("mCollarRight", Along, 0.35),
            e("mShoulderLeft", Along, 0.35),
            e("mShoulderRight", Along, 0.35),
            e("mElbowLeft", Along, 0.35),
            e("mElbowRight", Along, 0.35),
            e("mWristLeft", Along, 0.35),
            e("mWristRight", Along, 0.35),
            e("mFootLeft", Along, 0.35),
            e("mFootRight", Along, 0.35)
        ],
        "shape-deform-body-height",
        "shape-deform-body-height-tip"
    ),
    slider!(
        "torso_leg_ratio",
        Body,
        Proportions,
        Height,
        false,
        [
            e("mTorso", Along, 0.15),
            e("mChest", Along, 0.15),
            e("mKneeLeft", Along, -0.15),
            e("mAnkleLeft", Along, -0.15),
            e("mKneeRight", Along, -0.15),
            e("mAnkleRight", Along, -0.15)
        ],
        "shape-deform-torso-leg-ratio",
        "shape-deform-torso-leg-ratio-tip"
    ),
    slider!(
        "spine_length",
        Body,
        Proportions,
        Chest,
        false,
        [e("mTorso", Along, 0.35), e("mChest", Along, 0.35)],
        "shape-deform-spine-length",
        "shape-deform-spine-length-tip"
    ),
    slider!(
        "body_fullness",
        Body,
        Proportions,
        Thick,
        false,
        [
            e("BELLY", X, 0.072),
            e("LEFT_HANDLE", Out, 0.06),
            e("RIGHT_HANDLE", Out, 0.06),
            e("BUTT", X, -0.06),
            e("LEFT_PEC", X, 0.0288),
            e("RIGHT_PEC", X, 0.0288),
            e("UPPER_BACK", X, -0.0288),
            e("LOWER_BACK", X, -0.036),
            e("L_UPPER_LEG", Out, 0.036),
            e("R_UPPER_LEG", Out, 0.036),
            e("L_UPPER_ARM", X, 0.0192),
            e("R_UPPER_ARM", X, 0.0192)
        ],
        "shape-deform-body-fullness",
        "shape-deform-body-fullness-tip"
    ),
    slider!(
        "tail_length",
        Body,
        Creature,
        Butt,
        false,
        [
            e("mTail2", Along, 0.6),
            e("mTail3", Along, 0.6),
            e("mTail4", Along, 0.6),
            e("mTail5", Along, 0.6),
            e("mTail6", Along, 0.6)
        ],
        "shape-deform-tail-length",
        "shape-deform-tail-length-tip"
    ),
    slider!(
        "wing_span",
        Body,
        Creature,
        Shoulders,
        true,
        [
            e("mWing2Left", Along, 0.6),
            e("mWing3Left", Along, 0.6),
            e("mWing4Left", Along, 0.6),
            e("mWing4FanLeft", Along, 0.6)
        ],
        "shape-deform-wing-span",
        "shape-deform-wing-span-tip"
    ),
    slider!(
        "hind_limb_length",
        Body,
        Creature,
        Legs,
        true,
        [e("mHindLimb2Left", Along, 0.4), e("mHindLimb3Left", Along, 0.4)],
        "shape-deform-hind-limb-length",
        "shape-deform-hind-limb-length-tip"
    ),
    // ---------------------------------------------------------------- Head
    slider!(
        "skull_height",
        Head,
        Main,
        Head,
        false,
        [e("mSkull", Z, 0.042)],
        "shape-deform-skull-height",
        "shape-deform-skull-height-tip"
    ),
    slider!(
        "face_length",
        Head,
        Main,
        Jaw,
        false,
        [e("mFaceJaw", Z, -0.028)],
        "shape-deform-face-length",
        "shape-deform-face-length-tip"
    ),
    slider!(
        "face_forward",
        Head,
        Main,
        Head,
        false,
        [e("mFaceRoot", X, 0.021)],
        "shape-deform-face-forward",
        "shape-deform-face-forward-tip"
    ),
    slider!(
        "forehead_height",
        Head,
        Main,
        Brow,
        false,
        [
            e("mFaceForeheadLeft", Z, 0.021),
            e("mFaceForeheadRight", Z, 0.021),
            e("mFaceForeheadCenter", Z, 0.021)
        ],
        "shape-deform-forehead-height",
        "shape-deform-forehead-height-tip"
    ),
    slider!(
        "forehead_slope",
        Head,
        Main,
        Brow,
        false,
        [
            e("mFaceForeheadCenter", X, 0.0168),
            e("mFaceForeheadLeft", X, 0.0112),
            e("mFaceForeheadRight", X, 0.0112)
        ],
        "shape-deform-forehead-slope",
        "shape-deform-forehead-slope-tip"
    ),
    slider!(
        "temple_width",
        Head,
        Main,
        Brow,
        true,
        [e("mFaceForeheadLeft", Out, 0.014)],
        "shape-deform-temple-width",
        "shape-deform-temple-width-tip"
    ),
    slider!(
        "face_width",
        Head,
        Main,
        Cheeks,
        true,
        [
            e("mFaceCheekLowerLeft", Out, 0.0112),
            e("mFaceCheekUpperLeft", Out, 0.0112),
            e("mFaceForeheadLeft", Out, 0.0084)
        ],
        "shape-deform-face-width",
        "shape-deform-face-width-tip"
    ),
    slider!(
        "cheek_height",
        Head,
        Main,
        Cheeks,
        true,
        [e("mFaceCheekUpperLeft", Z, 0.0168)],
        "shape-deform-cheek-height",
        "shape-deform-cheek-height-tip"
    ),
    slider!(
        "cheek_fullness",
        Head,
        Main,
        Cheeks,
        true,
        [e("mFaceCheekUpperLeft", X, 0.014), e("mFaceCheekLowerLeft", X, 0.0084)],
        "shape-deform-cheek-fullness",
        "shape-deform-cheek-fullness-tip"
    ),
    slider!(
        "cheek_width",
        Head,
        Main,
        Cheeks,
        true,
        [e("mFaceCheekUpperLeft", Out, 0.0168)],
        "shape-deform-cheek-width",
        "shape-deform-cheek-width-tip"
    ),
    // ---------------------------------------------------------------- Eyes
    slider!(
        "eye_opening",
        Eyes,
        Main,
        Eyes,
        true,
        [e("mFaceEyeLidUpperLeft", Z, 0.007), e("mFaceEyeLidLowerLeft", Z, -0.007)],
        "shape-deform-eye-opening",
        "shape-deform-eye-opening-tip"
    ),
    slider!(
        "eye_spacing",
        Eyes,
        Main,
        Eyes,
        true,
        [
            e("mEyeLeft", Out, 0.014),
            e("mFaceEyeAltLeft", Out, 0.014),
            e("mFaceEyeLidUpperLeft", Out, 0.014),
            e("mFaceEyeLidLowerLeft", Out, 0.014),
            e("mFaceEyecornerInnerLeft", Out, 0.014)
        ],
        "shape-deform-eye-spacing",
        "shape-deform-eye-spacing-tip"
    ),
    slider!(
        "eye_tilt",
        Eyes,
        Main,
        Eyes,
        true,
        [e("mFaceEyecornerInnerLeft", Z, -0.0084)],
        "shape-deform-eye-tilt",
        "shape-deform-eye-tilt-tip"
    ),
    slider!(
        "eye_depth",
        Eyes,
        Main,
        Eyes,
        true,
        [
            e("mEyeLeft", X, 0.014),
            e("mFaceEyeAltLeft", X, 0.014),
            e("mFaceEyeLidUpperLeft", X, 0.014),
            e("mFaceEyeLidLowerLeft", X, 0.014),
            e("mFaceEyecornerInnerLeft", X, 0.014)
        ],
        "shape-deform-eye-depth",
        "shape-deform-eye-depth-tip"
    ),
    slider!(
        "eye_height",
        Eyes,
        Main,
        Eyes,
        true,
        [
            e("mEyeLeft", Z, 0.0168),
            e("mFaceEyeAltLeft", Z, 0.0168),
            e("mFaceEyeLidUpperLeft", Z, 0.0168),
            e("mFaceEyeLidLowerLeft", Z, 0.0168),
            e("mFaceEyecornerInnerLeft", Z, 0.0168)
        ],
        "shape-deform-eye-height",
        "shape-deform-eye-height-tip"
    ),
    slider!(
        "brow_height",
        Eyes,
        Main,
        Brow,
        true,
        [
            e("mFaceEyebrowOuterLeft", Z, 0.0168),
            e("mFaceEyebrowCenterLeft", Z, 0.0168),
            e("mFaceEyebrowInnerLeft", Z, 0.0168)
        ],
        "shape-deform-brow-height",
        "shape-deform-brow-height-tip"
    ),
    slider!(
        "brow_spacing",
        Eyes,
        Main,
        Brow,
        true,
        [
            e("mFaceEyebrowOuterLeft", Out, 0.014),
            e("mFaceEyebrowCenterLeft", Out, 0.014),
            e("mFaceEyebrowInnerLeft", Out, 0.014)
        ],
        "shape-deform-brow-spacing",
        "shape-deform-brow-spacing-tip"
    ),
    slider!(
        "brow_depth",
        Eyes,
        Main,
        Brow,
        true,
        [
            e("mFaceEyebrowOuterLeft", X, 0.0112),
            e("mFaceEyebrowCenterLeft", X, 0.0112),
            e("mFaceEyebrowInnerLeft", X, 0.0112)
        ],
        "shape-deform-brow-depth",
        "shape-deform-brow-depth-tip"
    ),
    // ---------------------------------------------------------------- Ears
    slider!(
        "ear_length",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar2Left", Along, 1.12)],
        "shape-deform-ear-length",
        "shape-deform-ear-length-tip"
    ),
    slider!(
        "ear_protrusion",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar2Left", Out, 0.021)],
        "shape-deform-ear-protrusion",
        "shape-deform-ear-protrusion-tip"
    ),
    slider!(
        "ear_height",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar1Left", Z, 0.028)],
        "shape-deform-ear-height",
        "shape-deform-ear-height-tip"
    ),
    slider!(
        "ear_spacing",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar1Left", Out, 0.021)],
        "shape-deform-ear-spacing",
        "shape-deform-ear-spacing-tip"
    ),
    // ---------------------------------------------------------------- Nose
    slider!(
        "nose_projection",
        Nose,
        Main,
        Nose,
        false,
        [
            e("mFaceNoseCenter", X, 0.0168),
            e("mFaceNoseBase", X, 0.0168),
            e("mFaceNoseLeft", X, 0.0168),
            e("mFaceNoseRight", X, 0.0168),
            e("mFaceNoseBridge", X, 0.0112)
        ],
        "shape-deform-nose-projection",
        "shape-deform-nose-projection-tip"
    ),
    slider!(
        "nostril_width",
        Nose,
        Main,
        Nose,
        false,
        [e("mFaceNoseLeft", Out, 0.0112), e("mFaceNoseRight", Out, 0.0112)],
        "shape-deform-nostril-width",
        "shape-deform-nostril-width-tip"
    ),
    slider!(
        "nose_bridge",
        Nose,
        Main,
        Nose,
        false,
        [e("mFaceNoseBridge", X, 0.014)],
        "shape-deform-nose-bridge",
        "shape-deform-nose-bridge-tip"
    ),
    slider!(
        "nose_tip_height",
        Nose,
        Main,
        Nose,
        false,
        [e("mFaceNoseCenter", Z, 0.014)],
        "shape-deform-nose-tip-height",
        "shape-deform-nose-tip-height-tip"
    ),
    slider!(
        "nose_height",
        Nose,
        Main,
        Nose,
        false,
        [
            e("mFaceNoseCenter", Z, 0.0168),
            e("mFaceNoseBase", Z, 0.0168),
            e("mFaceNoseLeft", Z, 0.0168),
            e("mFaceNoseRight", Z, 0.0168)
        ],
        "shape-deform-nose-height",
        "shape-deform-nose-height-tip"
    ),
    // ---------------------------------------------------------------- Mouth
    slider!(
        "mouth_width",
        Mouth,
        Main,
        Mouth,
        false,
        [e("mFaceLipCornerLeft", Out, 0.014), e("mFaceLipCornerRight", Out, 0.014)],
        "shape-deform-mouth-width",
        "shape-deform-mouth-width-tip"
    ),
    slider!(
        "upper_lip_fullness",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipUpperCenter", X, 0.0112),
            e("mFaceLipUpperCenter", Z, 0.0056),
            e("mFaceLipUpperLeft", X, 0.0084),
            e("mFaceLipUpperRight", X, 0.0084)
        ],
        "shape-deform-upper-lip-fullness",
        "shape-deform-upper-lip-fullness-tip"
    ),
    slider!(
        "lower_lip_fullness",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipLowerCenter", X, 0.0112),
            e("mFaceLipLowerCenter", Z, -0.0056),
            e("mFaceLipLowerLeft", X, 0.0084),
            e("mFaceLipLowerRight", X, 0.0084)
        ],
        "shape-deform-lower-lip-fullness",
        "shape-deform-lower-lip-fullness-tip"
    ),
    slider!(
        "mouth_height",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipUpperLeft", Z, 0.0168),
            e("mFaceLipUpperRight", Z, 0.0168),
            e("mFaceLipUpperCenter", Z, 0.0168),
            e("mFaceLipCornerLeft", Z, 0.0168),
            e("mFaceLipCornerRight", Z, 0.0168),
            e("mFaceTeethUpper", Z, 0.0168)
        ],
        "shape-deform-mouth-height",
        "shape-deform-mouth-height-tip"
    ),
    slider!(
        "mouth_corners",
        Mouth,
        Main,
        Mouth,
        false,
        [e("mFaceLipCornerLeft", Z, 0.0112), e("mFaceLipCornerRight", Z, 0.0112)],
        "shape-deform-mouth-corners",
        "shape-deform-mouth-corners-tip"
    ),
    slider!(
        "mouth_depth",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipUpperLeft", X, 0.014),
            e("mFaceLipUpperRight", X, 0.014),
            e("mFaceLipUpperCenter", X, 0.014),
            e("mFaceLipLowerLeft", X, 0.014),
            e("mFaceLipLowerRight", X, 0.014),
            e("mFaceLipLowerCenter", X, 0.014)
        ],
        "shape-deform-mouth-depth",
        "shape-deform-mouth-depth-tip"
    ),
    // ---------------------------------------------------------------- Chin
    slider!(
        "chin_projection",
        Chin,
        Main,
        Chin,
        false,
        [e("mFaceChin", X, 0.021)],
        "shape-deform-chin-projection",
        "shape-deform-chin-projection-tip"
    ),
    slider!(
        "jaw_width",
        Chin,
        Main,
        Jaw,
        true,
        [e("mFaceCheekLowerLeft", Out, 0.0168)],
        "shape-deform-jaw-width",
        "shape-deform-jaw-width-tip"
    ),
    slider!(
        "chin_height",
        Chin,
        Main,
        Chin,
        false,
        [e("mFaceChin", Z, 0.021)],
        "shape-deform-chin-height",
        "shape-deform-chin-height-tip"
    ),
    slider!(
        "jaw_angle",
        Chin,
        Main,
        Jaw,
        true,
        [e("mFaceCheekLowerLeft", Z, 0.0168)],
        "shape-deform-jaw-angle",
        "shape-deform-jaw-angle-tip"
    ),
    slider!(
        "jaw_forward",
        Chin,
        Main,
        Jaw,
        false,
        [e("mFaceJaw", X, 0.0168)],
        "shape-deform-jaw-forward",
        "shape-deform-jaw-forward-tip"
    ),
    // ---------------------------------------------------------------- Torso
    slider!(
        "neck_length",
        Torso,
        Neck,
        Neck,
        false,
        [e("mHead", Along, 0.55)],
        "shape-deform-neck-length",
        "shape-deform-neck-length-tip"
    ),
    slider!(
        "neck_base_height",
        Torso,
        Neck,
        Neck,
        false,
        [e("mNeck", Z, 0.056)],
        "shape-deform-neck-base-height",
        "shape-deform-neck-base-height-tip"
    ),
    slider!(
        "neck_forward",
        Torso,
        Neck,
        Neck,
        false,
        [e("mNeck", X, 0.042)],
        "shape-deform-neck-forward",
        "shape-deform-neck-forward-tip"
    ),
    slider!(
        "head_forward",
        Torso,
        Neck,
        Head,
        false,
        [e("mHead", X, 0.042)],
        "shape-deform-head-forward",
        "shape-deform-head-forward-tip"
    ),
    slider!(
        "neck_bulk",
        Torso,
        Neck,
        Neck,
        false,
        [e("NECK", X, 0.0252)],
        "shape-deform-neck-bulk",
        "shape-deform-neck-bulk-tip"
    ),
    slider!(
        "shoulder_width",
        Torso,
        Shoulders,
        Shoulders,
        true,
        [e("mCollarLeft", Out, 0.084)],
        "shape-deform-shoulder-width",
        "shape-deform-shoulder-width-tip"
    ),
    slider!(
        "shoulder_height",
        Torso,
        Shoulders,
        Shoulders,
        true,
        [e("mCollarLeft", Z, 0.07)],
        "shape-deform-shoulder-height",
        "shape-deform-shoulder-height-tip"
    ),
    slider!(
        "shoulder_forward",
        Torso,
        Shoulders,
        Shoulders,
        true,
        [e("mCollarLeft", X, 0.056)],
        "shape-deform-shoulder-forward",
        "shape-deform-shoulder-forward-tip"
    ),
    slider!(
        "torso_muscles",
        Torso,
        Chest,
        Chest,
        false,
        [
            e("LEFT_PEC", X, 0.0504),
            e("RIGHT_PEC", X, 0.0504),
            e("UPPER_BACK", X, -0.0378),
            e("BELLY", X, -0.0252),
            e("L_UPPER_ARM", X, 0.0378),
            e("R_UPPER_ARM", X, 0.0378),
            e("L_LOWER_ARM", X, 0.0252),
            e("R_LOWER_ARM", X, 0.0252)
        ],
        "shape-deform-torso-muscles",
        "shape-deform-torso-muscles-tip"
    ),
    slider!(
        "chest_height",
        Torso,
        Chest,
        Chest,
        false,
        [e("mChest", Z, 0.07)],
        "shape-deform-chest-height",
        "shape-deform-chest-height-tip"
    ),
    slider!(
        "chest_width",
        Torso,
        Chest,
        Chest,
        true,
        [e("LEFT_PEC", Out, 0.042)],
        "shape-deform-chest-width",
        "shape-deform-chest-width-tip"
    ),
    slider!(
        "bust_size",
        Torso,
        Chest,
        Chest,
        true,
        [e("LEFT_PEC", X, 0.0784), e("LEFT_PEC", Out, 0.0179), e("LEFT_PEC", Z, -0.0134)],
        "shape-deform-bust-size",
        "shape-deform-bust-size-tip"
    ),
    slider!(
        "bust_height",
        Torso,
        Chest,
        Chest,
        true,
        [e("LEFT_PEC", Z, 0.042)],
        "shape-deform-bust-height",
        "shape-deform-bust-height-tip"
    ),
    slider!(
        "ribcage_depth",
        Torso,
        Chest,
        Chest,
        false,
        [e("CHEST", X, 0.056), e("UPPER_BACK", X, -0.028)],
        "shape-deform-ribcage-depth",
        "shape-deform-ribcage-depth-tip"
    ),
    slider!(
        "belly_size",
        Torso,
        Belly,
        Belly,
        false,
        [
            e("BELLY", X, 0.1248),
            e("BELLY", Z, -0.0208),
            e("LEFT_HANDLE", Out, 0.025),
            e("RIGHT_HANDLE", Out, 0.025)
        ],
        "shape-deform-belly-size",
        "shape-deform-belly-size-tip"
    ),
    slider!(
        "belly_position",
        Torso,
        Belly,
        Belly,
        false,
        [e("BELLY", X, 0.056)],
        "shape-deform-belly-position",
        "shape-deform-belly-position-tip"
    ),
    slider!(
        "waist_width",
        Torso,
        Belly,
        Belly,
        true,
        [e("LEFT_HANDLE", Out, 0.056)],
        "shape-deform-waist-width",
        "shape-deform-waist-width-tip"
    ),
    slider!(
        "waist_height",
        Torso,
        Belly,
        Belly,
        false,
        [e("LEFT_HANDLE", Z, 0.056), e("RIGHT_HANDLE", Z, 0.056), e("BELLY", Z, 0.056)],
        "shape-deform-waist-height",
        "shape-deform-waist-height-tip"
    ),
    slider!(
        "upper_spine_length",
        Torso,
        Back,
        Chest,
        false,
        [e("mChest", Along, 0.45)],
        "shape-deform-upper-spine-length",
        "shape-deform-upper-spine-length-tip"
    ),
    slider!(
        "lower_spine_length",
        Torso,
        Back,
        Belly,
        false,
        [e("mTorso", Along, 0.45)],
        "shape-deform-lower-spine-length",
        "shape-deform-lower-spine-length-tip"
    ),
    slider!(
        "upper_back_curve",
        Torso,
        Back,
        Chest,
        false,
        [e("UPPER_BACK", X, -0.0546)],
        "shape-deform-upper-back-curve",
        "shape-deform-upper-back-curve-tip"
    ),
    slider!(
        "lower_back_curve",
        Torso,
        Back,
        Belly,
        false,
        [e("LOWER_BACK", X, 0.0455)],
        "shape-deform-lower-back-curve",
        "shape-deform-lower-back-curve-tip"
    ),
    slider!(
        "arm_length",
        Torso,
        Arms,
        Arms,
        true,
        [e("mElbowLeft", Along, 0.5), e("mWristLeft", Along, 0.5)],
        "shape-deform-arm-length",
        "shape-deform-arm-length-tip"
    ),
    slider!(
        "upper_arm_length",
        Torso,
        Arms,
        Arms,
        true,
        [e("mElbowLeft", Along, 0.5)],
        "shape-deform-upper-arm-length",
        "shape-deform-upper-arm-length-tip"
    ),
    slider!(
        "forearm_length",
        Torso,
        Arms,
        Arms,
        true,
        [e("mWristLeft", Along, 0.5)],
        "shape-deform-forearm-length",
        "shape-deform-forearm-length-tip"
    ),
    slider!(
        "upper_arm_bulk",
        Torso,
        Arms,
        Arms,
        true,
        [e("L_UPPER_ARM", X, 0.042), e("L_UPPER_ARM", Z, 0.021)],
        "shape-deform-upper-arm-bulk",
        "shape-deform-upper-arm-bulk-tip"
    ),
    slider!(
        "forearm_bulk",
        Torso,
        Arms,
        Arms,
        true,
        [e("L_LOWER_ARM", X, 0.0315), e("L_LOWER_ARM", Z, 0.0168)],
        "shape-deform-forearm-bulk",
        "shape-deform-forearm-bulk-tip"
    ),
    slider!(
        "arm_spacing",
        Torso,
        Arms,
        Arms,
        true,
        [e("mShoulderLeft", Out, 0.056)],
        "shape-deform-arm-spacing",
        "shape-deform-arm-spacing-tip"
    ),
    slider!(
        "elbow_forward",
        Torso,
        Arms,
        Arms,
        true,
        [e("mElbowLeft", X, 0.056)],
        "shape-deform-elbow-forward",
        "shape-deform-elbow-forward-tip"
    ),
    slider!(
        "elbow_height",
        Torso,
        Arms,
        Arms,
        true,
        [e("mElbowLeft", Z, 0.056)],
        "shape-deform-elbow-height",
        "shape-deform-elbow-height-tip"
    ),
    slider!(
        "wrist_forward",
        Torso,
        Arms,
        Hands,
        true,
        [e("mWristLeft", X, 0.056)],
        "shape-deform-wrist-forward",
        "shape-deform-wrist-forward-tip"
    ),
    slider!(
        "hand_size",
        Torso,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex1Left", Along, 0.39),
            e("mHandMiddle1Left", Along, 0.39),
            e("mHandRing1Left", Along, 0.39),
            e("mHandPinky1Left", Along, 0.39),
            e("mHandThumb1Left", Along, 0.39),
            e("mHandIndex2Left", Along, 0.39),
            e("mHandIndex3Left", Along, 0.39),
            e("mHandMiddle2Left", Along, 0.39),
            e("mHandMiddle3Left", Along, 0.39),
            e("mHandRing2Left", Along, 0.39),
            e("mHandRing3Left", Along, 0.39),
            e("mHandPinky2Left", Along, 0.39),
            e("mHandPinky3Left", Along, 0.39),
            e("mHandThumb2Left", Along, 0.39),
            e("mHandThumb3Left", Along, 0.39)
        ],
        "shape-deform-hand-size",
        "shape-deform-hand-size-tip"
    ),
    slider!(
        "palm_length",
        Torso,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex1Left", Along, 0.45),
            e("mHandMiddle1Left", Along, 0.45),
            e("mHandRing1Left", Along, 0.45),
            e("mHandPinky1Left", Along, 0.45)
        ],
        "shape-deform-palm-length",
        "shape-deform-palm-length-tip"
    ),
    slider!(
        "finger_length",
        Torso,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex2Left", Along, 0.52),
            e("mHandIndex3Left", Along, 0.52),
            e("mHandMiddle2Left", Along, 0.52),
            e("mHandMiddle3Left", Along, 0.52),
            e("mHandRing2Left", Along, 0.52),
            e("mHandRing3Left", Along, 0.52),
            e("mHandPinky2Left", Along, 0.52),
            e("mHandPinky3Left", Along, 0.52)
        ],
        "shape-deform-finger-length",
        "shape-deform-finger-length-tip"
    ),
    slider!(
        "finger_spread",
        Torso,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex1Left", X, 0.013),
            e("mHandRing1Left", X, -0.0078),
            e("mHandPinky1Left", X, -0.0156)
        ],
        "shape-deform-finger-spread",
        "shape-deform-finger-spread-tip"
    ),
    slider!(
        "thumb_length",
        Torso,
        Hands,
        Hands,
        true,
        [e("mHandThumb2Left", Along, 0.52), e("mHandThumb3Left", Along, 0.52)],
        "shape-deform-thumb-length",
        "shape-deform-thumb-length-tip"
    ),
    slider!(
        "thumb_position",
        Torso,
        Hands,
        Hands,
        true,
        [e("mHandThumb1Left", X, 0.0156)],
        "shape-deform-thumb-position",
        "shape-deform-thumb-position-tip"
    ),
    slider!(
        "index_length",
        Torso,
        Hands,
        Hands,
        true,
        [e("mHandIndex2Left", Along, 0.52), e("mHandIndex3Left", Along, 0.52)],
        "shape-deform-index-length",
        "shape-deform-index-length-tip"
    ),
    slider!(
        "middle_length",
        Torso,
        Hands,
        Hands,
        true,
        [e("mHandMiddle2Left", Along, 0.52), e("mHandMiddle3Left", Along, 0.52)],
        "shape-deform-middle-length",
        "shape-deform-middle-length-tip"
    ),
    slider!(
        "ring_length",
        Torso,
        Hands,
        Hands,
        true,
        [e("mHandRing2Left", Along, 0.52), e("mHandRing3Left", Along, 0.52)],
        "shape-deform-ring-length",
        "shape-deform-ring-length-tip"
    ),
    slider!(
        "pinky_length",
        Torso,
        Hands,
        Hands,
        true,
        [e("mHandPinky2Left", Along, 0.52), e("mHandPinky3Left", Along, 0.52)],
        "shape-deform-pinky-length",
        "shape-deform-pinky-length-tip"
    ),
    // ---------------------------------------------------------------- Legs
    slider!(
        "leg_muscles",
        Legs,
        Legs,
        Legs,
        false,
        [
            e("L_UPPER_LEG", X, 0.0378),
            e("R_UPPER_LEG", X, 0.0378),
            e("L_LOWER_LEG", X, -0.0378),
            e("R_LOWER_LEG", X, -0.0378)
        ],
        "shape-deform-leg-muscles",
        "shape-deform-leg-muscles-tip"
    ),
    slider!(
        "leg_length",
        Legs,
        Legs,
        Legs,
        true,
        [e("mKneeLeft", Along, 0.5), e("mAnkleLeft", Along, 0.5)],
        "shape-deform-leg-length",
        "shape-deform-leg-length-tip"
    ),
    slider!(
        "thigh_length",
        Legs,
        Legs,
        Legs,
        true,
        [e("mKneeLeft", Along, 0.5)],
        "shape-deform-thigh-length",
        "shape-deform-thigh-length-tip"
    ),
    slider!(
        "shin_length",
        Legs,
        Legs,
        Legs,
        true,
        [e("mAnkleLeft", Along, 0.5)],
        "shape-deform-shin-length",
        "shape-deform-shin-length-tip"
    ),
    slider!(
        "thigh_bulk",
        Legs,
        Legs,
        Legs,
        true,
        [e("L_UPPER_LEG", X, 0.042), e("L_UPPER_LEG", Out, 0.0252)],
        "shape-deform-thigh-bulk",
        "shape-deform-thigh-bulk-tip"
    ),
    slider!(
        "calf_bulk",
        Legs,
        Legs,
        Legs,
        true,
        [e("L_LOWER_LEG", X, -0.042), e("L_LOWER_LEG", Out, 0.0126)],
        "shape-deform-calf-bulk",
        "shape-deform-calf-bulk-tip"
    ),
    slider!(
        "knee_forward",
        Legs,
        Legs,
        Knees,
        true,
        [e("mKneeLeft", X, 0.056)],
        "shape-deform-knee-forward",
        "shape-deform-knee-forward-tip"
    ),
    slider!(
        "knee_spacing",
        Legs,
        Legs,
        Knees,
        true,
        [e("mKneeLeft", Out, 0.056)],
        "shape-deform-knee-spacing",
        "shape-deform-knee-spacing-tip"
    ),
    slider!(
        "stance_width",
        Legs,
        Legs,
        Feet,
        true,
        [e("mAnkleLeft", Out, 0.07)],
        "shape-deform-stance-width",
        "shape-deform-stance-width-tip"
    ),
    slider!(
        "ankle_forward",
        Legs,
        Legs,
        Feet,
        true,
        [e("mAnkleLeft", X, 0.056)],
        "shape-deform-ankle-forward",
        "shape-deform-ankle-forward-tip"
    ),
    slider!(
        "hip_width",
        Legs,
        Hips,
        Hips,
        true,
        [e("mHipLeft", Out, 0.07)],
        "shape-deform-hip-width",
        "shape-deform-hip-width-tip"
    ),
    slider!(
        "hip_height",
        Legs,
        Hips,
        Hips,
        true,
        [e("mHipLeft", Z, 0.07)],
        "shape-deform-hip-height",
        "shape-deform-hip-height-tip"
    ),
    slider!(
        "hip_forward",
        Legs,
        Hips,
        Hips,
        true,
        [e("mHipLeft", X, 0.056)],
        "shape-deform-hip-forward",
        "shape-deform-hip-forward-tip"
    ),
    slider!(
        "pelvis_depth",
        Legs,
        Hips,
        Hips,
        false,
        [e("PELVIS", X, -0.042)],
        "shape-deform-pelvis-depth",
        "shape-deform-pelvis-depth-tip"
    ),
    slider!(
        "butt_size",
        Legs,
        Butt,
        Butt,
        false,
        [e("BUTT", X, -0.0878), e("BUTT", Z, -0.0195)],
        "shape-deform-butt-size",
        "shape-deform-butt-size-tip"
    ),
    slider!(
        "butt_position",
        Legs,
        Butt,
        Butt,
        false,
        [e("BUTT", X, -0.056)],
        "shape-deform-butt-position",
        "shape-deform-butt-position-tip"
    ),
    slider!(
        "butt_height",
        Legs,
        Butt,
        Butt,
        false,
        [e("BUTT", Z, 0.056)],
        "shape-deform-butt-height",
        "shape-deform-butt-height-tip"
    ),
    slider!(
        "foot_length",
        Legs,
        Feet,
        Feet,
        true,
        [e("mFootLeft", Along, 0.45), e("mToeLeft", Along, 0.45)],
        "shape-deform-foot-length",
        "shape-deform-foot-length-tip"
    ),
    slider!(
        "toe_length",
        Legs,
        Feet,
        Feet,
        true,
        [e("mToeLeft", Along, 0.65)],
        "shape-deform-toe-length",
        "shape-deform-toe-length-tip"
    ),
    slider!(
        "ankle_height",
        Legs,
        Feet,
        Feet,
        true,
        [e("mFootLeft", Z, -0.039)],
        "shape-deform-ankle-height",
        "shape-deform-ankle-height-tip"
    ),
];

/// The right joint of a left one (`mCollarLeft` → `mCollarRight`,
/// `LEFT_PEC` → `RIGHT_PEC`, `L_HAND` → `R_HAND`); a centre joint stays.
pub fn mirror(joint: &str) -> Option<String> {
    if let Some(rest) = joint.strip_prefix("LEFT_") {
        return Some(format!("RIGHT_{rest}"));
    }
    if let Some(rest) = joint.strip_prefix("L_") {
        return Some(format!("R_{rest}"));
    }
    joint.contains("Left").then(|| joint.replacen("Left", "Right", 1))
}

pub fn find(id: &str) -> Option<&'static Slider> {
    SLIDERS.iter().find(|s| s.id == id)
}

/// The sliders of a Shape Studio category, in display order (grouped by
/// body part).
pub fn of(cat: Cat) -> Vec<&'static Slider> {
    let mut list: Vec<_> = SLIDERS.iter().filter(|s| s.cat == cat).collect();
    list.sort_by_key(|s| s.section);
    list
}
